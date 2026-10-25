// Cross-language contract test: decodes the golden frames written by
// crates/twin-proto (UPDATE_FIXTURES=1 cargo test -p twin-proto).
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { Bus, CHANNEL_SEMIHOST, decode, nvicBit } from "./proto";

const dir = fileURLToPath(new URL("../../crates/twin-proto/tests/fixtures/", import.meta.url));

function fixture(name: string): ArrayBuffer {
  const b = readFileSync(dir + name);
  return b.buffer.slice(b.byteOffset, b.byteOffset + b.byteLength);
}

describe("TWF1 golden frames", () => {
  it("telemetry", () => {
    const f = decode(fixture("telemetry.bin"));
    expect(f.kind).toBe("telemetry");
    if (f.kind !== "telemetry") return;
    const t = f.t;
    expect(t.tPs).toBe(1_234_567_890_123);
    expect(t.cycles).toBe(168_000_000);
    expect(t.instructions).toBe(42_000_000);
    expect(t.runState).toBe(1);
    expect(t.coreState).toBe(1);
    expect(t.gdbAttached).toBe(true);
    expect(t.hclk).toBe(168_000_000);
    expect(t.regs[0]).toBe(0x10000000);
    expect(t.regs[22]).toBe(0x10000016);
    expect(t.mips).toBeCloseTo(37.5);
    expect(Array.from(t.power)).toEqual([21.5, 13.0, 4.0, 3.5, 0.5, Math.fround(0.08), 0.25]);
    expect(t.avgMa).toBeCloseTo(20.75);
    expect(t.vdd).toBeCloseTo(3.3);
    expect(nvicBit(t.nvic[0], 15)).toBe(true);
    expect(nvicBit(t.nvic[1], 54)).toBe(true);
    expect(nvicBit(t.nvic[2], 22)).toBe(true);
    expect(nvicBit(t.nvic[2], 23)).toBe(false);
    expect(t.gpio[0]).toBe(0xa8000000);
    expect(t.gpio[7]).toBe(0xf000f000);
    expect(Array.from(t.ledDuty)).toEqual([0.25, 0.5, 0.75, 1.0]);
    expect(Array.from(t.buttons)).toEqual([1]);
    expect(Array.from(t.registers)).toEqual([0xdeadbeef, 0x83, 0x24003010]);
  });

  it("edges", () => {
    const f = decode(fixture("edges.bin"));
    expect(f.kind === "edges" && f.edges).toEqual([
      { tPs: 1000, port: 3, pin: 12, level: 1 },
      { tPs: 501000, port: 3, pin: 12, level: 0 },
    ]);
  });

  it("bus events", () => {
    const f = decode(fixture("bus.bin"));
    if (f.kind !== "bus") throw new Error(f.kind);
    expect(f.events.map((e) => e.kind)).toEqual([Bus.UartTx, Bus.I2cAddr, Bus.Irq]);
    expect(f.events[0].b0).toBe(65);
    expect(f.events[1].flags).toBe(3);
    expect(f.events[2].aux).toBe(54);
  });

  it("console, power and log", () => {
    const c = decode(fixture("console.bin"));
    expect(c.kind === "console" && c.data).toEqual([
      [2, 104],
      [2, 105],
      [CHANNEL_SEMIHOST, 33],
    ]);
    const p = decode(fixture("power.bin"));
    if (p.kind !== "power") throw new Error(p.kind);
    expect(p.records[0].tPs).toBe(500_000_000);
    expect(p.records[0].values[0]).toBe(20);
    const l = decode(fixture("log.bin"));
    expect(l.kind === "log" && l.json).toEqual({ type: "hello", version: "test" });
  });

  it("rejects corrupt frames", () => {
    const buf = fixture("console.bin");
    expect(() => decode(buf.slice(0, buf.byteLength - 4))).toThrow("length mismatch");
    const bad = new Uint8Array(buf.slice(0));
    bad[0] ^= 1;
    expect(() => decode(bad.buffer)).toThrow("bad magic");
  });
});
