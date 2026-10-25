# TWF1 wire protocol and control API

Server → client: binary WebSocket messages, one TWF1 frame each.
Client → server: JSON text messages (`Command`).
Source of truth: `crates/twin-proto/src/lib.rs` (Rust) and
`web/src/proto.ts` (TypeScript). The golden frames in
`crates/twin-proto/tests/fixtures/` are decoded by both test suites.

## Frame header (16 bytes, little-endian)

| Offset | Type | Field |
|---|---|---|
| 0 | u32 | magic `0x31465754` ("TWF1") |
| 4 | u8 | kind |
| 5 | u8 | version (1) |
| 6 | u16 | reserved |
| 8 | u32 | sequence number |
| 12 | u32 | payload length (bytes, multiple of 4) |

Every section inside a payload starts on a 4-byte boundary, so arrays can be
viewed with typed arrays (e.g. the register block as a `Uint32Array`). u64
fields are read as two u32 words.

## Kind 1: Telemetry (about 30 Hz while running, 4 Hz paused)

| Payload offset | Type | Field |
|---|---|---|
| 0 | u64 | simulated time, ps |
| 8 | u64 | core cycles |
| 16 | u64 | instructions retired |
| 24 | u8 | run state: 0 paused, 1 running, 2 halted, 3 no firmware |
| 25 | u8 | core state: 0 running, 1 sleep, 2 deep sleep, 3 lockup, 4 held in reset |
| 26 | u8 | GDB attached |
| 27 | u8 | flags (bit 0: QEMU backend) |
| 28 | u32 | HCLK, Hz |
| 32 | u32×23 | r0–r15, xPSR, MSP, PSP, PRIMASK, BASEPRI, FAULTMASK, CONTROL |
| 124 | f32×3 | requested speed, effective real-time ratio, MIPS |
| 136 | f32×7 | supply current mA: total, core, peripherals, LEDs, devices, board; CPU-active fraction |
| 164 | f32×6 | average mA, energy mJ, junction °C, board °C, ambient °C, VDD |
| 188 | u128×3 | NVIC pending / active / enabled, bit n = exception n |
| 236 | (u32,u32)×9 | per GPIO port A–I: MODER, ODR \| IDR<<16 |
| 308 | u16, u16 | LED count *L*, button count *B* |
| 312 | f32×L | LED duty 0–1 |
| … | u8×B | button pressed |
| aligned | u32 *N*, u32×N | register values in `/api/regmap` `order` |

## Kind 2: Pin edges

`u32 count`, then `count` × 12-byte records: `u64 t_ps, u8 port, u8 pin, u8 level, u8 pad`.

## Kind 3: Bus events

`u32 count`, then `count` × 16-byte records:
`u64 t_ps, u8 kind, u8 bus, u8 b0, u8 b1, u8 flags, u8 device, u16 aux`.

| kind | Meaning | Fields |
|---|---|---|
| 1 UART TX / 2 UART RX | byte on the wire | bus = USART n, b0 = byte, flags bit0 framing error, bit1 overrun |
| 3 SPI select / 4 deselect | CS edge | bus = SPI n, device = index in board `spi_devices` |
| 5 SPI transfer | one byte exchanged | b0 = MOSI, b1 = MISO, device (0xFF none) |
| 6 I2C start | START / repeated START | flags bit0 repeated |
| 7 I2C address | address phase | b0 = 7-bit addr, flags bit0 read, bit1 ACK |
| 8 I2C data | data byte | b0 = byte, flags bit0 write, bit1 ACK |
| 9 I2C stop | STOP | |
| 10 IRQ | exception entry | aux = exception number |
| 11 Reset | MCU reset | b0: 0 power-on, 1 pin, 2 software, 3 IWDG, 4 brown-out |
| 12 Fault | lockup | |

## Kind 4: Console

`u32 count`, then `count` × (`u8 channel`, `u8 byte`). The channel is the
USART number, 0xFE for semihosting, or 0xFD for ITM port 0.

## Kind 5: Power samples

`u32 count`, `u32 pad`, then `count` × 40 bytes: `u64 t_ps`, f32×7 (as in
telemetry), `u32 pad`. Decimated to ≤ 120 records per frame.

## Kind 6: Log (JSON)

`u32 length`, UTF-8 JSON. Types:

- `hello {version, backend, gdb_port, proto}`: first frame on connect
- `diag {t_ps, severity, source, message}`
- `fault {id, t_ps, label, detail}`
- `stop {reason, pc, symbol}`
- `result {ok, message, request}`: sent only to the client that issued the command
- `firmware {name, hash, flash_bytes, ram_bytes}`
- `gdb {attached}`
- `lagged {dropped_frames}`

## Commands (client → server, JSON)

```json
{"cmd": "run"}            {"cmd": "pause"}           {"cmd": "reset"}
{"cmd": "step", "count": 100}
{"cmd": "set_speed", "speed": 4}                      // 0 = unthrottled
{"cmd": "set_breakpoint", "addr": 134218400}         {"cmd": "clear_breakpoint", "addr": 134218400}
{"cmd": "write_memory", "addr": 1073875988, "value": 4096, "size": 4}
{"cmd": "stimulus", "stimulus": {"type": "button", "id": "B1", "pressed": true}}
{"cmd": "stimulus", "stimulus": {"type": "press", "id": "B1", "ms": 60}}
{"cmd": "stimulus", "stimulus": {"type": "pot", "id": "RV1", "position": 0.75}}
{"cmd": "stimulus", "stimulus": {"type": "uart_send", "text": "m"}}
{"cmd": "stimulus", "stimulus": {"type": "env", "ambient_c": 60, "roll_deg": 30, "vdd": 3.0}}
{"cmd": "inject_fault", "fault": {"type": "brownout", "vdd": 1.7}, "duration_ms": 20}
{"cmd": "clear_faults"}
```

Fault specs: `bit_flip` (`target`: `address`, `symbol`, `random_ram`,
`random_flash`, `core_register`), `brownout`, `uart_noise`, `device`
(`disconnected` | `stuck_data`), `sensor_stuck`, `clock_drift`,
`lsi_frequency`, `spurious_irq`, `reset_pin`, `link_degradation`. The same
JSON shapes are used in scenario TOML.

## REST endpoints

| Method | Path | Purpose |
|---|---|---|
| GET | `/api/health` | liveness, backend, GDB port |
| GET | `/api/board` | board description, exception names |
| GET | `/api/regmap` | register descriptions and telemetry register order |
| GET | `/api/state` | full twin snapshot (JSON) |
| GET/POST | `/api/firmware` | image info / upload (raw body `?name=` or multipart) |
| POST | `/api/command` | same JSON commands as the WebSocket |
| GET | `/api/disasm?addr=&count=` | disassembly with symbols and breakpoints |
| GET | `/api/memory?addr=&len=` | memory read (side-effect free) |
| GET | `/api/history` | backlog for late-joining clients |
| GET | `/api/report/power.{csv,json,html}`, `/api/report/board.svg` | reports |
| GET | `/api/scenarios` · POST `/api/scenarios/run {file}` | scenario list / run on a private twin |
| GET | `/metrics` | Prometheus metrics |
