// Shapes of the Studio REST API (crates/twin-studio/src/server.rs).

export interface LedCfg {
  id: string;
  label: string;
  color: string;
  pin: string;
  active_high: boolean;
  resistor_ohm: number;
  vf: number;
  at: [number, number];
}
export interface ButtonCfg {
  id: string;
  label: string;
  pin: string;
  active_high: boolean;
  pull: string;
  at: [number, number];
}
export interface PotCfg {
  id: string;
  label: string;
  pin: string;
  initial_volts: number;
  at: [number, number];
}
export interface ConsoleCfg {
  id: string;
  usart: number;
  baud: number;
  tx: string;
  rx: string;
  at: [number, number];
}
export interface SpiDevCfg {
  id: string;
  kind: string;
  spi: number;
  cs: string;
  sck: string;
  miso: string;
  mosi: string;
  at: [number, number];
}
export interface I2cDevCfg {
  id: string;
  kind: string;
  i2c: number;
  address: number;
  scl: string;
  sda: string;
  at: [number, number];
}

export interface BoardConfig {
  board: { name: string; mcu: string; description: string; hse_hz: number; vdd: number; lsi_hz: number; bor_threshold_v: number };
  layout: { width_mm: number; height_mm: number; mcu_at: [number, number]; mcu_size_mm: number; color: string };
  leds: LedCfg[];
  buttons: ButtonCfg[];
  pots: PotCfg[];
  consoles: ConsoleCfg[];
  spi_devices: SpiDevCfg[];
  i2c_devices: I2cDevCfg[];
  power: { quiescent_ma: number; battery_mah: number };
}

export interface BoardResponse {
  config: BoardConfig;
  spi_devices: string[];
  exceptions: string[];
}

export interface FieldDesc {
  name: string;
  lsb: number;
  width: number;
}
export interface RegisterDesc {
  name: string;
  addr: number;
  fields: FieldDesc[];
}
export interface PeripheralDesc {
  name: string;
  base: number;
  group: string;
  description: string;
  registers: RegisterDesc[];
}
export interface RegmapResponse {
  peripherals: PeripheralDesc[];
  order: Array<[string, string, number]>;
}

export interface SymbolInfo {
  name: string;
  addr: number;
  size: number;
  func: boolean;
}
export interface FirmwareInfo {
  name: string | null;
  hash: string | null;
  format: string | null;
  entry: number | null;
  flash_bytes: number;
  ram_bytes: number;
  sections: Array<[string, number, number]>;
  symbols: SymbolInfo[];
}

export interface DisasmLine {
  addr: number;
  len: number;
  text: string;
  symbol: string | null;
  branch: boolean;
}

export interface Health {
  status: string;
  version: string;
  backend: "native" | "qemu";
  gdb_port: number | null;
  board: string;
}

export interface Diagnostic {
  t_ps: number;
  severity: "info" | "warning" | "error";
  source: string;
  message: string;
  count?: number;
}

export interface FaultRecord {
  id: number;
  t_ps: number;
  label: string;
  detail: string;
  reverted_ps?: number | null;
}

export interface ActiveFault {
  id: number;
  spec: Record<string, unknown>;
  since_ps: number;
  until_ps: number | null;
  detail: string;
}

export interface ScenarioInfo {
  file: string;
  name: string;
  description: string;
  duration_ms: number;
  faults: number;
  expectations: number;
}

export interface ScenarioReport {
  name: string;
  passed: boolean;
  wall_ms: number;
  realtime_factor: number;
  assertions: Array<{ expectation: Record<string, unknown>; passed: boolean; detail: string }>;
  snapshot: { power: { avg_ma: number; peak_ma: number }; junction_c: number; resets: Array<[number, string]>; console_tail: string };
}

export type Command =
  | { cmd: "run" }
  | { cmd: "pause" }
  | { cmd: "step"; count?: number }
  | { cmd: "reset" }
  | { cmd: "set_speed"; speed: number }
  | { cmd: "stimulus"; stimulus: Record<string, unknown> }
  | { cmd: "inject_fault"; fault: Record<string, unknown>; duration_ms?: number | null }
  | { cmd: "clear_faults" }
  | { cmd: "set_breakpoint"; addr: number }
  | { cmd: "clear_breakpoint"; addr: number }
  | { cmd: "write_memory"; addr: number; value: number; size?: number };
