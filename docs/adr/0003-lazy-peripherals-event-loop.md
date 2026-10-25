# ADR 0003: Lazy peripherals with an event-driven run loop

## Status
Accepted

## Context
Ticking every peripheral every cycle would cost more than executing the
instruction. Typical firmware sleeps in WFI most of the time.

## Decision
Peripheral state advances analytically between events. Each peripheral
exposes `next_event()`, and the machine executes instructions until the
earliest event, or jumps straight to it while the core sleeps. MMIO accesses
first bring every peripheral up to the current cycle, so reads are exact.
PWM above ~2.6 MHz (period < 64 HCLK cycles) without interrupt consumers is
evaluated analytically (duty only) instead of edge by edge.

## Consequences
- The sleep-dominated demo firmware runs about 90× real time; busy code runs
  at ~57 MIPS.
- Each peripheral must compute its own next event correctly. Unit tests pin
  the timing (e.g. PWM edge times, USART frame times, I2C byte times).
