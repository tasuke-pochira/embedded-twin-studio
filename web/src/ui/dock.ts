// Bottom dock views: UART console, decoded bus monitor and diagnostics.

import { stimulus } from "../api";
import { Bus, CHANNEL_ITM, CHANNEL_SEMIHOST, RESET_CAUSES, type BusRecord } from "../proto";
import { store } from "../store";
import type { Diagnostic } from "../types";
import { fmtTime, h, hex8 } from "../util";

const MAX_CONSOLE = 200_000;

export function consoleView(): HTMLElement {
  const pre = h("pre", { "aria-label": "Serial console", tabindex: 0 });
  const channels = h("select", { class: "btn small", "aria-label": "Channel" }, h("option", { value: "all" }, "All channels"));
  for (const c of store.board?.consoles ?? []) channels.append(h("option", { value: String(c.usart) }, `${c.id} (USART${c.usart})`));
  channels.append(h("option", { value: String(CHANNEL_SEMIHOST) }, "Semihosting"), h("option", { value: String(CHANNEL_ITM) }, "ITM / SWO"));
  const input = h("input", { type: "text", placeholder: "Type and press Enter to send to the firmware…", "aria-label": "Send to console", autocomplete: "off" }) as HTMLInputElement;
  const nl = h("input", { type: "checkbox", id: "nl" }) as HTMLInputElement;
  let size = 0;

  const filter = () => (channels as HTMLSelectElement).value;
  const append = (channel: number, text: string) => {
    const f = filter();
    if (f !== "all" && Number(f) !== channel) return;
    const atBottom = pre.scrollHeight - pre.scrollTop - pre.clientHeight < 40;
    const clean = text.replace(/\r\n?/g, "\n");
    if (channel === CHANNEL_SEMIHOST || channel === CHANNEL_ITM) pre.append(h("span", { class: channel === CHANNEL_SEMIHOST ? "sh" : "itm" }, clean));
    else pre.append(clean);
    size += clean.length;
    if (size > MAX_CONSOLE) {
      while (size > MAX_CONSOLE * 0.8 && pre.firstChild) {
        size -= pre.firstChild.textContent?.length ?? 0;
        pre.firstChild.remove();
      }
    }
    if (atBottom) pre.scrollTop = pre.scrollHeight;
  };
  const rebuild = () => {
    pre.replaceChildren();
    size = 0;
    for (const c of store.console) append(c.channel, c.text);
  };
  channels.addEventListener("change", rebuild);
  store.on("console", ({ channel, text }) => append(channel, text));
  rebuild();

  const form = h(
    "form",
    {
      onsubmit: (e: Event) => {
        e.preventDefault();
        const text = input.value + (nl.checked ? "\r\n" : "");
        if (!text) return;
        stimulus({ type: "uart_send", text });
        input.value = "";
      },
    },
    input,
    h("label", { class: "filters", for: "nl", title: "Append CR LF" }, nl, "CRLF"),
    h("button", { class: "btn small primary", type: "submit" }, "Send"),
    channels,
    h("button", { class: "btn small", type: "button", onclick: () => pre.replaceChildren() }, "Clear"),
  );
  return h("div", { class: "term" }, pre, form);
}

interface Row {
  t: number;
  tag: "uart" | "spi" | "i2c" | "irq" | "reset" | "fault";
  bus: string;
  content: string;
  err?: boolean;
}

export function busMonitor(onCount: (n: number) => void): HTMLElement {
  const tbody = h("tbody");
  const table = h("table", { class: "data" }, h("thead", {}, h("tr", {}, h("th", {}, "Time"), h("th", {}, "Bus"), h("th", {}, "Where"), h("th", {}, "Transaction"))), tbody);
  const scroller = h("div", { class: "scroll", style: "flex:1;min-height:0" }, table);
  const show: Record<Row["tag"], boolean> = { uart: true, spi: true, i2c: true, irq: false, reset: true, fault: true };
  let paused = false;
  let count = 0;
  const pending: Row[] = [];
  const devName = (i: number) => store.board?.spi_devices[i]?.id ?? "?";

  // Per-bus transaction assembly.
  const uart = new Map<string, { t: number; last: number; bytes: number[] }>();
  const spi = new Map<number, { t: number; dev: number; mosi: number[]; miso: number[] }>();
  const i2c = new Map<number, { t: number; parts: string[]; err: boolean }>();

  const flushUart = (key: string) => {
    const u = uart.get(key);
    if (!u || !u.bytes.length) return;
    const text = u.bytes.map((b) => (b === 10 ? "⏎" : b === 13 ? "" : b >= 32 && b < 127 ? String.fromCharCode(b) : `\\x${hex8(b)}`)).join("");
    pending.push({ t: u.t, tag: "uart", bus: key, content: text });
    uart.delete(key);
  };

  const feed = (e: BusRecord) => {
    switch (e.kind) {
      case Bus.UartTx:
      case Bus.UartRx: {
        const key = `USART${e.bus} ${e.kind === Bus.UartTx ? "TX" : "RX"}`;
        let u = uart.get(key);
        if (u && e.tPs - u.last > 5e9) {
          flushUart(key);
          u = undefined;
        }
        if (!u) uart.set(key, (u = { t: e.tPs, last: e.tPs, bytes: [] }));
        u.bytes.push(e.b0);
        u.last = e.tPs;
        if (e.flags & 3) pending.push({ t: e.tPs, tag: "uart", bus: key, content: e.flags & 1 ? "framing error" : "overrun", err: true });
        if (e.b0 === 10 || u.bytes.length >= 120) flushUart(key);
        break;
      }
      case Bus.SpiSelect:
        spi.set(e.bus, { t: e.tPs, dev: e.device, mosi: [], miso: [] });
        break;
      case Bus.SpiXfer: {
        const s = spi.get(e.bus);
        if (s) {
          s.mosi.push(e.b0);
          s.miso.push(e.b1);
        } else pending.push({ t: e.tPs, tag: "spi", bus: `SPI${e.bus}`, content: `no CS · MOSI ${hex8(e.b0)} MISO ${hex8(e.b1)}`, err: true });
        break;
      }
      case Bus.SpiDeselect: {
        const s = spi.get(e.bus);
        if (s) {
          pending.push({ t: s.t, tag: "spi", bus: `SPI${e.bus} → ${devName(s.dev)}`, content: `MOSI ${s.mosi.map(hex8).join(" ")}  ·  MISO ${s.miso.map(hex8).join(" ")}` });
          spi.delete(e.bus);
        }
        break;
      }
      case Bus.I2cStart: {
        const tr = i2c.get(e.bus);
        if (tr && e.flags & 1) tr.parts.push("Sr");
        else i2c.set(e.bus, { t: e.tPs, parts: ["S"], err: false });
        break;
      }
      case Bus.I2cAddr: {
        const tr = i2c.get(e.bus) ?? { t: e.tPs, parts: [], err: false };
        i2c.set(e.bus, tr);
        const ack = (e.flags & 2) !== 0;
        tr.parts.push(`${hex8(e.b0)}${e.flags & 1 ? "R" : "W"}${ack ? "" : " NACK"}`);
        tr.err ||= !ack;
        break;
      }
      case Bus.I2cData: {
        const tr = i2c.get(e.bus);
        if (!tr) break;
        const ack = (e.flags & 2) !== 0;
        tr.parts.push(`${hex8(e.b0)}${ack ? "" : "~"}`);
        if (!ack && e.flags & 1) tr.err = true;
        break;
      }
      case Bus.I2cStop: {
        const tr = i2c.get(e.bus);
        if (tr) {
          tr.parts.push("P");
          pending.push({ t: tr.t, tag: "i2c", bus: `I2C${e.bus}`, content: tr.parts.join(" "), err: tr.err });
          i2c.delete(e.bus);
        }
        break;
      }
      case Bus.Irq:
        pending.push({ t: e.tPs, tag: "irq", bus: "NVIC", content: store.exceptions[e.aux] || `exception ${e.aux}` });
        break;
      case Bus.Reset:
        pending.push({ t: e.tPs, tag: "reset", bus: "RCC", content: `reset: ${RESET_CAUSES[e.b0] ?? "?"}`, err: true });
        break;
      case Bus.Fault:
        pending.push({ t: e.tPs, tag: "fault", bus: "CPU", content: "core lockup / fault", err: true });
        break;
    }
  };

  store.on("bus", (events) => {
    for (const e of events) feed(e);
    // Lines without a newline are flushed after a quiet gap.
    const t = store.t?.tPs ?? 0;
    for (const [k, u] of uart) if (t - u.last > 20e9) flushUart(k);
    if (paused || scroller.offsetParent === null) {
      if (pending.length > 4000) pending.splice(0, pending.length - 2000);
      return;
    }
    render();
  });

  const render = () => {
    const atBottom = scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight < 40;
    const frag = document.createDocumentFragment();
    for (const r of pending.splice(0)) {
      if (!show[r.tag]) continue;
      frag.append(h("tr", { class: "bus-row" }, h("td", { class: "mono" }, fmtTime(r.t)), h("td", {}, h("span", { class: `tag ${r.tag}` }, r.tag.toUpperCase())), h("td", { class: "mono" }, r.bus), h("td", { class: `bytes ${r.err ? "nack" : ""}` }, r.content)));
      count++;
    }
    tbody.append(frag);
    while (tbody.children.length > 1500) tbody.firstElementChild?.remove();
    onCount(count);
    if (atBottom) scroller.scrollTop = scroller.scrollHeight;
  };

  const box = (tag: Row["tag"], label: string) => {
    const cb = h("input", { type: "checkbox", checked: show[tag] }) as HTMLInputElement;
    cb.addEventListener("change", () => (show[tag] = cb.checked));
    return h("label", {}, cb, label);
  };
  const pauseBtn = h("button", { class: "btn small" }, "Pause");
  pauseBtn.addEventListener("click", () => {
    paused = !paused;
    pauseBtn.textContent = paused ? "Resume" : "Pause";
    if (!paused) render();
  });
  const filters = h(
    "div",
    { class: "filters", style: "padding:8px 10px;border-bottom:1px solid var(--line)" },
    box("uart", "UART"),
    box("spi", "SPI"),
    box("i2c", "I²C"),
    box("irq", "IRQ"),
    box("reset", "Resets"),
    h("span", { style: "flex:1" }),
    pauseBtn,
    h(
      "button",
      {
        class: "btn small",
        onclick: () => {
          tbody.replaceChildren();
          count = 0;
          onCount(0);
        },
      },
      "Clear",
    ),
  );
  return h("div", { style: "display:flex;flex-direction:column;height:100%" }, filters, scroller);
}

export function diagnosticsView(onCount: (n: number, errors: boolean) => void): HTMLElement {
  const list = h("div", { role: "log", "aria-label": "Diagnostics" });
  const empty = h("div", { class: "empty" }, "No diagnostics. The twin reports clock misconfiguration, unclocked peripheral access, pin-mux and electrical problems, overruns, faults and resets here.");
  let errors = 0;
  const add = (d: Diagnostic) => {
    empty.remove();
    if (d.severity === "error") errors++;
    list.prepend(
      h(
        "div",
        { class: "diag" },
        h("span", { class: `sev ${d.severity}` }, d.severity),
        h("span", { class: "src" }, d.source),
        h("span", {}, d.message, d.count && d.count > 1 ? h("span", { class: "muted" }, `  ×${d.count}`) : null),
        h("span", { class: "muted mono", style: "margin-left:auto;white-space:nowrap" }, fmtTime(d.t_ps)),
      ),
    );
    onCount(list.children.length, errors > 0);
  };
  for (const d of store.diagnostics) add(d);
  store.on("diag", add);
  return h("div", { class: "scroll", style: "height:100%" }, list, store.diagnostics.length ? null : empty);
}
