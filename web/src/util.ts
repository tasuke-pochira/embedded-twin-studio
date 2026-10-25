// DOM construction and number formatting helpers.

type Attrs = Record<string, string | number | boolean | EventListener | null | undefined>;
type Child = Node | string | number | null | undefined | false;

/** Create an HTML element: h("div", { class: "x", onclick: fn }, "text", child). */
export function h<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Attrs = {}, ...children: Child[]): HTMLElementTagNameMap[K] {
  const el = document.createElement(tag);
  setAttrs(el, attrs);
  for (const c of children) if (c !== null && c !== undefined && c !== false) el.append(c instanceof Node ? c : String(c));
  return el;
}

const SVG_NS = "http://www.w3.org/2000/svg";

export function s<K extends keyof SVGElementTagNameMap>(tag: K, attrs: Attrs = {}, ...children: Child[]): SVGElementTagNameMap[K] {
  const el = document.createElementNS(SVG_NS, tag);
  setAttrs(el, attrs);
  for (const c of children) if (c !== null && c !== undefined && c !== false) el.append(c instanceof Node ? c : String(c));
  return el;
}

function setAttrs(el: Element, attrs: Attrs) {
  for (const [k, v] of Object.entries(attrs)) {
    if (v === null || v === undefined || v === false) continue;
    if (typeof v === "function") el.addEventListener(k.replace(/^on/, ""), v);
    else el.setAttribute(k, v === true ? "" : String(v));
  }
}

export const hex32 = (v: number) => "0x" + (v >>> 0).toString(16).toUpperCase().padStart(8, "0");
export const hex8 = (v: number) => (v & 0xff).toString(16).toUpperCase().padStart(2, "0");

export function fmtTime(ps: number): string {
  const s = ps / 1e12;
  if (s >= 60) {
    const m = Math.floor(s / 60);
    return `${m}:${(s - m * 60).toFixed(3).padStart(6, "0")}`;
  }
  if (s >= 1) return `${s.toFixed(3)} s`;
  if (s >= 1e-3) return `${(s * 1e3).toFixed(3)} ms`;
  if (s >= 1e-6) return `${(s * 1e6).toFixed(2)} µs`;
  return `${(s * 1e9).toFixed(1)} ns`;
}

/** Compact duration label for axis ticks. */
export function fmtSpan(ps: number): string {
  const a = Math.abs(ps);
  if (a >= 1e12) return `${+(ps / 1e12).toFixed(3)} s`;
  if (a >= 1e9) return `${+(ps / 1e9).toFixed(3)} ms`;
  if (a >= 1e6) return `${+(ps / 1e6).toFixed(3)} µs`;
  return `${+(ps / 1e3).toFixed(1)} ns`;
}

export function fmtNum(v: number, digits = 2): string {
  return Number.isFinite(v) ? v.toFixed(digits) : "–";
}

export function fmtHz(hz: number): string {
  if (hz >= 1e6) return `${+(hz / 1e6).toFixed(2)} MHz`;
  if (hz >= 1e3) return `${+(hz / 1e3).toFixed(2)} kHz`;
  return `${hz} Hz`;
}

export function parsePin(name: string): [number, number] | null {
  const m = /^P([A-I])(\d{1,2})$/i.exec(name.trim());
  if (!m) return null;
  return [m[1].toUpperCase().charCodeAt(0) - 65, Number(m[2])];
}

export function pinName(port: number, pin: number): string {
  return `P${String.fromCharCode(65 + port)}${pin}`;
}

export function parseAddr(text: string): number | null {
  const t = text.trim();
  const v = /^0x/i.test(t) ? parseInt(t.slice(2), 16) : parseInt(t, 10);
  return Number.isFinite(v) ? v >>> 0 : null;
}

export function debounce<A extends unknown[]>(fn: (...a: A) => void, ms: number): (...a: A) => void {
  let timer: ReturnType<typeof setTimeout> | undefined;
  return (...a: A) => {
    clearTimeout(timer);
    timer = setTimeout(() => fn(...a), ms);
  };
}

/** Read a CSS custom property from :root. */
export function cssVar(name: string): string {
  return getComputedStyle(document.documentElement).getPropertyValue(name).trim();
}

export function field(value: number, lsb: number, width: number): number {
  return width >= 32 ? value >>> 0 : (value >>> lsb) & ((1 << width) - 1);
}
