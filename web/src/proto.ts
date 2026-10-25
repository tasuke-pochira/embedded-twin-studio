// TWF1 decoder — mirror of crates/twin-proto/src/lib.rs.
// Every frame: 16-byte header (magic, kind, version, seq, payload length),
// little-endian payload with 4-byte aligned sections.

export const MAGIC = 0x31465754;
export const VERSION = 1;
const HEADER = 16;

export const FrameKind = {
  Telemetry: 1,
  Edges: 2,
  BusEvents: 3,
  Console: 4,
  Power: 5,
  Log: 6,
} as const;

export const RunState = ["Paused", "Running", "Halted", "No firmware"] as const;
export const CoreState = ["Running", "Sleep", "Deep sleep", "Lockup", "Held in reset"] as const;

export const CHANNEL_SEMIHOST = 0xfe;
export const CHANNEL_ITM = 0xfd;

export const Bus = {
  UartTx: 1,
  UartRx: 2,
  SpiSelect: 3,
  SpiDeselect: 4,
  SpiXfer: 5,
  I2cStart: 6,
  I2cAddr: 7,
  I2cData: 8,
  I2cStop: 9,
  Irq: 10,
  Reset: 11,
  Fault: 12,
} as const;

export const RESET_CAUSES = ["power-on", "pin", "software", "iwdg", "brownout"];

export interface Telemetry {
  tPs: number;
  cycles: number;
  instructions: number;
  runState: number;
  coreState: number;
  gdbAttached: boolean;
  flags: number;
  hclk: number;
  /** r0..r15, xpsr, msp, psp, primask, basepri, faultmask, control */
  regs: Uint32Array;
  speed: number;
  realtime: number;
  mips: number;
  /** total, core, peripherals, leds, devices, board, cpu_active */
  power: Float32Array;
  avgMa: number;
  energyMj: number;
  junctionC: number;
  boardC: number;
  ambientC: number;
  vdd: number;
  /** NVIC pending/active/enabled as 4×u32 words each (exceptions 0..127). */
  nvic: [Uint32Array, Uint32Array, Uint32Array];
  /** Per port: MODER, ODR (low 16) | IDR (high 16). */
  gpio: Uint32Array;
  ledDuty: Float32Array;
  buttons: Uint8Array;
  registers: Uint32Array;
}

export interface Edge {
  tPs: number;
  port: number;
  pin: number;
  level: number;
}

export interface BusRecord {
  tPs: number;
  kind: number;
  bus: number;
  b0: number;
  b1: number;
  flags: number;
  device: number;
  aux: number;
}

export interface PowerRecord {
  tPs: number;
  values: Float32Array;
}

export type Frame =
  | { kind: "telemetry"; seq: number; t: Telemetry }
  | { kind: "edges"; seq: number; edges: Edge[] }
  | { kind: "bus"; seq: number; events: BusRecord[] }
  | { kind: "console"; seq: number; data: Array<[number, number]> }
  | { kind: "power"; seq: number; records: PowerRecord[] }
  | { kind: "log"; seq: number; json: Record<string, unknown> };

export class DecodeError extends Error {}

const utf8 = new TextDecoder();

/** Read a little-endian u64 as a JS number (exact below 2^53). */
function u64(v: DataView, o: number): number {
  return v.getUint32(o, true) + v.getUint32(o + 4, true) * 4294967296;
}

export function decode(buf: ArrayBuffer): Frame {
  if (buf.byteLength < HEADER) throw new DecodeError("short frame");
  const v = new DataView(buf);
  if (v.getUint32(0, true) !== MAGIC) throw new DecodeError("bad magic");
  const kind = v.getUint8(4);
  if (v.getUint8(5) !== VERSION) throw new DecodeError(`unsupported protocol version ${v.getUint8(5)}`);
  const seq = v.getUint32(8, true);
  const len = v.getUint32(12, true);
  if (HEADER + len !== buf.byteLength) throw new DecodeError("length mismatch");
  let o = HEADER;
  switch (kind) {
    case FrameKind.Telemetry: {
      const tPs = u64(v, o);
      const cycles = u64(v, o + 8);
      const instructions = u64(v, o + 16);
      o += 24;
      const runState = v.getUint8(o);
      const coreState = v.getUint8(o + 1);
      const gdbAttached = v.getUint8(o + 2) !== 0;
      const flags = v.getUint8(o + 3);
      const hclk = v.getUint32(o + 4, true);
      o += 8;
      const regs = new Uint32Array(buf.slice(o, o + 23 * 4));
      o += 23 * 4;
      const speed = v.getFloat32(o, true);
      const realtime = v.getFloat32(o + 4, true);
      const mips = v.getFloat32(o + 8, true);
      o += 12;
      const power = new Float32Array(buf.slice(o, o + 28));
      o += 28;
      const f = (i: number) => v.getFloat32(o + 4 * i, true);
      const [avgMa, energyMj, junctionC, boardC, ambientC, vdd] = [f(0), f(1), f(2), f(3), f(4), f(5)];
      o += 24;
      const nvic = [0, 1, 2].map((i) => new Uint32Array(buf.slice(o + 16 * i, o + 16 * i + 16))) as [Uint32Array, Uint32Array, Uint32Array];
      o += 48;
      const gpio = new Uint32Array(buf.slice(o, o + 72));
      o += 72;
      const nl = v.getUint16(o, true);
      const nb = v.getUint16(o + 2, true);
      o += 4;
      const ledDuty = new Float32Array(buf.slice(o, o + 4 * nl));
      o += 4 * nl;
      const buttons = new Uint8Array(buf.slice(o, o + nb));
      o += nb;
      o = Math.ceil(o / 4) * 4;
      const n = v.getUint32(o, true);
      o += 4;
      // Zero-copy view: the register block is 4-byte aligned in the frame.
      const registers = new Uint32Array(buf, o, n);
      return {
        kind: "telemetry",
        seq,
        t: { tPs, cycles, instructions, runState, coreState, gdbAttached, flags, hclk, regs, speed, realtime, mips, power, avgMa, energyMj, junctionC, boardC, ambientC, vdd, nvic, gpio, ledDuty, buttons, registers },
      };
    }
    case FrameKind.Edges: {
      const n = v.getUint32(o, true);
      o += 4;
      const edges: Edge[] = new Array(n);
      for (let i = 0; i < n; i++, o += 12) {
        edges[i] = { tPs: u64(v, o), port: v.getUint8(o + 8), pin: v.getUint8(o + 9), level: v.getUint8(o + 10) };
      }
      return { kind: "edges", seq, edges };
    }
    case FrameKind.BusEvents: {
      const n = v.getUint32(o, true);
      o += 4;
      const events: BusRecord[] = new Array(n);
      for (let i = 0; i < n; i++, o += 16) {
        events[i] = {
          tPs: u64(v, o),
          kind: v.getUint8(o + 8),
          bus: v.getUint8(o + 9),
          b0: v.getUint8(o + 10),
          b1: v.getUint8(o + 11),
          flags: v.getUint8(o + 12),
          device: v.getUint8(o + 13),
          aux: v.getUint16(o + 14, true),
        };
      }
      return { kind: "bus", seq, events };
    }
    case FrameKind.Console: {
      const n = v.getUint32(o, true);
      o += 4;
      const data: Array<[number, number]> = new Array(n);
      for (let i = 0; i < n; i++, o += 2) data[i] = [v.getUint8(o), v.getUint8(o + 1)];
      return { kind: "console", seq, data };
    }
    case FrameKind.Power: {
      const n = v.getUint32(o, true);
      o += 8;
      const records: PowerRecord[] = new Array(n);
      for (let i = 0; i < n; i++, o += 40) {
        records[i] = { tPs: u64(v, o), values: new Float32Array(buf.slice(o + 8, o + 36)) };
      }
      return { kind: "power", seq, records };
    }
    case FrameKind.Log: {
      const n = v.getUint32(o, true);
      const json = JSON.parse(utf8.decode(new Uint8Array(buf, o + 4, n)));
      return { kind: "log", seq, json };
    }
    default:
      throw new DecodeError(`unknown frame kind ${kind}`);
  }
}

/** Test a bit in a 128-bit NVIC bitmap. */
export function nvicBit(words: Uint32Array, exc: number): boolean {
  return ((words[exc >>> 5] >>> (exc & 31)) & 1) === 1;
}
