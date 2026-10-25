// Register viewer: every modelled peripheral, field decode with meanings,
// change highlighting, clock-gating awareness and in-place editing.

import { command } from "../api";
import { store } from "../store";
import type { FieldDesc, PeripheralDesc } from "../types";
import { field, h, hex32, parseAddr } from "../util";

const GROUP_ORDER = ["core", "clock", "system", "gpio", "timer", "serial", "analog"];
const GROUP_LABEL: Record<string, string> = { core: "Core", clock: "Clocks", system: "System", gpio: "GPIO", timer: "Timers", serial: "Serial", analog: "Analog" };

/** RCC enable register + bit gating a peripheral, if any. */
function clockGate(name: string): [string, number] | null {
  let m = /^GPIO([A-I])$/.exec(name);
  if (m) return ["AHB1ENR", m[1].charCodeAt(0) - 65];
  m = /^TIM([2-7])$/.exec(name);
  if (m) return ["APB1ENR", Number(m[1]) - 2];
  const table: Record<string, [string, number]> = {
    TIM1: ["APB2ENR", 0],
    USART1: ["APB2ENR", 4],
    USART6: ["APB2ENR", 5],
    USART2: ["APB1ENR", 17],
    USART3: ["APB1ENR", 18],
    SPI1: ["APB2ENR", 12],
    SPI2: ["APB1ENR", 14],
    SPI3: ["APB1ENR", 15],
    I2C1: ["APB1ENR", 21],
    I2C2: ["APB1ENR", 22],
    I2C3: ["APB1ENR", 23],
    ADC1: ["APB2ENR", 8],
    ADC_Common: ["APB2ENR", 8],
    SYSCFG: ["APB2ENR", 14],
    PWR: ["APB1ENR", 28],
    CRC: ["AHB1ENR", 12],
  };
  return table[name] ?? null;
}

export function clocked(name: string): boolean {
  const gate = clockGate(name);
  if (!gate) return true;
  const v = store.reg("RCC", gate[0]);
  return v === undefined ? true : ((v >>> gate[1]) & 1) === 1;
}

const PRE_AHB = ["/1", "/1", "/1", "/1", "/1", "/1", "/1", "/1", "/2", "/4", "/8", "/16", "/64", "/128", "/256", "/512"];
const PRE_APB = ["/1", "/1", "/1", "/1", "/2", "/4", "/8", "/16"];

/** Human meaning of a field value, where one is well defined. */
export function meaning(periph: string, f: FieldDesc, v: number): string | null {
  const n = f.name;
  if (/^MODER\d+$/.test(n)) return ["Input", "Output", "Alternate", "Analog"][v];
  if (/^PUPDR\d+$/.test(n)) return ["Float", "Pull-up", "Pull-down", "—"][v];
  if (/^OSPEEDR\d+$/.test(n)) return ["Low", "Medium", "High", "Very high"][v];
  if (/^OT\d+$/.test(n)) return v ? "Open-drain" : "Push-pull";
  if (/^AFR\d+$/.test(n)) return `AF${v}`;
  if (/^OC\dM$/.test(n)) return ["Frozen", "Active on match", "Inactive on match", "Toggle", "Force low", "Force high", "PWM 1", "PWM 2"][v];
  if (/^CC\dS$/.test(n)) return ["Output", "Input TI", "Input alt", "Input TRC"][v];
  if (periph === "RCC" && (n === "SW" || n === "SWS")) return ["HSI", "HSE", "PLL", "—"][v];
  if (periph === "RCC" && n === "HPRE") return PRE_AHB[v];
  if (periph === "RCC" && (n === "PPRE1" || n === "PPRE2")) return PRE_APB[v];
  if (periph === "RCC" && n === "PLLP") return ["/2", "/4", "/6", "/8"][v];
  if (periph === "RCC" && n === "PLLSRC") return v ? "HSE" : "HSI";
  if (/^SPI/.test(periph) && n === "BR") return `fPCLK/${2 << v}`;
  if (/^USART/.test(periph) && n === "STOP") return ["1", "0.5", "2", "1.5"][v] + " stop";
  if (periph === "ADC1" && n === "RES") return ["12-bit", "10-bit", "8-bit", "6-bit"][v];
  if (periph === "ADC1" && /^SMP\d+$/.test(n)) return `${[3, 15, 28, 56, 84, 112, 144, 480][v]} cyc`;
  if (periph === "ADC_Common" && n === "ADCPRE") return `PCLK2/${2 * (v + 1)}`;
  if (periph === "FLASH" && n === "LATENCY") return `${v} WS`;
  if (periph === "IWDG" && n === "PR") return `/${4 << v}`;
  if (periph === "SYSCFG" && /^EXTI\d+$/.test(n)) return `P${String.fromCharCode(65 + v)}`;
  if (periph === "SCB" && n === "VECTACTIVE") return v ? (store.exceptions[v] ?? `#${v}`) : "Thread";
  if (periph === "SCB" && n === "VECTPENDING") return v ? (store.exceptions[v] ?? `#${v}`) : "none";
  return null;
}

export function registers(): HTMLElement {
  const list = h("div", { class: "periph-list" });
  const search = h("input", { type: "search", placeholder: "Filter…", "aria-label": "Filter peripherals" }) as HTMLInputElement;
  const detail = h("div", { class: "reg-detail" });
  const root = h("div", { class: "regs" }, list, detail);
  let current: PeripheralDesc | null = null;
  const buttons = new Map<string, HTMLButtonElement>();
  let rows: Array<{ idx: number; el: HTMLDetailsElement; val: HTMLElement; bits: HTMLElement; reg: PeripheralDesc["registers"][number]; last: number }> = [];

  const renderList = () => {
    list.replaceChildren(search);
    buttons.clear();
    const q = search.value.trim().toUpperCase();
    const groups = new Map<string, PeripheralDesc[]>();
    for (const p of store.peripherals) {
      if (q && !p.name.includes(q) && !p.description.toUpperCase().includes(q)) continue;
      if (!groups.has(p.group)) groups.set(p.group, []);
      groups.get(p.group)!.push(p);
    }
    for (const g of GROUP_ORDER) {
      const ps = groups.get(g);
      if (!ps) continue;
      list.append(h("div", { class: "grp" }, GROUP_LABEL[g] ?? g));
      for (const p of ps) {
        const b = h("button", { title: p.description, "aria-current": String(p === current), onclick: () => select(p) }, p.name, h("span", { class: "muted" }, ""));
        buttons.set(p.name, b);
        list.append(b);
      }
    }
    refreshClocks();
  };
  search.addEventListener("input", renderList);

  const refreshClocks = () => {
    for (const [name, b] of buttons) {
      const on = clocked(name);
      b.classList.toggle("off", !on);
      (b.lastChild as HTMLElement).textContent = on ? "" : "off";
    }
  };

  const renderBits = (r: PeripheralDesc["registers"][number], v: number, periph: string) => {
    const frag = document.createDocumentFragment();
    for (const f of r.fields) {
      const fv = field(v, f.lsb, f.width);
      const m = meaning(periph, f, fv);
      const bits = f.width === 1 ? `[${f.lsb}]` : `[${f.lsb + f.width - 1}:${f.lsb}]`;
      const val = f.width === 1 ? String(fv) : f.width > 8 ? `0x${fv.toString(16).toUpperCase()}` : String(fv);
      frag.append(h("div", { class: `bitfield ${fv ? "set" : ""}`, title: `${f.name}${bits}` }, h("span", {}, f.name), h("span", {}, m ? `${val} ${m}` : val)));
    }
    return frag;
  };

  function select(p: PeripheralDesc) {
    current = p;
    for (const [name, b] of buttons) b.setAttribute("aria-current", String(name === p.name));
    rows = [];
    const header = h(
      "div",
      { style: "padding:10px 10px 4px" },
      h("div", { style: "font-weight:650;font-family:var(--mono)" }, `${p.name} `, h("span", { class: "muted" }, hex32(p.base))),
      h("div", { class: "muted", style: "font-size:12.5px" }, p.description),
    );
    const banner = h("div", { class: "banner hidden", style: "margin:6px 10px" }, `${p.name} has its bus clock disabled in RCC: registers read as 0 and writes are ignored (as on silicon).`);
    detail.replaceChildren(header, banner);
    for (const r of p.registers) {
      const idx = store.order.findIndex(([pn, rn]) => pn === p.name && rn === r.name);
      const val = h("span", { class: "val", title: "Click to write a new value" });
      val.addEventListener("click", (e) => {
        e.preventDefault();
        e.stopPropagation();
        const cur = idx >= 0 && store.t ? store.t.registers[idx] : 0;
        const input = window.prompt(`Write ${p.name}.${r.name} (${hex32(r.addr)})`, hex32(cur));
        if (input === null) return;
        const v = parseAddr(input);
        if (v === null) return store.emit("toast", { level: "error", text: `Invalid value: ${input}` });
        command({ cmd: "write_memory", addr: r.addr, value: v, size: 4 });
      });
      const bits = h("div", { class: "bits" });
      const el = h("details", { class: "reg-row" }, h("summary", {}, h("span", {}, r.name, " ", h("span", { class: "addr" }, hex32(r.addr))), val, h("span", { class: "muted" }, `${r.fields.length} fields`)), bits) as HTMLDetailsElement;
      el.addEventListener("toggle", () => {
        if (el.open) update(true);
      });
      detail.append(el);
      rows.push({ idx, el, val, bits, reg: r, last: -1 });
    }
    update(true);
  }

  const update = (force = false) => {
    const t = store.t;
    if (!t || !current) return;
    const banner = detail.querySelector(".banner");
    banner?.classList.toggle("hidden", clocked(current.name));
    for (const row of rows) {
      if (row.idx < 0) continue;
      const v = t.registers[row.idx] >>> 0;
      if (v === row.last && !force) continue;
      if (row.last !== -1 && v !== row.last) {
        row.el.classList.remove("changed");
        void row.el.offsetWidth;
        row.el.classList.add("changed");
      }
      row.last = v;
      row.val.textContent = hex32(v);
      if (row.el.open) row.bits.replaceChildren(renderBits(row.reg, v, current.name));
    }
  };

  let lastClockCheck = 0;
  store.on("telemetry", () => {
    if (root.offsetParent === null) return;
    update();
    if (performance.now() - lastClockCheck > 500) {
      lastClockCheck = performance.now();
      refreshClocks();
    }
  });

  renderList();
  const first = store.peripherals.find((p) => p.name === "GPIOD") ?? store.peripherals[0];
  if (first) select(first);
  return root;
}
