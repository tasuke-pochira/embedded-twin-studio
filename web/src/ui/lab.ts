// Lab views: physical environment, fault injection and scenario runner.

import { command, getJson, postJson, stimulus } from "../api";
import { store } from "../store";
import type { ActiveFault, ScenarioInfo, ScenarioReport } from "../types";
import { debounce, fmtTime, h, parseAddr } from "../util";
import { potListeners, potPositions } from "./board2d";

function slider(label: string, min: number, max: number, step: number, value: number, unit: string, onInput: (v: number) => void, decimals = 1) {
  const out = h("output", {}, `${value.toFixed(decimals)} ${unit}`);
  const input = h("input", { type: "range", min, max, step, value, "aria-label": label }) as HTMLInputElement;
  input.addEventListener("input", () => {
    const v = Number(input.value);
    out.textContent = `${v.toFixed(decimals)} ${unit}`;
    onInput(v);
  });
  return { el: h("label", { class: "slider" }, h("span", {}, label), input, out), input, out };
}

export function environment(): HTMLElement {
  const b = store.board!;
  const env = debounce((u: Record<string, number>) => stimulus({ type: "env", ...u }), 40);
  const pending: Record<string, number> = {};
  const set = (k: string) => (v: number) => {
    pending[k] = v;
    env({ ...pending });
  };
  const bor = b.board.bor_threshold_v;
  const vdd = slider("Supply VDD", 1.6, 3.6, 0.01, b.board.vdd, "V", set("vdd"), 2);
  vdd.el.title = `Brown-out reset below ${bor} V`;
  const parts = [
    slider("Ambient", -20, 100, 0.5, 25, "°C", set("ambient_c")),
    slider("Roll (X)", -90, 90, 1, 0, "°", set("roll_deg"), 0),
    slider("Pitch (Y)", -90, 90, 1, 0, "°", set("pitch_deg"), 0),
    slider("Vibration", 0, 4, 0.05, 0, "g", set("vibration_g"), 2),
    slider("Vib. frequency", 0, 400, 1, 50, "Hz", set("vibration_hz"), 0),
    slider("Accel noise", 0, 0.2, 0.005, 0, "g", set("accel_noise_g"), 3),
    vdd,
  ];
  const pots = b.pots.map((p) => {
    const sl = slider(`${p.id} ${p.label}`, 0, 100, 1, (100 * p.initial_volts) / b.board.vdd, "%", (v) => {
      potPositions.set(p.id, v / 100);
      stimulus({ type: "pot", id: p.id, position: v / 100 });
      potListeners.forEach((f) => f());
    }, 0);
    potListeners.add(() => {
      const pos = potPositions.get(p.id);
      if (pos !== undefined) {
        sl.input.value = String(pos * 100);
        sl.out.textContent = `${(pos * 100).toFixed(0)} %`;
      }
    });
    return sl.el;
  });
  const buttons = b.buttons.map((x) => {
    const btn = h("button", { class: "btn", title: "Press and hold" }, `Hold ${x.id} (${x.pin})`);
    btn.addEventListener("pointerdown", () => stimulus({ type: "button", id: x.id, pressed: true }));
    const up = () => stimulus({ type: "button", id: x.id, pressed: false });
    btn.addEventListener("pointerup", up);
    btn.addEventListener("pointerleave", up);
    return h("div", { style: "display:flex;gap:6px" }, btn, h("button", { class: "btn", onclick: () => stimulus({ type: "press", id: x.id, ms: 60 }) }, "Tap 60 ms"));
  });
  const bounceNote = h(
    "p",
    { class: "muted", style: "font-size:12px;margin:4px 0 0" },
    `Inputs feed the device models every 0.5 ms of simulated time: tilt/vibration → LIS3DSH, ambient + self-heating → TMP102 and the ADC temperature channel, VDD → ADC reference, LED current and brown-out (BOR ${bor} V).`,
  );
  return h("div", { class: "sliders" }, ...parts.map((p) => p.el), ...pots, ...buttons, bounceNote);
}

interface FaultField {
  key: string;
  label: string;
  kind: "number" | "select" | "text";
  value: string;
  options?: Array<[string, string]>;
  width?: string;
  /** Show only when the form values satisfy this predicate. */
  showIf?: (v: Record<string, string>) => boolean;
}

interface FaultTemplate {
  title: string;
  help: string;
  fields: FaultField[];
  duration?: boolean;
  build: (v: Record<string, string>) => Record<string, unknown> | string;
}

function templates(): FaultTemplate[] {
  const b = store.board!;
  const dataSyms = (store.firmware?.symbols ?? []).filter((s) => !s.func && s.size > 0 && s.addr >= 0x20000000).map((s) => [s.name, `${s.name} (${s.size} B)`] as [string, string]);
  const devices: Array<[string, string]> = [...b.spi_devices.map((d) => [d.id, `${d.id} ${d.kind}`] as [string, string]), ...b.i2c_devices.map((d) => [d.id, `${d.id} ${d.kind}`] as [string, string])];
  const usarts = b.consoles.map((c) => [String(c.usart), `USART${c.usart} (${c.id})`] as [string, string]);
  const irqs = store.exceptions.map((n, i) => [String(i - 16), n] as [string, string]).filter(([i, n]) => Number(i) >= 0 && n);
  return [
    {
      title: "RAM bit-flip (SEU)",
      help: "Single-event upset in a firmware variable, at an address, or anywhere in .data/.bss.",
      fields: [
        { key: "target", label: "Target", kind: "select", value: dataSyms.length ? "symbol" : "random", options: [["symbol", "Variable"], ["random", "Random .data/.bss"], ["address", "Address"]], width: "110px" },
        { key: "symbol", label: "Variable", kind: "select", value: dataSyms[0]?.[0] ?? "", options: dataSyms.length ? dataSyms : [["", "(no symbols)"]], width: "150px", showIf: (v) => v.target === "symbol" },
        { key: "offset", label: "Byte", kind: "number", value: "0", showIf: (v) => v.target === "symbol" },
        { key: "addr", label: "Address", kind: "text", value: "0x20000000", width: "100px", showIf: (v) => v.target === "address" },
        { key: "bit", label: "Bit", kind: "number", value: "0", showIf: (v) => v.target !== "random" },
      ],
      build: (v) => {
        if (v.target === "random") return { type: "bit_flip", target: "random_ram" };
        if (v.target === "address") {
          const addr = parseAddr(v.addr);
          return addr === null ? "invalid address" : { type: "bit_flip", target: "address", addr, bit: Number(v.bit) & 7 };
        }
        return v.symbol ? { type: "bit_flip", target: "symbol", name: v.symbol, offset: Number(v.offset), bit: Number(v.bit) & 7 } : "no symbol selected";
      },
    },
    { title: "Flash bit-flip", help: "Corrupt a random bit of the program image (instruction cache is invalidated).", fields: [], build: () => ({ type: "bit_flip", target: "random_flash" }) },
    {
      title: "CPU register upset",
      help: "Flip one bit of a core register mid-execution.",
      fields: [
        { key: "reg", label: "Reg", kind: "select", value: "0", options: Array.from({ length: 16 }, (_, i) => [String(i), ["sp", "lr", "pc"][i - 13] ?? `r${i}`]) },
        { key: "bit", label: "Bit", kind: "number", value: "2" },
      ],
      build: (v) => ({ type: "bit_flip", target: "core_register", reg: Number(v.reg), bit: Number(v.bit) & 31 }),
    },
    {
      title: "Brown-out",
      help: `Supply dip; below BOR (${b.board.bor_threshold_v} V) the MCU is held in reset and reboots when VDD recovers.`,
      fields: [{ key: "vdd", label: "VDD (V)", kind: "number", value: "1.8" }],
      duration: true,
      build: (v) => ({ type: "brownout", vdd: Number(v.vdd) }),
    },
    {
      title: "UART line noise",
      help: "Drop or corrupt bytes on the wire between a USART and its terminal.",
      fields: [
        { key: "usart", label: "Port", kind: "select", value: usarts[0]?.[0] ?? "2", options: usarts, width: "140px" },
        { key: "drop", label: "Drop %", kind: "number", value: "10" },
        { key: "flip", label: "Flip %", kind: "number", value: "10" },
      ],
      duration: true,
      build: (v) => ({ type: "uart_noise", usart: Number(v.usart), drop_prob: Number(v.drop) / 100, bitflip_prob: Number(v.flip) / 100 }),
    },
    {
      title: "Device failure",
      help: "Disconnect a sensor from its bus (I²C NACK / SPI MISO high) or stick its data output.",
      fields: [
        { key: "device", label: "Device", kind: "select", value: devices[0]?.[0] ?? "", options: devices, width: "130px" },
        { key: "mode", label: "Mode", kind: "select", value: "disconnected", options: [["disconnected", "Disconnected"], ["stuck", "Stuck data"]], width: "120px" },
        { key: "value", label: "Byte", kind: "number", value: "0", showIf: (v) => v.mode === "stuck" },
      ],
      duration: true,
      build: (v) => ({ type: "device", device: v.device, fault: v.mode === "stuck" ? { type: "stuck_data", value: Number(v.value) & 255 } : { type: "disconnected" } }),
    },
    {
      title: "Stuck sensor",
      help: "Freeze a physical input (the device keeps answering with a constant reading).",
      fields: [
        { key: "device", label: "Device", kind: "select", value: devices[devices.length - 1]?.[0] ?? "", options: devices, width: "130px" },
        { key: "key", label: "Input", kind: "select", value: "temperature_c", options: [["temperature_c", "Temperature °C"], ["accel_g", "Accel [x,y,z] g"]], width: "140px" },
        { key: "value", label: "Value", kind: "text", value: "85", width: "90px" },
      ],
      duration: true,
      build: (v) => {
        try {
          return { type: "sensor_stuck", device: v.device, key: v.key, value: JSON.parse(v.value) };
        } catch {
          return "value must be JSON (e.g. 85 or [0,0,1])";
        }
      },
    },
    {
      title: "Crystal drift",
      help: "HSE frequency error: every derived clock shifts; large errors break UART framing.",
      fields: [{ key: "ppm", label: "ppm", kind: "number", value: "50000" }],
      duration: true,
      build: (v) => ({ type: "clock_drift", ppm: Number(v.ppm) }),
    },
    {
      title: "LSI drift",
      help: "LSI is specified 17–47 kHz; changes the independent watchdog timeout.",
      fields: [{ key: "hz", label: "Hz", kind: "number", value: "47000" }],
      duration: true,
      build: (v) => ({ type: "lsi_frequency", hz: Number(v.hz) }),
    },
    {
      title: "Spurious interrupt",
      help: "Pend an IRQ the firmware did not expect.",
      fields: [{ key: "irq", label: "IRQ", kind: "select", value: "6", options: irqs, width: "170px" }],
      build: (v) => ({ type: "spurious_irq", irq: Number(v.irq) }),
    },
    { title: "External reset", help: "Pulse NRST.", fields: [], build: () => ({ type: "reset_pin" }) },
    {
      title: "Telemetry link",
      help: "Latency, jitter and loss between the twin and Studio clients (sync robustness).",
      fields: [
        { key: "latency", label: "Latency ms", kind: "number", value: "150" },
        { key: "jitter", label: "Jitter ms", kind: "number", value: "40" },
        { key: "drop", label: "Drop %", kind: "number", value: "20" },
      ],
      duration: true,
      build: (v) => ({ type: "link_degradation", latency_ms: Number(v.latency), jitter_ms: Number(v.jitter), drop_prob: Number(v.drop) / 100 }),
    },
  ];
}

export function faults(): { el: HTMLElement; setVisible: (v: boolean) => void } {
  const active = h("div", { class: "active-faults" });
  const grid = h("div", { class: "fault-grid" });
  const history = h("div", { style: "margin-top:12px" });
  let visible = false;

  const renderCards = () => {
    grid.replaceChildren();
    for (const tpl of templates()) {
      const inputs = new Map<string, HTMLInputElement | HTMLSelectElement>();
      const rowEls = new Map<string, HTMLElement>();
      const values = () => Object.fromEntries([...inputs].map(([k, el]) => [k, el.value]));
      const applyVisibility = () => {
        const v = values();
        for (const f of tpl.fields) rowEls.get(f.key)?.classList.toggle("hidden", f.showIf ? !f.showIf(v) : false);
      };
      const rows = tpl.fields.map((f) => {
        const el =
          f.kind === "select"
            ? (h("select", { "aria-label": f.label }, ...(f.options ?? []).map(([v, l]) => h("option", { value: v, selected: v === f.value }, l))) as HTMLSelectElement)
            : (h("input", { type: f.kind === "number" ? "number" : "text", value: f.value, "aria-label": f.label, step: "any" }) as HTMLInputElement);
        if (f.width) el.style.width = f.width;
        el.addEventListener("change", applyVisibility);
        inputs.set(f.key, el);
        const row = h("div", { class: "row" }, h("label", {}, f.label), el);
        rowEls.set(f.key, row);
        return row;
      });
      applyVisibility();
      const dur = h("input", { type: "number", value: "500", min: "0", step: "any", "aria-label": "Duration (ms)" }) as HTMLInputElement;
      const inject = h("button", { class: "btn small danger" }, "Inject");
      inject.addEventListener("click", () => {
        const fault = tpl.build(values());
        if (typeof fault === "string") return store.emit("toast", { level: "error", text: fault });
        const ms = tpl.duration && dur.value !== "" && Number(dur.value) > 0 ? Number(dur.value) : null;
        command({ cmd: "inject_fault", fault, duration_ms: ms });
        setTimeout(poll, 150);
      });
      grid.append(
        h(
          "div",
          { class: "fault-card" },
          h("h3", {}, tpl.title),
          h("p", {}, tpl.help),
          ...rows,
          tpl.duration ? h("div", { class: "row" }, h("label", {}, "Duration ms (0 = until cleared)"), dur) : null,
          inject,
        ),
      );
    }
  };
  store.on("firmware", renderCards);

  const poll = async () => {
    if (!visible) return;
    try {
      const d = await getJson<{ active_faults: ActiveFault[]; faults: Array<{ t_ps: number; label: string; detail: string; reverted_ps: number | null }> }>("/api/history");
      const now = store.t?.tPs ?? 0;
      active.replaceChildren(
        ...(d.active_faults.length
          ? d.active_faults.map((f) => h("span", { class: "chip err" }, h("span", { class: "dot" }), f.detail || String(f.spec.type), f.until_ps ? h("span", { class: "muted" }, ` ${fmtTime(Math.max(0, f.until_ps - now))} left`) : null))
          : [h("span", { class: "muted" }, "No active faults.")]),
        h("button", { class: "btn small", onclick: () => (command({ cmd: "clear_faults" }), setTimeout(poll, 150)) }, "Clear all"),
      );
      history.replaceChildren(
        h("h3", { style: "margin:0 0 6px;font-size:12px;color:var(--muted);text-transform:uppercase;letter-spacing:.08em" }, "Injection log"),
        ...d.faults
          .slice(-30)
          .reverse()
          .map((f) => h("div", { class: "diag" }, h("span", { class: "mono muted" }, fmtTime(f.t_ps)), h("span", {}, h("b", {}, f.label), " — ", f.detail), f.reverted_ps ? h("span", { class: "muted", style: "margin-left:auto" }, `reverted ${fmtTime(f.reverted_ps)}`) : null)),
      );
    } catch {
      /* transient */
    }
  };
  setInterval(poll, 1500);
  store.on("fault", () => setTimeout(poll, 100));

  renderCards();
  return {
    el: h("div", {}, active, grid, history),
    setVisible(v) {
      visible = v;
      if (v) poll();
    },
  };
}

export function scenarios(): { el: HTMLElement; setVisible: (v: boolean) => void } {
  const list = h("div", {}, h("div", { class: "empty" }, "Loading scenarios…"));
  let loaded = false;
  const load = async () => {
    try {
      const items = await getJson<ScenarioInfo[]>("/api/scenarios");
      loaded = true;
      if (!items.length) {
        list.replaceChildren(h("div", { class: "empty" }, "No scenarios found in the scenario directory."));
        return;
      }
      list.replaceChildren(
        h("p", { class: "muted", style: "font-size:12.5px;margin-top:0" }, "Each scenario runs on a private, deterministic twin (the live session is untouched) — the same harness CI uses."),
        ...items.map((sc) => {
          const result = h("div");
          const run = h("button", { class: "btn small primary" }, "Run");
          run.addEventListener("click", async () => {
            run.disabled = true;
            run.textContent = "Running…";
            try {
              const r = await postJson<ScenarioReport>("/api/scenarios/run", { file: sc.file });
              result.replaceChildren(
                h("div", { class: `verdict ${r.passed ? "pass" : "fail"}` }, r.passed ? "PASS" : "FAIL", h("span", { class: "muted", style: "font-weight:400" }, `  ${r.wall_ms.toFixed(0)} ms wall · ${r.realtime_factor.toFixed(0)}× real time · avg ${r.snapshot.power.avg_ma.toFixed(2)} mA · Tj ${r.snapshot.junction_c.toFixed(1)} °C`)),
                h("ul", { class: "assertions" }, ...r.assertions.map((a) => h("li", { class: a.passed ? "" : "nack" }, `${a.passed ? "✓" : "✗"} ${String(a.expectation.type)}: ${a.detail}`))),
              );
            } catch (e) {
              result.replaceChildren(h("div", { class: "verdict fail" }, String((e as Error).message)));
            }
            run.disabled = false;
            run.textContent = "Run";
          });
          return h(
            "div",
            { class: "scenario" },
            h("header", {}, h("h3", {}, sc.name), h("span", { class: "muted", style: "font-size:12px" }, `${sc.duration_ms} ms · ${sc.faults} fault(s) · ${sc.expectations} check(s)`), h("span", { style: "flex:1" }), run),
            h("p", {}, sc.description),
            result,
          );
        }),
      );
    } catch (e) {
      list.replaceChildren(h("div", { class: "empty" }, `Could not load scenarios: ${(e as Error).message}`));
    }
  };
  return {
    el: list,
    setVisible(v) {
      if (v && !loaded) load();
    },
  };
}
