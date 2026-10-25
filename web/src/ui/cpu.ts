// Core state: registers, xPSR flags, mode/stack, NVIC and disassembly with
// clickable breakpoints and symbol navigation.

import { command, getJson } from "../api";
import { nvicBit } from "../proto";
import { store } from "../store";
import type { DisasmLine } from "../types";
import { h, hex32, parseAddr } from "../util";

const NAMES = ["r0", "r1", "r2", "r3", "r4", "r5", "r6", "r7", "r8", "r9", "r10", "r11", "r12", "sp", "lr", "pc", "xpsr", "msp", "psp", "primask", "basepri", "faultmask", "control"];

export function cpu(): HTMLElement {
  const grid = h("div", { class: "cpu-grid" });
  const cells = NAMES.map((n) => {
    const v = h("span", {}, "–");
    const el = h("div", {}, h("span", { class: "k" }, n), v);
    grid.append(el);
    return { el, v, last: -1 };
  });
  const flags = h("div", { class: "flags", "aria-label": "APSR flags" });
  const flagEls = ["N", "Z", "C", "V", "Q", "T"].map((f) => {
    const el = h("span", { class: "flag", title: f }, f);
    flags.append(el);
    return el;
  });
  const mode = h("div", { class: "muted mono", style: "font-size:12.5px" });
  const nvic = h("div", { class: "nvic" });
  const symInput = h("input", { type: "search", placeholder: "Go to symbol or 0xADDR", list: "twin-symbols", "aria-label": "Go to symbol or address" }) as HTMLInputElement;
  const symList = h("datalist", { id: "twin-symbols" });
  const disasm = h("div", { class: "disasm", role: "list" });
  let follow = true;
  let viewAddr: number | null = null;
  let lastPc = -1;
  let lastFetch = 0;
  let breakpoints = new Set<number>();

  const fillSymbols = () => {
    symList.replaceChildren(...(store.firmware?.symbols ?? []).filter((s) => s.func).map((s) => h("option", { value: s.name })));
  };
  store.on("firmware", fillSymbols);
  fillSymbols();

  symInput.addEventListener("change", () => {
    const q = symInput.value.trim();
    if (!q) {
      follow = true;
      return refresh(true);
    }
    const sym = store.firmware?.symbols.find((s) => s.name === q);
    const addr = sym ? sym.addr : parseAddr(q);
    if (addr === null) return store.emit("toast", { level: "error", text: `Unknown symbol ${q}` });
    follow = false;
    viewAddr = addr;
    refresh(true);
  });

  async function refresh(force = false) {
    const t = store.t;
    if (!t) return;
    const pc = t.regs[15];
    const now = performance.now();
    const running = t.runState === 1;
    if (!force && (pc === lastPc || (running && now - lastFetch < 300))) return;
    lastFetch = now;
    lastPc = pc;
    const addr = follow ? Math.max(0, pc - 20) : (viewAddr ?? pc);
    try {
      const d = await getJson<{ pc: number; lines: DisasmLine[]; breakpoints: number[] }>(`/api/disasm?addr=0x${addr.toString(16)}&count=36`);
      breakpoints = new Set(d.breakpoints);
      disasm.replaceChildren(
        ...d.lines.flatMap((l) => {
          const out: HTMLElement[] = [];
          if (l.symbol) out.push(h("div", { class: "sym" }, `<${l.symbol}>`));
          const bp = h("span", { class: `bp ${breakpoints.has(l.addr) ? "on" : ""}`, title: "Toggle breakpoint", role: "button", "aria-label": `Toggle breakpoint at ${hex32(l.addr)}` }, "●");
          bp.addEventListener("click", () => {
            const on = breakpoints.has(l.addr);
            command({ cmd: on ? "clear_breakpoint" : "set_breakpoint", addr: l.addr });
            if (on) breakpoints.delete(l.addr);
            else breakpoints.add(l.addr);
            bp.classList.toggle("on", !on);
          });
          out.push(h("div", { class: `line ${l.addr === d.pc ? "pc" : ""}`, role: "listitem" }, bp, h("span", { class: "muted" }, l.addr.toString(16).padStart(8, "0")), l.text));
          return out;
        }),
      );
    } catch {
      /* transient (e.g. reconnect) */
    }
  }

  store.on("telemetry", (t) => {
    if (grid.offsetParent === null) return;
    t.regs.forEach((v, i) => {
      const c = cells[i];
      if (!c) return;
      if (v !== c.last) {
        c.v.textContent = hex32(v);
        c.el.classList.toggle("changed", c.last !== -1 && t.runState !== 1);
        c.last = v;
      }
    });
    const xpsr = t.regs[16];
    [31, 30, 29, 28, 27, 24].forEach((bit, i) => flagEls[i].classList.toggle("on", ((xpsr >>> bit) & 1) === 1));
    const ipsr = xpsr & 0x1ff;
    const control = t.regs[22];
    const handler = ipsr !== 0;
    mode.textContent = `${handler ? `Handler · ${store.exceptions[ipsr] ?? `#${ipsr}`}` : "Thread"} · ${!handler && control & 2 ? "PSP" : "MSP"} · ${control & 1 && !handler ? "unprivileged" : "privileged"}${t.regs[19] ? " · PRIMASK" : ""}${t.regs[20] ? ` · BASEPRI=0x${t.regs[20].toString(16)}` : ""}`;
    const [pend, act, en] = t.nvic;
    const items: HTMLElement[] = [];
    for (let e = 2; e < 98; e++) {
      const p = nvicBit(pend, e);
      const a = nvicBit(act, e);
      const enabled = e < 16 ? p || a : nvicBit(en, e);
      if (!enabled && !p && !a) continue;
      items.push(h("span", { class: a ? "active" : p ? "pending" : "", title: a ? "active" : p ? "pending" : "enabled" }, store.exceptions[e] || `#${e}`));
    }
    nvic.replaceChildren(...(items.length ? items : [h("span", { class: "muted" }, "no interrupts enabled")]));
    refresh();
  });
  store.on("stop", () => {
    follow = true;
    symInput.value = "";
    refresh(true);
  });

  return h(
    "div",
    {},
    grid,
    flags,
    mode,
    h("h3", { style: "margin:12px 0 0;font-size:12px;color:var(--muted);text-transform:uppercase;letter-spacing:.08em" }, "NVIC"),
    nvic,
    h("div", { style: "display:flex;gap:6px;margin-top:12px" }, symInput, symList, h("button", { class: "btn small", onclick: () => command({ cmd: "step", count: 1 }) }, "Step"), h("button", { class: "btn small", onclick: () => command({ cmd: "step", count: 100 }) }, "×100")),
    disasm,
  );
}
