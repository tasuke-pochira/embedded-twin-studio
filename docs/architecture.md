# Architecture

## Components

```mermaid
flowchart LR
  subgraph core["twin-core"]
    CPU["Cortex-M4 core<br/>decode → execute<br/>exceptions"] -->|Bus trait| SOC["Soc<br/>memories · bit-band<br/>MMIO decode · clock gating"]
    SOC --> SCS["SCS<br/>NVIC · SCB · SysTick<br/>DWT · ITM"]
    SOC --> PER["Peripherals<br/>RCC GPIO EXTI TIM USART<br/>SPI I2C ADC IWDG FLASH CRC"]
    PER <--> DEV["Board devices<br/>LIS3DSH · TMP102 · LEDs<br/>button · pot · console"]
    M["Machine<br/>run loop · breakpoints<br/>semihosting · resets"] --> CPU
    M --> SOC
  end
  subgraph engine["twin-engine"]
    T["Twin<br/>sub-step synchroniser"] --> M
    T --> ENV["Environment"] --> DEV
    T --> PWR["Power model"]
    T --> TH["Thermal RC"] -->|die temp| PER
    T --> F["Fault injector"]
    T --> REC["Recorder"]
    SC["Scenarios"] --> T
  end
  subgraph studio["twin-studio"]
    S["Session thread<br/>Pacer"] --> T
    S -->|TWF1 Bytes| BC(("broadcast"))
    BC --> WS["WebSocket clients"]
    API["REST API"] --> S
    G["GDB bridge"] --> S
    Q["QEMU backend"] -.->|alt. session| BC
  end
  WS --> UI["web/ Studio UI"]
  GDB["gdb-multiarch"] --> G
```

## The core: an event-driven machine

The CPU interprets Thumb-2 against the `Bus` trait. `Soc` implements the bus:
flash (aliased at 0), SRAM, CCM, backup SRAM and system memory take a fast
path, and everything else goes through MMIO decode
(`soc/map.rs: decode_periph`). Peripherals are *lazy*: their counters
advance analytically between events, and each one reports
`next_event() -> cycle`.

`Machine::run_until` runs instructions until the earliest peripheral event,
processes that event, and repeats. When the core sleeps (WFI/WFE), time jumps
straight to the next event. This is why a 168 MHz firmware that mostly
sleeps simulates far faster than real time. Any MMIO access first brings all
peripherals up to the current cycle (`advance_all`), so reads such as
`TIMx_CNT` or `USART_SR` are exact.

Interrupts are level-sensitive as on the NVIC: after any peripheral change or
exception return, `update_irqs` re-pends every asserted line that is not
active.

Time is kept in HCLK cycles. A `TimeBase` maps cycles to picoseconds across
clock switches, so a firmware that boots on HSI (16 MHz) and switches to the
168 MHz PLL keeps continuous simulated time.

## Synchronising firmware and physics

`Twin::advance` steps in 0.5 ms sub-steps (shortened to land exactly on any
scheduled fault or stimulus). Each sub-step does four things:

1. Apply due faults and stimuli; revert expired faults.
2. Drive device inputs from the environment and thermal state: acceleration
   vector → LIS3DSH, board temperature → TMP102, junction temperature → ADC
   channel 16, VDD → ADC reference and LED currents.
3. Run the machine for the sub-step.
4. Sample power over the interval, weighted by the measured sleep fraction,
   integrate energy, and step the thermal network.

## Threading and transport

```mermaid
sequenceDiagram
  participant UI as Browser
  participant WS as axum WS task
  participant Sim as Session thread
  participant GDB as GDB thread
  UI->>WS: JSON Command
  WS->>Sim: SimRequest::Command (mpsc + oneshot)
  Sim-->>WS: CommandResult
  WS-->>UI: Log frame {type: result}
  loop every 33 ms while running
    Sim->>Sim: Pacer.plan() → Twin.advance(slice)
    Sim->>WS: broadcast Bytes (encoded once)
    WS-->>UI: binary TWF1 frames (through simulated link impairment)
  end
  GDB->>Sim: SimRequest::Gdb(op) (blocking oneshot)
```

- **Session thread** (std thread): owns the `Twin`. It is the only writer, so
  the twin needs no locks.
- **Fan-out**: every frame is encoded once into `bytes::Bytes` and sent on a
  `tokio::sync::broadcast` channel. Subscribers share the same buffer by
  reference count. A lagging client receives a `lagged` notice instead of
  stalling the simulation.
- **Late joiners** fetch `/api/history` (console backlog, recent edges, bus
  events, power, diagnostics, faults).
- **Pacer**: converts wall time × speed into simulated time per tick, caps
  accumulated debt, and the session reports the *effective* sim/wall ratio.

## Determinism

Every stochastic effect (ADC noise, UART line faults, random bit-flip
targets, SRAM power-on contents, accelerometer noise) draws from seeded
`xoshiro256**` generators. With the same firmware, board, scenario and seed,
the cycle count, instruction count and every byte of output are identical.
The `runs_are_deterministic` test enforces this.

## Verification strategy

| Level | Mechanism |
|---|---|
| Instruction semantics | Unit tests with assembler-verified encodings; golden decode vectors cross-checked with objdump |
| Whole-core correctness | Lockstep against QEMU over `firmware/cputest` (register file + flags after every instruction) |
| Peripherals | Register-level unit tests per peripheral (RM0090 sequences, e.g. I2C EV5/EV6/EV8) |
| Firmware behaviour | `firmware.rs` integration tests and 7 TOML scenarios (boot, brown-out, watchdog, sensor loss, SEU, clock drift, thermal) |
| Transport | Golden TWF1 frames decoded by both Rust and TypeScript |
| Server | `server_e2e.rs` drives the real binary over HTTP, WebSocket and GDB |
| UI | Playwright: live streaming, console round-trip, fault injection, scenarios, phone layout |
