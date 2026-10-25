# PROGRESS — Embedded Digital Twin Studio

Hand-off log between sessions. Newest entry on top.

## Status

| Milestone | State |
|-----------|-------|
| feat(core): Cortex-M4 core, STM32F407 SoC, devices, firmware | done |
| feat(engine): power/thermal/environment, faults, scenarios, snapshots | done |
| feat(comm): wire format, GDB RSP server + QEMU client, WebSocket server | pending |
| feat(ui): Studio web app | pending |
| docs/ci: runbooks, architecture, CI, Docker | pending |

## Log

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
