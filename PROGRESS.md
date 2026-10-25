# PROGRESS — Embedded Digital Twin Studio

Hand-off log between sessions. Newest entry on top.

## Status

| Milestone | State |
|-----------|-------|
| feat(core): Cortex-M4 core, STM32F407 SoC, devices, firmware | done |
| feat(engine): power/thermal/environment, faults, scenarios, snapshots | done |
| feat(comm): wire format, GDB RSP server + QEMU client, WebSocket server | done |
| feat(ui): Studio web app | done |
| docs/ci: runbooks, architecture, CI, Docker | done |

## Log

### 2026-10-25 — production readiness
- Makefile, setup.sh (one command: ./setup.sh --run), check-deps, Dockerfile
  (verified: image builds, in-container test gate passes incl. lockstep on
  QEMU 7.2 + GCC 12, container serves UI/API, non-root, healthcheck),
  devcontainer, CI (rust/msrv/web/e2e/scenarios/docker), twin-snapshot PR
  workflow (verified locally: dropping the idle WFI shows +156% current).
- Docs: README, architecture, modeling (fidelity/limits), wire protocol,
  runbook, 4 ADRs, CLAUDE.md.
- Status: all milestones done. Ideas for next steps: FPU (VFPv4) emulation,
  DMA, input capture/encoder timers, KiCad netlist import for boards, more
  MCU families, authenticated multi-user sessions.

### 2026-10-25 — ui
- web/: Vite + TypeScript + Three.js (lazy-loaded), no framework. Header run
  controls/status; PCB SVG (PWM glow, press/hold button, draggable pot, bus
  activity traces, die heat tint) and 3D board; logic analyser (per-pixel
  bucketing, UART/SPI/I2C decode overlays, IRQ + supply lanes); console,
  bus monitor (assembled SPI/I2C/UART transactions), diagnostics; registers
  with field meanings/edit; CPU + NVIC + disassembly/breakpoints; power KPIs,
  stacked chart, consumer breakdown; environment, 12 fault templates,
  scenario runner. Dark/light themes, responsive to 390 px.
- Tests: vitest decodes Rust golden frames; Playwright e2e (npm run e2e)
  boots the release server and checks streaming, console round-trip, fault
  injection, scenarios and phone overflow.
- Session: telemetry `realtime` is now the effective sim/wall ratio.
- Resume at: docs, CI workflows, Dockerfile/devcontainer, Makefile/setup.sh.

### 2026-10-25 — comm
- twin-proto: TWF1 binary frames (telemetry, edges, bus events, console,
  power, JSON log), 4-byte aligned, golden fixtures in tests/fixtures shared
  with the web decoder (regenerate: UPDATE_FIXTURES=1 cargo test -p twin-proto).
- twin-gdb: RSP codec, GDB stub (target.xml m-profile + m-system, Z0/Z1,
  vCont, qRcmd, no-ack), RSP client, QEMU launcher, MachineTarget.
  Lockstep vs QEMU: 99,871 cputest instructions identical.
- twin-studio: session thread + Pacer, broadcast fan-out, axum REST/WS,
  simulated link impairment per client, GDB bridge on the live session,
  QEMU backend, CLI (serve/run/scenario/diff/disasm/gdb/qemu-inspect/info),
  Prometheus /metrics, JUnit output. e2e test drives the real binary.
- Resume at: web UI (web/).

### 2026-10-25 — engine
- twin-engine: Environment (tilt/vibration/noise/VDD/pots), DS8626-anchored
  power model, exact-exponential thermal RC network, FaultInjector (bit-flip by
  address/symbol/random, brown-out, UART noise, device disconnect/stuck,
  sensor stuck, HSE drift, LSI drift, spurious IRQ, NRST, link degradation),
  Recorder with adaptive power decimation, Twin sub-step synchroniser, Pacer,
  TOML scenarios with assertions, snapshots + Markdown diff, CSV/JSON/HTML
  power reports and board SVG. 7 scenarios in /scenarios all pass.
- twin-core: regmap (mini-SVD) for register viewer/snapshots.
- Resume at: twin-proto + twin-gdb + twin-studio server.

### 2026-10-25 — core
- twin-core: ARMv7-M Thumb-2 decoder/executor (integer ISA + common DSP),
  NVIC/SCB/SysTick/DWT/ITM, exception model with tail-chaining and lockup.
- STM32F407 SoC: RCC clock tree, GPIO electrical resolution, EXTI/SYSCFG,
  TIM1–7 (PWM), USART (frame timing, baud-mismatch resampling), SPI, I2C
  (RM0090 event sequence), ADC1, IWDG, FLASH (program/erase), CRC, bit-band.
- Devices: LIS3DSH, TMP102, LEDs, button, pot, UART console; TOML boards.
- firmware/demo exercises everything; firmware/cputest matches QEMU output.
- Resume at: twin-engine.
