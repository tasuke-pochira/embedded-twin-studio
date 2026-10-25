# ADR 0002: Hand-specified aligned binary frames (TWF1) instead of Protobuf/FlatBuffers

## Status
Accepted

## Context
Telemetry runs at about 30 Hz with a register block of about 200 words,
plus bursts of up to 20k pin edges per frame. Clients are browsers. Protobuf
needs per-message decode allocations. FlatBuffers would fit, but adds a
schema compiler to both the Rust and the web builds.

## Decision
A small versioned little-endian format with 4-byte aligned sections. Frames
are encoded once into `Bytes` and shared by every subscriber; the browser
reads them through `DataView` and typed-array views (the register block is a
zero-copy `Uint32Array`). Control traffic is JSON (low rate, human-readable).

## Consequences
- No codegen toolchain; the decoder is ~150 lines per language.
- Compatibility is enforced by golden fixtures decoded by both Rust and
  TypeScript tests; any layout change fails CI until both sides and
  `VERSION` are updated.
