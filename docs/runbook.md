# Runbook

## Install

| Tool | Version | Debian/Ubuntu |
|---|---|---|
| Rust | ≥ 1.88 | <https://rustup.rs> |
| Node.js | ≥ 20.19 | <https://nodejs.org> or nvm |
| ARM GCC | any recent | `apt install gcc-arm-none-eabi libnewlib-arm-none-eabi` |
| make | | `apt install make` |
| QEMU (optional) | ≥ 7.2 | `apt install qemu-system-arm` |
| GDB (optional) | | `apt install gdb-multiarch` |

`./scripts/check-deps.sh` reports what is missing. `./setup.sh --install-deps`
installs the apt packages.

## Run

```bash
make studio                                   # release build + serve on :8080, GDB :3333
twin-studio serve --help                      # all options
```

| Option / env var | Default | Meaning |
|---|---|---|
| `--host` / `TWIN_HOST` | 127.0.0.1 | bind address (the container uses 0.0.0.0) |
| `--port` / `TWIN_PORT` | 8080 | HTTP + WebSocket |
| `--gdb-port` / `TWIN_GDB_PORT` | 3333 | GDB remote (0 disables) |
| `--firmware` / `TWIN_FIRMWARE` | – | image loaded at start |
| `--board` / `TWIN_BOARD` | bundled TwinBoard-F407 | board TOML |
| `--web-dir` / `TWIN_WEB_DIR` | web/dist | static UI |
| `--scenario-dir` / `TWIN_SCENARIO_DIR` | scenarios | scenarios offered in the UI |
| `--speed` | 1.0 | simulated s per wall s (0 = max) |
| `--seed` | 1 | RNG seed (determinism) |
| `--backend` | native | `native` twin or `qemu` |
| `--paused` | off | start paused |
| `TWIN_LOG` | info | tracing filter, e.g. `twin_studio=debug` |

**Security.** The server has no authentication, and the GDB port allows
arbitrary memory writes. Keep the default localhost binding for personal
use. For shared deployments, put it behind an authenticating reverse proxy
and do not expose port 3333.

## Container

```bash
docker build -t embedded-twin-studio .                    # runtime image (non-root, healthcheck)
docker build --build-arg WITH_QEMU=0 -t ets-slim .        # without QEMU (smaller)
docker build --target test .                              # full test gate incl. QEMU lockstep
docker run --rm -p 8080:8080 -p 3333:3333 -v $PWD/fw:/fw embedded-twin-studio serve --firmware /fw/app.elf
```

With BuildKit/buildx (CI), only the requested target is built. The legacy
builder (`DOCKER_BUILDKIT=0`) also runs the `test` stage, which then acts as
a build gate.

## Health and monitoring

- `GET /api/health` returns `{"status":"ok",...}`. The container
  `HEALTHCHECK` polls it.
- `GET /metrics` exposes Prometheus metrics: simulated time, cycles,
  instructions, real-time ratio, MIPS, supply current, junction temperature,
  resets, subscribers, dropped events.
- Logs are structured `tracing` output on stderr.
- Slow clients: the broadcast queue holds 2048 frames. A client that falls
  behind receives a `lagged` log frame and resynchronises; the simulation
  never blocks on clients.

## Troubleshooting

| Symptom | Cause / fix |
|---|---|
| "web UI not found; serving API only" | run `make web` or pass `--web-dir` |
| Console shows nothing | the USART TX pin is not muxed (see the Diagnostics tab), or a baud mismatch; check for framing-error diagnostics |
| Core state `Lockup` | a fault inside HardFault/NMI. The Diagnostics tab shows the reason. The watchdog (if running) will reset the MCU |
| `NOCP` UsageFault | firmware uses the FPU; build with `-mfloat-abi=soft` |
| Lockstep test skipped | QEMU missing; set `TWIN_REQUIRE_QEMU=1` to make it fatal (CI and the container do) |
| Real-time ratio < 1 | a busy core at 168 MHz exceeds interpreter throughput (~57 MIPS); lower `--speed` or let the firmware sleep |
| npm `edgesOut` crash | npm 10 peer-resolution bug with newer vitest; the lockfile pins compatible versions, so use `npm ci` |

## Writing a board file

Copy `boards/twinboard-f407.toml`. Pins use `P<port><n>` names; the loader
rejects pin conflicts and unknown device kinds. Supported device kinds:
`lis3dsh` (SPI) and `tmp102` (I2C). LEDs, buttons, potentiometers and
consoles are generic. The `layout` and `at` coordinates (mm) drive the PCB
and 3D views. `power` and `thermal` tune the models.

## Writing a scenario

```toml
name = "my-check"
firmware = "../firmware/build/demo.elf"   # relative to this file
duration_ms = 2000
seed = 1

[environment]                              # initial conditions (board soaked)
ambient_c = 40.0

[[stimulus]]
at_ms = 300
action = { type = "uart_send", text = "m" }

[[fault]]
at_ms = 800
duration_ms = 50
kind = { type = "brownout", vdd = 1.7 }

[[expect]]
type = "reset_cause"                       # also: uart_contains, uart_not_contains, reset_count,
cause = "brownout"                         # no_lockup, max_avg_current_ma, max_junction_c,
                                           # no_error_diagnostics, diagnostic_contains, led_duty, cpu_state
```

Run it with `twin-studio scenario path/to/file.toml`. Add it to
`crates/twin-engine/tests/scenarios.rs`; a test fails if a scenario file is
missing from there.

## Extending the twin

- **A new peripheral**: add a model in `crates/twin-core/src/periph/` with
  `read`/`write`/`next_event`/`advance`/`irq_asserted`. Register its address
  range and clock gate in `soc/map.rs`, dispatch it in `soc/glue.rs`, and
  describe its registers in `regmap.rs`.
- **A new device**: implement `SpiDevice` or `I2cDevice` in `devices.rs` and
  add it to `make_spi_device` / `make_i2c_device`.
- **Wire-format change**: bump `twin_proto::VERSION`, update `web/src/proto.ts`,
  regenerate the fixtures with `UPDATE_FIXTURES=1 cargo test -p twin-proto`,
  and keep both test suites green.
