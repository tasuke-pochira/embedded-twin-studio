//! twin-gdb: GDB Remote Serial Protocol for the Embedded Digital Twin.
//!
//! - [`server`]: a GDB stub over any [`server::GdbTarget`], so GDB/IDEs attach
//!   to the twin like to an ST-LINK.
//! - [`client`]: an RSP client used to drive QEMU's gdbstub ([`qemu`]) for the
//!   QEMU register-viewer backend and lockstep verification of the CPU core.

pub mod client;
pub mod machine_target;
pub mod packet;
pub mod qemu;
pub mod server;

pub use client::RspClient;
pub use server::{GdbTarget, StopEvent, serve};
