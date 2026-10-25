// Interactive SVG PCB view generated from the board description.
// Coordinates are millimetres (viewBox = board outline).

import { stimulus } from "../api";
import { store } from "../store";
import type { BoardConfig } from "../types";
import { fmtHz, h, s } from "../util";

const ACTIVITY_MS = 120;

type Pt = [number, number];

/** Point on the MCU package edge facing `p`, and an L-shaped route to it. */
function route(b: BoardConfig, p: Pt): string {
  const [mx, my] = b.layout.mcu_at;
  const half = b.layout.mcu_size_mm / 2 + 1.2;
  const dx = p[0] - mx;
  const dy = p[1] - my;
  if (Math.abs(dx) > Math.abs(dy)) {
    const ex = mx + Math.sign(dx) * half;
    const ey = my + Math.max(-half + 1, Math.min(half - 1, dy * 0.35));
    return `M${ex},${ey} L${(ex + p[0]) / 2},${ey} L${(ex + p[0]) / 2},${p[1]} L${p[0]},${p[1]}`;
  }
  const ey = my + Math.sign(dy) * half;
  const ex = mx + Math.max(-half + 1, Math.min(half - 1, dx * 0.35));
  return `M${ex},${ey} L${ex},${(ey + p[1]) / 2} L${p[0]},${(ey + p[1]) / 2} L${p[0]},${p[1]}`;
}

export function board2d(): HTMLElement {
  const b = store.board!;
  const { width_mm: W, height_mm: H } = b.layout;
  const svg = s("svg", { viewBox: `0 0 ${W} ${H}`, role: "img", "aria-label": `${b.board.name} PCB` });
  const defs = s("defs");
  svg.append(defs);
  b.leds.forEach((l, i) => {
    const g = s("radialGradient", { id: `glow${i}` }, s("stop", { offset: "0", "stop-color": l.color, "stop-opacity": "0.95" }), s("stop", { offset: "1", "stop-color": l.color, "stop-opacity": "0" }));
    defs.append(g);
  });
  defs.append(
    s("linearGradient", { id: "chipgrad", x1: "0", y1: "0", x2: "0", y2: "1" }, s("stop", { offset: "0", "stop-color": "#2a2f36" }), s("stop", { offset: "1", "stop-color": "#15181c" })),
  );

  // Board, mounting holes, silkscreen.
  svg.append(s("rect", { x: 0.6, y: 0.6, width: W - 1.2, height: H - 1.2, rx: 3, fill: "var(--pcb)", stroke: "var(--pcb-edge)", "stroke-width": 1.2 }));
  for (const [x, y] of [
    [3.5, 3.5],
    [W - 3.5, 3.5],
    [3.5, H - 3.5],
    [W - 3.5, H - 3.5],
  ]) {
    svg.append(s("circle", { cx: x, cy: y, r: 1.6, fill: "#0b1a12", stroke: "var(--copper)", "stroke-width": 0.5 }));
  }
  svg.append(s("text", { x: W / 2, y: 3.4, class: "pcb-sub", "text-anchor": "middle" }, `${b.board.name} rev A`));

  const traces = new Map<string, SVGPathElement>();
  const trace = (key: string, p: Pt) => {
    const path = s("path", { d: route(b, p), class: "pcb-trace" });
    svg.append(path);
    traces.set(key, path);
  };
  b.leds.forEach((l) => trace(`led:${l.id}`, l.at));
  b.buttons.forEach((x) => trace(`btn:${x.id}`, x.at));
  b.pots.forEach((x) => trace(`pot:${x.id}`, x.at));
  b.consoles.forEach((c) => trace(`uart:${c.usart}`, c.at));
  b.spi_devices.forEach((d, i) => trace(`spi:${i}`, d.at));
  b.i2c_devices.forEach((d) => trace(`i2c:${d.i2c}`, d.at));

  // MCU package (LQFP100) with pins.
  const [mx, my] = b.layout.mcu_at;
  const ms = b.layout.mcu_size_mm;
  const mcu = s("g");
  const pins = s("g", { fill: "#b9bec5" });
  for (let i = 0; i < 25; i++) {
    const o = -ms / 2 + 0.9 + i * ((ms - 1.8) / 24);
    pins.append(s("rect", { x: mx + o - 0.12, y: my - ms / 2 - 1.1, width: 0.24, height: 1.1 }));
    pins.append(s("rect", { x: mx + o - 0.12, y: my + ms / 2, width: 0.24, height: 1.1 }));
    pins.append(s("rect", { x: mx - ms / 2 - 1.1, y: my + o - 0.12, width: 1.1, height: 0.24 }));
    pins.append(s("rect", { x: mx + ms / 2, y: my + o - 0.12, width: 1.1, height: 0.24 }));
  }
  const body = s("rect", { x: mx - ms / 2, y: my - ms / 2, width: ms, height: ms, rx: 0.8, fill: "url(#chipgrad)", stroke: "#444b55", "stroke-width": 0.2 });
  const heat = s("rect", { x: mx - ms / 2, y: my - ms / 2, width: ms, height: ms, rx: 0.8, fill: "#ff5a1f", opacity: 0 });
  const clk = s("text", { x: mx, y: my + 3, class: "pcb-sub", "text-anchor": "middle" }, "");
  const state = s("text", { x: mx, y: my + 5.4, class: "pcb-sub", "text-anchor": "middle" }, "");
  mcu.append(pins, body, heat, s("circle", { cx: mx - ms / 2 + 1.6, cy: my - ms / 2 + 1.6, r: 0.5, fill: "#0c0e11" }));
  mcu.append(s("text", { x: mx, y: my - 0.6, class: "pcb-label", "text-anchor": "middle" }, "STM32"), s("text", { x: mx, y: my + 1.4, class: "pcb-sub", "text-anchor": "middle" }, b.board.mcu.replace("STM32", "")), clk, state);
  svg.append(mcu);

  // LEDs.
  const leds = b.leds.map((l, i) => {
    const [x, y] = l.at;
    const glow = s("circle", { cx: x, cy: y, r: 2, fill: `url(#glow${i})`, opacity: 0 });
    const lens = s("rect", { x: x - 1.6, y: y - 1, width: 3.2, height: 2, rx: 0.4, fill: l.color, "fill-opacity": 0.15, stroke: "#0b0b0b", "stroke-width": 0.2 });
    const label = s("text", { x, y: y + 3.6, class: "pcb-label", "text-anchor": "middle" }, l.id);
    const sub = s("text", { x, y: y + 5.6, class: "pcb-sub", "text-anchor": "middle" }, l.pin);
    svg.append(glow, lens, label, sub);
    return { glow, lens, sub, pin: l.pin };
  });

  // Buttons: press-and-hold.
  const buttons = b.buttons.map((cfg) => {
    const [x, y] = cfg.at;
    const cap = s("circle", { cx: x, cy: y, r: 2.1, fill: "#1f6feb", stroke: "#0b2a5a", "stroke-width": 0.3 });
    const g = s(
      "g",
      { class: "pcb-hit", role: "button", tabindex: 0, "aria-label": `Press ${cfg.id} (${cfg.pin})` },
      s("rect", { x: x - 3, y: y - 3, width: 6, height: 6, rx: 0.8, fill: "#2b2f36", class: "pcb-outline", stroke: "#555", "stroke-width": 0.25 }),
      cap,
      s("text", { x, y: y + 5.6, class: "pcb-label", "text-anchor": "middle" }, `${cfg.id} ${cfg.label}`),
    );
    const press = (on: boolean) => stimulus({ type: "button", id: cfg.id, pressed: on });
    g.addEventListener("pointerdown", (e) => {
      (e.currentTarget as Element).setPointerCapture?.((e as PointerEvent).pointerId);
      press(true);
    });
    g.addEventListener("pointerup", () => press(false));
    g.addEventListener("pointercancel", () => press(false));
    g.addEventListener("keydown", (e) => {
      if ((e as KeyboardEvent).key === " " || (e as KeyboardEvent).key === "Enter") stimulus({ type: "press", id: cfg.id, ms: 80 });
    });
    svg.append(g);
    return { cap };
  });

  // Potentiometers: drag vertically or use the wheel.
  const pots = b.pots.map((cfg) => {
    const [x, y] = cfg.at;
    const pointer = s("line", { x1: x, y1: y, x2: x, y2: y - 2.6, stroke: "#f3f4f6", "stroke-width": 0.5, "stroke-linecap": "round" });
    const value = s("text", { x, y: y + 6.6, class: "pcb-sub", "text-anchor": "middle" }, "");
    if (!potPositions.has(cfg.id)) potPositions.set(cfg.id, cfg.initial_volts / b.board.vdd);
    const set = (p: number) => {
      const pos = Math.max(0, Math.min(1, p));
      potPositions.set(cfg.id, pos);
      stimulus({ type: "pot", id: cfg.id, position: pos });
      drawPots();
    };
    const g = s(
      "g",
      { class: "pcb-hit", role: "slider", tabindex: 0, "aria-label": `${cfg.id} potentiometer`, "aria-valuemin": 0, "aria-valuemax": 100 },
      s("circle", { cx: x, cy: y, r: 3.4, fill: "#3a3f47", stroke: "#7d8590", "stroke-width": 0.3, class: "pcb-outline" }),
      s("circle", { cx: x, cy: y, r: 2.4, fill: "#5b626d" }),
      pointer,
      s("text", { x, y: y + 4.8, class: "pcb-label", "text-anchor": "middle" }, cfg.id),
      value,
    );
    const pos = () => potPositions.get(cfg.id) ?? 0;
    let drag: { y: number; p: number } | null = null;
    g.addEventListener("pointerdown", (e) => {
      const pe = e as PointerEvent;
      (e.currentTarget as Element).setPointerCapture?.(pe.pointerId);
      drag = { y: pe.clientY, p: pos() };
    });
    g.addEventListener("pointermove", (e) => {
      if (drag) set(drag.p + (drag.y - (e as PointerEvent).clientY) / 150);
    });
    g.addEventListener("pointerup", () => (drag = null));
    g.addEventListener("wheel", (e) => {
      e.preventDefault();
      set(pos() - Math.sign((e as WheelEvent).deltaY) * 0.05);
    });
    g.addEventListener("keydown", (e) => {
      const k = (e as KeyboardEvent).key;
      if (k === "ArrowUp" || k === "ArrowRight") set(pos() + 0.05);
      if (k === "ArrowDown" || k === "ArrowLeft") set(pos() - 0.05);
    });
    svg.append(g);
    return { pointer, value, g, x, y, id: cfg.id };
  });
  function drawPots() {
    for (const p of pots) {
      const pos = potPositions.get(p.id) ?? 0;
      p.pointer.setAttribute("transform", `rotate(${-135 + 270 * pos} ${p.x} ${p.y})`);
      p.value.textContent = `${(pos * b.board.vdd).toFixed(2)} V`;
      p.g.setAttribute("aria-valuenow", String(Math.round(pos * 100)));
    }
  }
  drawPots();
  potListeners.add(drawPots);

  // Chips: SPI/I2C devices and the console header.
  const chip = (at: Pt, title: string, sub: string) => {
    const [x, y] = at;
    const outline = s("rect", { x: x - 5, y: y - 2.6, width: 10, height: 5.2, rx: 0.6, fill: "url(#chipgrad)", stroke: "#555", "stroke-width": 0.25 });
    svg.append(outline, s("text", { x, y: y - 0.1, class: "pcb-label", "text-anchor": "middle" }, title), s("text", { x, y: y + 1.9, class: "pcb-sub", "text-anchor": "middle" }, sub));
    return outline;
  };
  const spiChips = b.spi_devices.map((d) => chip(d.at, d.id, `${d.kind.toUpperCase()} · SPI${d.spi}`));
  const i2cChips = b.i2c_devices.map((d) => chip(d.at, d.id, `${d.kind.toUpperCase()} · 0x${d.address.toString(16)}`));
  const consoles = b.consoles.map((c) => {
    const [x, y] = c.at;
    const tx = s("circle", { cx: x - 2, cy: y - 3.8, r: 0.7, fill: "#3b2a0a" });
    const rx = s("circle", { cx: x + 2, cy: y - 3.8, r: 0.7, fill: "#0a2a3b" });
    const g = s("g", {}, s("rect", { x: x - 5, y: y - 2, width: 10, height: 4, rx: 0.4, fill: "#111", stroke: "#666", "stroke-width": 0.25 }));
    for (let i = 0; i < 4; i++) g.append(s("rect", { x: x - 3.9 + i * 2.4, y: y - 0.7, width: 1.4, height: 1.4, fill: "#d4af37" }));
    svg.append(g, tx, rx, s("text", { x, y: y + 4, class: "pcb-label", "text-anchor": "middle" }, c.id), s("text", { x, y: y + 6, class: "pcb-sub", "text-anchor": "middle" }, `USART${c.usart} · ${c.baud}`));
    return { tx, rx, usart: c.usart };
  });

  const tempChip = h("span", { class: "chip" });
  const vddChip = h("span", { class: "chip" });
  const resetChip = h("span", { class: "chip" });
  const bars = b.leds.map((l) => {
    const fill = h("i", { style: `background:${l.color}` });
    const pct = h("b", {}, "0%");
    return { el: h("div", { class: "duty" }, h("span", { class: "mono" }, l.id), h("span", { class: "bar" }, fill), pct), fill, pct };
  });
  let resets = 0;
  store.on("reset", () => resets++);
  const wrap = h("div", { class: "board-wrap" }, svg);
  const status = h("div", { class: "board-status" }, h("div", { class: "chips" }, tempChip, vddChip, resetChip), h("div", { class: "duties" }, ...bars.map((x) => x.el)));
  const root = h("div", {}, wrap, status);

  let visible = true;
  new IntersectionObserver((e) => (visible = e[0].isIntersecting)).observe(root);

  const tick = () => {
    requestAnimationFrame(tick);
    const t = store.t;
    if (!t || !visible || root.offsetParent === null) return;
    const now = performance.now();
    leds.forEach((l, i) => {
      const d = t.ledDuty[i] ?? 0;
      l.glow.setAttribute("opacity", d.toFixed(3));
      l.glow.setAttribute("r", (2 + 4.5 * d).toFixed(2));
      l.lens.setAttribute("fill-opacity", (0.15 + 0.85 * d).toFixed(3));
      l.sub.textContent = `${l.pin} ${(d * 100).toFixed(0)}%`;
    });
    buttons.forEach((bt, i) => bt.cap.setAttribute("fill", t.buttons[i] ? "#f5a524" : "#1f6feb"));
    for (const [key, path] of traces) {
      const [kind, id] = key.split(":");
      let active = false;
      if (kind === "uart") active = now - (store.activity.get(`uart:${id}:tx`) ?? 0) < ACTIVITY_MS || now - (store.activity.get(`uart:${id}:rx`) ?? 0) < ACTIVITY_MS;
      else if (kind === "spi") active = now - (store.activity.get(`spi:${id}`) ?? 0) < ACTIVITY_MS;
      else if (kind === "i2c") active = now - (store.activity.get(`i2c:${id}`) ?? 0) < ACTIVITY_MS;
      else if (kind === "led") active = (t.ledDuty[b.leds.findIndex((l) => l.id === id)] ?? 0) > 0.02;
      else if (kind === "btn") active = t.buttons[b.buttons.findIndex((x) => x.id === id)] === 1;
      path.classList.toggle("active", active);
    }
    spiChips.forEach((c, i) => c.setAttribute("stroke", now - (store.activity.get(`spi:${i}`) ?? 0) < ACTIVITY_MS ? "#60a5fa" : "#555"));
    i2cChips.forEach((c, i) => c.setAttribute("stroke", now - (store.activity.get(`i2c:${b.i2c_devices[i].i2c}`) ?? 0) < ACTIVITY_MS ? "#c084fc" : "#555"));
    consoles.forEach((c) => {
      c.tx.setAttribute("fill", now - (store.activity.get(`uart:${c.usart}:tx`) ?? 0) < ACTIVITY_MS ? "#f5a524" : "#3b2a0a");
      c.rx.setAttribute("fill", now - (store.activity.get(`uart:${c.usart}:rx`) ?? 0) < ACTIVITY_MS ? "#22d3ee" : "#0a2a3b");
    });
    const rise = Math.max(0, Math.min(1, (t.junctionC - 30) / 50));
    heat.setAttribute("opacity", (rise * 0.55).toFixed(3));
    clk.textContent = fmtHz(t.hclk);
    state.textContent = ["", "WFI", "STOP", "LOCKUP", "RESET"][t.coreState] ?? "";
    state.setAttribute("fill", t.coreState >= 3 ? "#ff6b6b" : "#a9cbb8");
    tempChip.innerHTML = `Tj <b>${t.junctionC.toFixed(1)} °C</b> · board <b>${t.boardC.toFixed(1)} °C</b>`;
    vddChip.innerHTML = `VDD <b>${t.vdd.toFixed(2)} V</b> · <b>${t.power[0].toFixed(1)} mA</b>`;
    vddChip.className = `chip ${t.coreState === 4 ? "err" : ""}`;
    resetChip.innerHTML = `resets <b>${resets}</b>`;
    bars.forEach((x, i) => {
      const d = t.ledDuty[i] ?? 0;
      x.fill.style.width = `${(d * 100).toFixed(1)}%`;
      x.pct.textContent = `${(d * 100).toFixed(0)}%`;
    });
  };
  requestAnimationFrame(tick);

  return root;
}

/** Last commanded potentiometer positions (shared with the environment panel). */
export const potPositions = new Map<string, number>();
/** Redraw hooks run when another control changes a potentiometer. */
export const potListeners = new Set<() => void>();
