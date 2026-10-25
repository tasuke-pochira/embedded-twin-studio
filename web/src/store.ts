// Central client state: latest telemetry plus bounded histories fed by the
// WebSocket stream, with a minimal typed event bus.

import { Bus, type BusRecord, type Edge, type PowerRecord, type Telemetry } from "./proto";
import type { BoardConfig, Diagnostic, FaultRecord, FirmwareInfo, Health, PeripheralDesc } from "./types";

type Listener<T> = (v: T) => void;

export class Emitter<Events extends Record<string, unknown>> {
  private map = new Map<keyof Events, Set<Listener<never>>>();
  on<K extends keyof Events>(k: K, fn: Listener<Events[K]>): () => void {
    let set = this.map.get(k);
    if (!set) this.map.set(k, (set = new Set()));
    set.add(fn as Listener<never>);
    return () => set.delete(fn as Listener<never>);
  }
  emit<K extends keyof Events>(k: K, v: Events[K]): void {
    this.map.get(k)?.forEach((fn) => (fn as Listener<Events[K]>)(v));
  }
}

/** Per-pin edge history: parallel arrays of times (ps) and levels. */
export class PinTrace {
  t: number[] = [];
  v: number[] = [];
  push(tPs: number, level: number) {
    const n = this.t.length;
    if (n && tPs < this.t[n - 1]) {
      // Synthesised serial edges can arrive slightly out of order; keep sorted.
      let i = n;
      while (i > 0 && this.t[i - 1] > tPs) i--;
      this.t.splice(i, 0, tPs);
      this.v.splice(i, 0, level);
      return;
    }
    this.t.push(tPs);
    this.v.push(level);
  }
  /** Level in effect at time `tPs` (or `fallback` before the first edge). */
  levelAt(tPs: number, fallback: number): number {
    const i = upperBound(this.t, tPs) - 1;
    return i >= 0 ? this.v[i] : fallback;
  }
  trimBefore(tPs: number) {
    const i = upperBound(this.t, tPs) - 1;
    if (i > 64) {
      this.t.splice(0, i);
      this.v.splice(0, i);
    }
  }
}

export function upperBound(a: number[], x: number): number {
  let lo = 0;
  let hi = a.length;
  while (lo < hi) {
    const mid = (lo + hi) >>> 1;
    if (a[mid] <= x) lo = mid + 1;
    else hi = mid;
  }
  return lo;
}

export interface Events extends Record<string, unknown> {
  telemetry: Telemetry;
  edges: Edge[];
  bus: BusRecord[];
  console: { channel: number; text: string };
  power: PowerRecord[];
  diag: Diagnostic;
  fault: FaultRecord;
  stop: { reason: Record<string, unknown>; pc: number; symbol: string | null };
  firmware: FirmwareInfo;
  connection: "connecting" | "open" | "closed";
  toast: { level: "info" | "warn" | "error"; text: string };
  reset: void;
}

/** Simulated-time window of history retained client-side. */
export const HISTORY_PS = 30e12;

export class Store extends Emitter<Events> {
  health: Health | null = null;
  board: BoardConfig | null = null;
  exceptions: string[] = [];
  spiDevices: string[] = [];
  peripherals: PeripheralDesc[] = [];
  /** (peripheral, register, address) aligned with telemetry.registers. */
  order: Array<[string, string, number]> = [];
  firmware: FirmwareInfo | null = null;
  t: Telemetry | null = null;
  prevRegisters: Uint32Array | null = null;
  pins = new Map<string, PinTrace>();
  busLog: BusRecord[] = [];
  power: PowerRecord[] = [];
  diagnostics: Diagnostic[] = [];
  faults: FaultRecord[] = [];
  console: Array<{ channel: number; text: string }> = [];
  connection: Events["connection"] = "connecting";
  /** Wall-clock ms of the last bus activity per device key (e.g. "spi:0", "i2c:1:72", "uart:2:tx"). */
  activity = new Map<string, number>();

  pin(port: number, pin: number): PinTrace {
    const key = `${port}:${pin}`;
    let p = this.pins.get(key);
    if (!p) this.pins.set(key, (p = new PinTrace()));
    return p;
  }

  ingestTelemetry(t: Telemetry) {
    this.prevRegisters = this.t?.registers ?? null;
    this.t = t;
    this.emit("telemetry", t);
  }

  ingestEdges(edges: Edge[]) {
    for (const e of edges) this.pin(e.port, e.pin).push(e.tPs, e.level);
    const horizon = (this.t?.tPs ?? 0) - HISTORY_PS;
    if (horizon > 0) for (const p of this.pins.values()) p.trimBefore(horizon);
    this.emit("edges", edges);
  }

  ingestBus(events: BusRecord[]) {
    const now = performance.now();
    for (const e of events) {
      switch (e.kind) {
        case Bus.SpiXfer:
        case Bus.SpiSelect:
          this.activity.set(`spi:${e.device}`, now);
          break;
        case Bus.I2cAddr:
        case Bus.I2cData:
          this.activity.set(`i2c:${e.bus}`, now);
          break;
        case Bus.UartTx:
          this.activity.set(`uart:${e.bus}:tx`, now);
          break;
        case Bus.UartRx:
          this.activity.set(`uart:${e.bus}:rx`, now);
          break;
        case Bus.Reset:
          this.emit("reset", undefined);
          break;
      }
    }
    this.busLog.push(...events);
    if (this.busLog.length > 60_000) this.busLog.splice(0, this.busLog.length - 50_000);
    this.emit("bus", events);
  }

  ingestPower(records: PowerRecord[]) {
    this.power.push(...records);
    const horizon = (this.t?.tPs ?? 0) - HISTORY_PS;
    let drop = 0;
    while (drop < this.power.length && this.power[drop].tPs < horizon) drop++;
    if (drop > 0) this.power.splice(0, drop);
    this.emit("power", records);
  }

  ingestConsole(data: Array<[number, number]>) {
    const byChannel = new Map<number, number[]>();
    for (const [ch, b] of data) {
      let arr = byChannel.get(ch);
      if (!arr) byChannel.set(ch, (arr = []));
      arr.push(b);
    }
    for (const [channel, bytes] of byChannel) {
      const text = String.fromCharCode(...bytes);
      this.console.push({ channel, text });
      this.emit("console", { channel, text });
    }
    if (this.console.length > 5000) this.console.splice(0, 1000);
  }

  ingestLog(json: Record<string, unknown>) {
    switch (json.type) {
      case "diag": {
        const d = json as unknown as Diagnostic;
        this.diagnostics.push(d);
        this.emit("diag", d);
        if (d.severity === "error") this.emit("toast", { level: "error", text: `${d.source}: ${d.message}` });
        break;
      }
      case "fault": {
        const f = json as unknown as FaultRecord;
        this.faults.push(f);
        this.emit("fault", f);
        this.emit("toast", { level: "warn", text: `Fault injected — ${f.label}` });
        break;
      }
      case "stop":
        this.emit("stop", json as unknown as Events["stop"]);
        break;
      case "result":
        if (json.ok === false) this.emit("toast", { level: "error", text: String(json.message) });
        break;
      case "firmware":
        this.emit("toast", { level: "info", text: `Loaded ${json.name} (${json.flash_bytes} B flash)` });
        break;
      case "gdb":
        this.emit("toast", { level: "info", text: json.attached ? "GDB attached — session paused" : "GDB detached" });
        break;
      case "lagged":
        this.emit("toast", { level: "warn", text: `Client fell behind: ${json.dropped_frames} frames skipped` });
        break;
    }
  }

  /** Index of a register in the telemetry block. */
  regIndex(periph: string, reg: string): number {
    return this.order.findIndex(([p, r]) => p === periph && r === reg);
  }

  reg(periph: string, reg: string): number | undefined {
    const i = this.regIndex(periph, reg);
    return i >= 0 && this.t ? this.t.registers[i] : undefined;
  }

  symbolAt(addr: number): string | null {
    const syms = this.firmware?.symbols;
    if (!syms) return null;
    let best: { name: string; addr: number } | null = null;
    for (const s of syms) {
      if (s.func && s.addr <= addr && addr < s.addr + Math.max(s.size, 1) && (!best || s.addr > best.addr)) best = s;
    }
    return best ? (best.addr === addr ? best.name : `${best.name}+0x${(addr - best.addr).toString(16)}`) : null;
  }
}

export const store = new Store();
