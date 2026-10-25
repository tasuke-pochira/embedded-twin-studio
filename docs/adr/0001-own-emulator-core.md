# ADR 0001: Build our own Cortex-M core instead of wrapping QEMU

## Status
Accepted

## Context
The product promise is "see register states, bus traffic and power live".
QEMU's STM32 machines model only a subset of peripherals (no GPIO on F405,
no I2C, no RCC flags). Its timing is not cycle-related, and its gdbstub only
gives snapshots after halting the CPU. Fault injection, power estimation and
deterministic CI runs all need full control of time and of every
peripheral access.

## Decision
Implement the CPU, SoC and devices in Rust (twin-core), event-driven and
seeded. Keep QEMU as (a) an optional backend observed through its gdbstub
(the original "web register viewer via QEMU's GDB stub" plan) and (b) the
reference for lockstep verification of our core.

## Consequences
- Full visibility: every MMIO access, pin edge and IRQ is observable; physics
  and faults are first-class.
- Correctness risk in the CPU is mitigated by differential lockstep testing
  against QEMU on every CI run.
- Each new peripheral or MCU family is an explicit modelling effort.
