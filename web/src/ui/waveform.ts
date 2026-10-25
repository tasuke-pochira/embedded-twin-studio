// Logic analyser: digital lanes with protocol decode overlays, IRQ lane and
// supply-current analog lane. Rendering is O(edges + pixels) via per-pixel
// level buckets, so dense PWM stays cheap at any zoom.

import { Bus, type BusRecord } from "../proto";
import { store, upperBound } from "../store";
import { cssVar, fmtSpan, fmtTime, h, hex8, parsePin } from "../util";

interface Decode {
  t0: number;
  t1: number;
  text: string;
  err?: boolean;
}

interface Lane {
  label: string;
  sub: string;
  kind: "digital" | "irq" | "analog";
  port?: number;
  pin?: number;
  color: string;
  decode?: (t0: number, t1: number) => Decode[];
}

const GUTTER = 108;
const AXIS = 24;
const LANE_H = 30;
const ANALOG_H = 64;
const SPANS: Array<[string, number]> = [
  ["100 µs", 100e6],
  ["1 ms", 1e9],
  ["10 ms", 10e9],
  ["100 ms", 100e9],
  ["1 s", 1e12],
  ["10 s", 10e12],
];

/** Bus events with tPs in [t0, t1] (busLog is append-ordered by time). */
function eventsIn(t0: number, t1: number, pred: (e: BusRecord) => boolean): BusRecord[] {
  const log = store.busLog;
  let lo = 0;
  let hi = log.length;
  while (lo < hi) {
    const m = (lo + hi) >>> 1;
    if (log[m].tPs < t0) lo = m + 1;
    else hi = m;
  }
  const out: BusRecord[] = [];
  for (let i = Math.max(0, lo - 64); i < log.length && log[i].tPs <= t1 + 2e9; i++) if (pred(log[i])) out.push(log[i]);
  return out;
}

function printable(b: number): string {
  if (b === 10) return "\\n";
  if (b === 13) return "\\r";
  return b >= 32 && b < 127 ? String.fromCharCode(b) : hex8(b);
}

/** SPI SCK period in ps derived from RCC and SPI registers. */
function spiBitPs(spi: number): number {
  const t = store.t;
  if (!t) return 1e6;
  const cfgr = store.reg("RCC", "CFGR") ?? 0;
  const ppre = (bits: number) => (bits < 4 ? 1 : 1 << (bits - 3));
  const apb = spi === 1 ? ppre((cfgr >>> 13) & 7) : ppre((cfgr >>> 10) & 7);
  const cr1 = store.reg(`SPI${spi}`, "CR1") ?? 0;
  const sck = t.hclk / apb / (2 << ((cr1 >>> 3) & 7));
  return 1e12 / Math.max(sck, 1);
}

/** I2C SCL period in ps (standard/fast mode) from RCC and I2C registers. */
function i2cBitPs(i2c: number): number {
  const t = store.t;
  if (!t) return 10e6;
  const cfgr = store.reg("RCC", "CFGR") ?? 0;
  const bits = (cfgr >>> 10) & 7;
  const pclk = t.hclk / (bits < 4 ? 1 : 1 << (bits - 3));
  const ccrReg = store.reg(`I2C${i2c}`, "CCR") ?? 0;
  const ccr = ccrReg & 0xfff || 210;
  const cycles = ccrReg & 0x8000 ? (ccrReg & 0x4000 ? 25 : 3) * ccr : 2 * ccr;
  return (cycles / pclk) * 1e12;
}

function buildLanes(): Lane[] {
  const b = store.board!;
  const lanes: Lane[] = [];
  const dig = (label: string, pin: string, color: string, decode?: Lane["decode"]) => {
    const p = parsePin(pin);
    if (p) lanes.push({ label, sub: pin, kind: "digital", port: p[0], pin: p[1], color, decode });
  };
  for (const l of b.leds) dig(l.id, l.pin, l.color);
  for (const x of b.buttons) dig(x.id, x.pin, "#60a5fa");
  for (const c of b.consoles) {
    const frame = (10 / c.baud) * 1e12;
    const uart = (kind: number) => (t0: number, t1: number) =>
      eventsIn(t0 - frame, t1 + frame, (e) => e.kind === kind && e.bus === c.usart).map((e) => ({ t0: e.tPs - frame, t1: e.tPs, text: printable(e.b0), err: (e.flags & 3) !== 0 }));
    dig(`${c.id} TX`, c.tx, "#34d399", uart(Bus.UartTx));
    dig(`${c.id} RX`, c.rx, "#22d3ee", uart(Bus.UartRx));
  }
  b.spi_devices.forEach((d) => {
    const bytes = (pick: (e: BusRecord) => number) => (t0: number, t1: number) => {
      const w = 8 * spiBitPs(d.spi);
      return eventsIn(t0 - w, t1 + w, (e) => e.kind === Bus.SpiXfer && e.bus === d.spi).map((e) => ({ t0: e.tPs - w, t1: e.tPs, text: hex8(pick(e)) }));
    };
    dig(`${d.id} CS`, d.cs, "#f5a524");
    dig(`SPI${d.spi} SCK`, d.sck, "#94a3b8");
    dig(`SPI${d.spi} MOSI`, d.mosi, "#60a5fa", bytes((e) => e.b0));
    dig(`SPI${d.spi} MISO`, d.miso, "#a78bfa", bytes((e) => e.b1));
  });
  const i2cDone = new Set<number>();
  for (const d of b.i2c_devices) {
    if (i2cDone.has(d.i2c)) continue;
    i2cDone.add(d.i2c);
    dig(`I2C${d.i2c} SCL`, d.scl, "#94a3b8");
    dig(`I2C${d.i2c} SDA`, d.sda, "#c084fc", (t0, t1) => {
      const w = 9 * i2cBitPs(d.i2c);
      return eventsIn(t0 - w, t1 + w, (e) => e.bus === d.i2c && (e.kind === Bus.I2cAddr || e.kind === Bus.I2cData)).map((e) => {
        const ack = (e.flags & 2) !== 0;
        const text = e.kind === Bus.I2cAddr ? `${hex8(e.b0)}${e.flags & 1 ? "R" : "W"}` : hex8(e.b0);
        return { t0: e.tPs - w, t1: e.tPs, text: ack ? text : `${text}!`, err: !ack };
      });
    });
  }
  lanes.push({ label: "IRQ", sub: "entries", kind: "irq", color: "#f5a524" });
  lanes.push({ label: "Supply", sub: "mA", kind: "analog", color: "#22d3ee" });
  return lanes;
}

export function waveform(): { el: HTMLElement; toolbar: HTMLElement[] } {
  const canvas = h("canvas", { role: "img", "aria-label": "Logic analyser" });
  const wrap = h("div", { class: "wave" }, canvas);
  const ctx = canvas.getContext("2d")!;
  const lanes = buildLanes();
  let live = true;
  let span = 10e9;
  let viewEnd = 0;
  let cursorX: number | null = null;
  let marker: number | null = null;
  let dirty = true;
  let dpr = 1;

  const liveBtn = h("button", { class: "btn small", "aria-pressed": "true", onclick: () => setLive(!live) }, "● Live");
  const spanSel = h(
    "select",
    { class: "btn small", "aria-label": "Time span", onchange: (e: Event) => setSpan(Number((e.target as HTMLSelectElement).value)) },
    ...SPANS.map(([l, v]) => h("option", { value: v, selected: v === span }, l)),
  ) as HTMLSelectElement;
  const readout = h("span", { class: "chip mono" }, "–");

  function setLive(v: boolean) {
    live = v;
    liveBtn.setAttribute("aria-pressed", String(v));
    liveBtn.textContent = v ? "● Live" : "❚❚ Hold";
    dirty = true;
  }
  function setSpan(v: number) {
    const center = viewEnd - span / 2;
    span = Math.max(1e6, Math.min(30e12, v));
    if (!live) viewEnd = center + span / 2;
    const near = SPANS.reduce((a, b) => (Math.abs(Math.log(b[1] / span)) < Math.abs(Math.log(a[1] / span)) ? b : a));
    spanSel.value = String(near[1]);
    dirty = true;
  }

  const resize = () => {
    dpr = Math.min(devicePixelRatio || 1, 2);
    const r = wrap.getBoundingClientRect();
    const need = AXIS + lanes.reduce((a, l) => a + (l.kind === "analog" ? ANALOG_H : LANE_H), 0) + 8;
    wrap.style.height = `${need}px`;
    canvas.width = Math.max(1, Math.floor(r.width * dpr));
    canvas.height = Math.floor(need * dpr);
    dirty = true;
  };
  new ResizeObserver(resize).observe(wrap);

  store.on("telemetry", () => (dirty = true));
  store.on("edges", () => (dirty = true));
  store.on("reset", () => (dirty = true));

  const timeAt = (x: number, w: number) => viewEnd - span + ((x - GUTTER) / (w - GUTTER)) * span;
  canvas.addEventListener("wheel", (e) => {
    e.preventDefault();
    const r = canvas.getBoundingClientRect();
    const t = timeAt(e.clientX - r.left, r.width);
    const factor = e.deltaY > 0 ? 1.25 : 0.8;
    const newSpan = Math.max(1e6, Math.min(30e12, span * factor));
    if (!live || e.clientX - r.left < r.width - 40) {
      viewEnd = t + (viewEnd - t) * (newSpan / span);
      if (live && e.clientX - r.left < r.width - 40) setLive(false);
    }
    setSpan(newSpan);
  });
  let drag: { x: number; end: number; moved: boolean } | null = null;
  canvas.addEventListener("pointerdown", (e) => {
    canvas.setPointerCapture(e.pointerId);
    drag = { x: e.clientX, end: viewEnd, moved: false };
  });
  canvas.addEventListener("pointermove", (e) => {
    const r = canvas.getBoundingClientRect();
    cursorX = e.clientX - r.left;
    if (drag && Math.abs(e.clientX - drag.x) > 3) {
      drag.moved = true;
      if (live) setLive(false);
      viewEnd = drag.end - ((e.clientX - drag.x) / (r.width - GUTTER)) * span;
    }
    dirty = true;
  });
  canvas.addEventListener("pointerup", (e) => {
    if (drag && !drag.moved) {
      const r = canvas.getBoundingClientRect();
      const x = e.clientX - r.left;
      marker = x > GUTTER ? timeAt(x, r.width) : null;
    }
    drag = null;
    dirty = true;
  });
  canvas.addEventListener("pointerleave", () => {
    cursorX = null;
    dirty = true;
  });
  canvas.addEventListener("dblclick", () => setLive(true));

  const fallbackLevel = (port: number, pin: number) => ((store.t?.gpio[port * 2 + 1] ?? 0) >>> (16 + pin)) & 1;

  function draw() {
    const t = store.t;
    const W = canvas.width / dpr;
    const Hh = canvas.height / dpr;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, W, Hh);
    const fg = cssVar("--fg");
    const muted = cssVar("--muted");
    const line = cssVar("--line");
    const panel2 = cssVar("--panel-2");
    const now = t?.tPs ?? 0;
    if (live) viewEnd = now;
    const t0 = viewEnd - span;
    const t1 = viewEnd;
    const pw = W - GUTTER;
    const xOf = (tp: number) => GUTTER + ((tp - t0) / span) * pw;

    // Axis and grid: roughly one labelled tick per 100 px.
    const raw = span / Math.max(2, Math.floor(pw / 100));
    const mag = 10 ** Math.floor(Math.log10(raw));
    const step = [1, 2, 5, 10].map((m) => m * mag).find((s) => s >= raw) ?? raw;
    ctx.font = "11px ui-monospace, Menlo, monospace";
    ctx.textBaseline = "middle";
    ctx.fillStyle = panel2;
    ctx.fillRect(0, 0, W, AXIS);
    for (let g = Math.ceil(t0 / step) * step; g <= t1; g += step) {
      const x = xOf(g);
      ctx.strokeStyle = line;
      ctx.beginPath();
      ctx.moveTo(x + 0.5, AXIS);
      ctx.lineTo(x + 0.5, Hh);
      ctx.stroke();
      ctx.fillStyle = muted;
      ctx.textAlign = "center";
      ctx.fillText(fmtSpan(g), x, AXIS / 2);
    }

    let y = AXIS;
    const buckets = new Uint8Array(Math.ceil(pw) + 2);
    for (const lane of lanes) {
      const hgt = lane.kind === "analog" ? ANALOG_H : LANE_H;
      ctx.fillStyle = panel2;
      ctx.fillRect(0, y, GUTTER - 4, hgt - 1);
      ctx.fillStyle = fg;
      ctx.textAlign = "left";
      ctx.fillText(lane.label, 8, y + hgt / 2 - 6);
      ctx.fillStyle = muted;
      ctx.fillText(lane.sub, 8, y + hgt / 2 + 7);
      ctx.strokeStyle = line;
      ctx.beginPath();
      ctx.moveTo(0, y + hgt - 0.5);
      ctx.lineTo(W, y + hgt - 0.5);
      ctx.stroke();
      const top = y + 5;
      const bot = y + hgt - 6;

      if (lane.kind === "digital" && lane.port !== undefined && lane.pin !== undefined) {
        const tr = store.pins.get(`${lane.port}:${lane.pin}`);
        buckets.fill(0);
        const end = Math.min(t1, now);
        let lvl = tr ? tr.levelAt(t0, fallbackLevel(lane.port, lane.pin)) : fallbackLevel(lane.port, lane.pin);
        let segStart = t0;
        const mark = (a: number, b: number, level: number) => {
          const xa = Math.max(0, Math.floor(((a - t0) / span) * pw));
          const xb = Math.min(buckets.length - 1, Math.floor(((b - t0) / span) * pw));
          const bit = level ? 2 : 1;
          for (let x = xa; x <= xb; x++) buckets[x] |= bit;
        };
        if (tr) {
          for (let i = upperBound(tr.t, t0); i < tr.t.length && tr.t[i] <= end; i++) {
            mark(segStart, tr.t[i], lvl);
            lvl = tr.v[i];
            segStart = tr.t[i];
          }
        }
        if (end > segStart) mark(segStart, end, lvl);
        const xEnd = Math.floor(((end - t0) / span) * pw);
        ctx.fillStyle = lane.color + "26";
        ctx.strokeStyle = lane.color;
        ctx.lineWidth = 1.5;
        ctx.beginPath();
        let prev = -1;
        for (let x = 0; x <= Math.min(xEnd, buckets.length - 1); x++) {
          const bkt = buckets[x];
          if (!bkt) continue;
          const px = GUTTER + x + 0.5;
          if (bkt === 3) {
            ctx.moveTo(px, top);
            ctx.lineTo(px, bot);
            ctx.fillRect(px - 0.5, top, 1, bot - top);
          } else {
            const yy = bkt === 2 ? top : bot;
            if (prev !== -1 && prev !== bkt && prev !== 3) {
              ctx.moveTo(px - 1, prev === 2 ? top : bot);
              ctx.lineTo(px - 1, yy);
            }
            ctx.moveTo(px - 0.5, yy);
            ctx.lineTo(px + 0.5, yy);
            if (bkt === 2) ctx.fillRect(px - 0.5, top, 1, bot - top);
          }
          prev = bkt;
        }
        ctx.stroke();
        ctx.lineWidth = 1;
        if (lane.decode) {
          for (const d of lane.decode(t0, t1)) {
            const xa = xOf(d.t0);
            const xb = xOf(d.t1);
            if (xb < GUTTER || xa > W || xb - xa < 3) continue;
            ctx.fillStyle = d.err ? "rgba(248,113,113,0.35)" : "rgba(15,23,32,0.72)";
            ctx.strokeStyle = d.err ? "#f87171" : lane.color;
            const bx = Math.max(xa, GUTTER);
            ctx.fillRect(bx, top + 2, xb - bx, bot - top - 4);
            ctx.strokeRect(bx + 0.5, top + 2.5, xb - bx - 1, bot - top - 5);
            const tw = ctx.measureText(d.text).width;
            if (xb - bx > tw + 4) {
              ctx.fillStyle = "#e6edf3";
              ctx.textAlign = "center";
              ctx.fillText(d.text, (bx + xb) / 2, (top + bot) / 2);
            }
          }
        }
      } else if (lane.kind === "irq") {
        const names = store.exceptions;
        for (const e of eventsIn(t0, t1, (e) => e.kind === Bus.Irq)) {
          const x = xOf(e.tPs);
          if (x < GUTTER) continue;
          const tick = e.aux === 15;
          ctx.strokeStyle = tick ? muted : lane.color;
          ctx.beginPath();
          ctx.moveTo(x + 0.5, tick ? (top + bot) / 2 : top);
          ctx.lineTo(x + 0.5, bot);
          ctx.stroke();
          if (!tick && span < 50e9) {
            ctx.fillStyle = lane.color;
            ctx.textAlign = "left";
            ctx.fillText(names[e.aux] ?? `#${e.aux}`, x + 3, top + 4);
          }
        }
        for (const e of eventsIn(t0, t1, (e) => e.kind === Bus.Reset || e.kind === Bus.Fault)) {
          const x = xOf(e.tPs);
          ctx.strokeStyle = "#f87171";
          ctx.lineWidth = 2;
          ctx.beginPath();
          ctx.moveTo(x, AXIS);
          ctx.lineTo(x, Hh);
          ctx.stroke();
          ctx.lineWidth = 1;
        }
      } else if (lane.kind === "analog") {
        const pts = store.power;
        let lo = 0;
        let hi = pts.length;
        while (lo < hi) {
          const m = (lo + hi) >>> 1;
          if (pts[m].tPs <= t0) lo = m + 1;
          else hi = m;
        }
        lo = Math.max(0, lo - 1);
        let max = 1;
        for (let i = lo; i < pts.length && pts[i].tPs <= t1; i++) max = Math.max(max, pts[i].values[0]);
        max *= 1.15;
        ctx.strokeStyle = lane.color;
        ctx.fillStyle = lane.color + "22";
        ctx.beginPath();
        let first = true;
        let lastX = GUTTER;
        for (let i = lo; i < pts.length && pts[i].tPs <= t1; i++) {
          const x = Math.max(GUTTER, xOf(pts[i].tPs));
          const yy = bot - (pts[i].values[0] / max) * (bot - top);
          if (first) {
            ctx.moveTo(x, bot);
            ctx.lineTo(x, yy);
            first = false;
          } else ctx.lineTo(x, yy);
          lastX = x;
        }
        if (!first) {
          ctx.lineTo(lastX, bot);
          ctx.closePath();
          ctx.fill();
          ctx.stroke();
        }
        ctx.fillStyle = muted;
        ctx.textAlign = "right";
        ctx.fillText(`${max.toFixed(1)} mA`, W - 6, top + 4);
      }
      y += hgt;
    }

    if (live) {
      ctx.fillStyle = cssVar("--accent");
      ctx.fillRect(W - 2, AXIS, 2, Hh - AXIS);
    }
    const accent2 = cssVar("--accent-2");
    if (marker !== null) {
      const x = xOf(marker);
      ctx.strokeStyle = accent2;
      ctx.setLineDash([4, 3]);
      ctx.beginPath();
      ctx.moveTo(x + 0.5, AXIS);
      ctx.lineTo(x + 0.5, Hh);
      ctx.stroke();
      ctx.setLineDash([]);
    }
    if (cursorX !== null && cursorX > GUTTER) {
      const tc = timeAt(cursorX, W);
      ctx.strokeStyle = fg;
      ctx.beginPath();
      ctx.moveTo(cursorX + 0.5, AXIS);
      ctx.lineTo(cursorX + 0.5, Hh);
      ctx.stroke();
      readout.textContent = marker !== null ? `${fmtTime(tc)}  Δ ${fmtSpan(tc - marker)}  (${(1e12 / Math.abs(tc - marker || 1)).toFixed(1)} Hz)` : fmtTime(tc);
    } else {
      readout.textContent = `${fmtTime(t0)} … ${fmtTime(t1)}`;
    }
  }

  const loop = () => {
    requestAnimationFrame(loop);
    if (dirty && wrap.offsetParent !== null) {
      dirty = false;
      draw();
    }
  };
  requestAnimationFrame(loop);

  const help = h("span", { class: "muted wave-help", style: "font-size:12px" }, "wheel: zoom · drag: pan · click: marker · dbl-click: live");
  return { el: wrap, toolbar: [readout, spanSel, liveBtn, help] };
}
