# Embedded Digital Twin Studio

A real-time digital twin of an STM32F407 board: load the firmware ELF you
would flash, and watch register states, bus traffic, pin waveforms, power
draw and die temperature live in the browser, while you poke at the physical
world (tilt, heat, supply dips) and inject faults. Debug it with GDB, script
it in CI, and get a power/behaviour diff on every pull request.

![Studio](docs/img/studio.png)

## What is in the box

| Layer | What it does |
|---|---|
| **twin-core** | Cortex-M4 Thumb-2 interpreter (integer ISA + common DSP ops) with NVIC, SysTick, SCB, DWT, ITM; STM32F407 SoC: RCC clock tree, GPIO electrical resolution, EXTI, TIM1–7 with PWM, USART, SPI, I2C, ADC1, IWDG, FLASH programming, CRC, bit-band; board devices (LIS3DSH, TMP102, LEDs, button, pot, UART console) from a TOML board file. Event-driven: idle firmware fast-forwards through WFI. |
| **twin-engine** | Environment (ambient, tilt, vibration, VDD), datasheet-anchored power model, thermal RC network, fault injection, deterministic TOML scenarios with assertions, snapshots + Markdown diffs, power reports. |
| **twin-gdb** | GDB stub (attach `gdb-multiarch` to the twin) and an RSP client that drives QEMU's gdbstub. |
| **twin-proto** | TWF1, a versioned, aligned little-endian binary telemetry format. |
| **twin-studio** | Server + CLI: WebSocket stream, REST API, GDB bridge, QEMU backend, headless CI runs, Prometheus metrics. |
| **web/** | Studio UI: PCB and 3D board, logic analyser with UART/SPI/I2C decode, register viewer, CPU/NVIC/disassembly, power, console, bus monitor, environment, fault injection, scenarios. |
| **firmware/** | Bare-metal C demo exercising every modelled subsystem, and a CPU torture test. |

**Verified, not assumed.** The CPU core executes `firmware/cputest`
(about 100k instructions of 64-bit division, bitfields, DSP multiplies,
saturation, table branches, recursion and SVC) **in lockstep with QEMU,
comparing every register after every instruction**. Its semihosting output
matches QEMU's byte-for-byte. A real `gdb-multiarch` session runs against the
twin's stub in the test suite.

## Quick start

```bash
./setup.sh --run           # check toolchains, build, test, launch http://localhost:8080
```

Or step by step:

```bash
make setup                 # verify toolchains, npm ci
make build                 # firmware + web UI + release server
make test                  # Rust + web tests (QEMU lockstep runs if QEMU is installed)
make studio                # http://localhost:8080, GDB on :3333
```

Container (no local toolchains):

```bash
docker build -t embedded-twin-studio .
docker run --rm -p 8080:8080 -p 3333:3333 embedded-twin-studio
```

Requirements: Rust ≥ 1.88, Node ≥ 20.19, `arm-none-eabi-gcc`, make.
Optional: `qemu-system-arm` (QEMU backend and lockstep verification) and
`gdb-multiarch`. A devcontainer is provided in `.devcontainer/`.

## Using it

**Studio.** Load firmware (ELF / Intel HEX / raw .bin) from the header or
with `--firmware`. Space runs/pauses and S single-steps. Press the board's
button by clicking it (PCB or 3D) and drag the potentiometer. Click an
address in the disassembly to toggle a breakpoint. Click a register value to
write it through the bus, with real side effects.

**GDB.**

```bash
gdb-multiarch firmware/build/demo.elf -ex 'target remote :3333'
(gdb) break clock_init
(gdb) continue
(gdb) monitor reset
```

GDB and the UI drive the same live session. Attaching pauses the twin.

**Headless / CI.**

```bash
twin-studio run --firmware fw.elf --duration-ms 3000 --out out/   # snapshot.json, power.{csv,json,html}, board.svg, console.log
twin-studio scenario scenarios/*.toml --junit out/junit.xml        # deterministic pass/fail
twin-studio diff base/snapshot.json head/snapshot.json             # Markdown regression table
twin-studio disasm fw.elf --symbol main
twin-studio gdb fw.elf --port 3333                                 # GDB server, no UI
twin-studio qemu-inspect fw.elf --peripheral USART2,SysTick        # register viewer over QEMU's gdbstub
```

`.github/workflows/twin-snapshot.yml` runs base and head firmware on every
pull request and posts the diff as a sticky comment: average/peak current,
energy, CPU active time, junction temperature, flash/RAM, resets, new
diagnostics and configuration-register changes.

**QEMU backend.** `twin-studio serve --backend qemu --firmware fw.elf`
runs the firmware in `qemu-system-arm -M netduinoplus2` and serves registers,
memory, disassembly, breakpoints and the console through QEMU's GDB stub.
Physics, power, waveforms and fault injection need the native twin.

## Fault injection

Bit-flips (by ELF symbol, address, random .data/.bss, flash, or core
register), brown-out (below BOR the MCU is held in reset and reboots), UART
line drop/corruption, sensor disconnect or stuck data, stuck physical
inputs, HSE crystal drift (UART framing errors emerge from bit-level
resampling), LSI drift (watchdog timing), spurious IRQs, NRST, and
telemetry-link latency/jitter/loss. Each fault reverts automatically after
its duration. The scenarios in `scenarios/` show how to assert the firmware's
reaction.

## Performance

Measured on the release build on a 16-thread x86-64 workstation:

| Workload | Result |
|---|---|
| Demo firmware (168 MHz, sleeps in WFI between 1 kHz ticks) | ~90× real time |
| Busy core (no sleep) | ~57 MIPS sustained, about 0.35× real time at 168 MHz |
| `make test` (90 Rust + 5 web tests, incl. QEMU lockstep) | under 20 s |

The Studio paces the simulation to the requested speed (0.1× to max) and
reports the achieved ratio.

## Documentation

- [docs/architecture.md](docs/architecture.md): components, data flow, threading, timing model
- [docs/modeling.md](docs/modeling.md): fidelity notes, power/thermal model, and what is not modelled
- [docs/wire-protocol.md](docs/wire-protocol.md): TWF1 frame layouts and the command API
- [docs/runbook.md](docs/runbook.md): install, configure, operate, troubleshoot, extend
- [docs/adr/](docs/adr/): design decisions

## Repository layout

```
crates/twin-core     CPU, SoC, peripherals, devices, board files, machine
crates/twin-engine   physics, faults, scenarios, snapshots, reports
crates/twin-proto    TWF1 wire format (+ golden fixtures shared with web/)
crates/twin-gdb      GDB RSP server/client, QEMU launcher
crates/twin-studio   server + CLI
web/                 Studio UI (Vite, TypeScript, Three.js)
firmware/            demo + cputest firmware (arm-none-eabi-gcc)
boards/              board descriptions (TOML)
scenarios/           deterministic CI scenarios (TOML)
```

## Licence

MIT, see `LICENSE`.
