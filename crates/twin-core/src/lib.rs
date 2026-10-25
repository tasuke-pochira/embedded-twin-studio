//! twin-core: cycle-approximate STM32F407 (Cortex-M4) emulation for the
//! Embedded Digital Twin Studio.
//!
//! Layering: [`cpu`] executes Thumb-2 against the [`cpu::Bus`] trait, which
//! [`soc::Soc`] implements with memories, the System Control Space and the
//! [`periph`] models. [`devices`] are the parts soldered to the board described
//! by [`board::BoardConfig`]. [`machine::Machine`] ties it together with the
//! event-driven run loop.

pub mod board;
pub mod cpu;
pub mod devices;
pub mod elf;
pub mod machine;
pub mod periph;
pub mod regmap;
pub mod rng;
pub mod scs;
pub mod soc;
pub mod trace;

pub use board::BoardConfig;
pub use elf::FirmwareImage;
pub use machine::{Machine, StopReason};
