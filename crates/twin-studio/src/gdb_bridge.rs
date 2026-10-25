//! GDB server for the live session: a [`GdbTarget`] that forwards every
//! operation to the session thread, so GDB and the Studio UI drive the same
//! twin at the same time.

use crate::sim::{GdbOp, GdbReply, SimHandle, SimRequest};
use std::net::TcpListener;
use twin_gdb::server::{GdbTarget, NUM_REGS, StopEvent};

struct ChannelTarget {
    sim: SimHandle,
}

impl ChannelTarget {
    fn op(&self, op: GdbOp) -> Option<GdbReply> {
        self.sim.ask_blocking(|tx| SimRequest::Gdb(op, tx))
    }
}

impl GdbTarget for ChannelTarget {
    fn read_registers(&mut self) -> [u32; NUM_REGS] {
        match self.op(GdbOp::ReadRegs) {
            Some(GdbReply::Regs(r)) => r,
            _ => [0; NUM_REGS],
        }
    }

    fn write_register(&mut self, n: usize, value: u32) {
        self.op(GdbOp::WriteReg(n, value));
    }

    fn read_memory(&mut self, addr: u32, len: usize) -> Option<Vec<u8>> {
        match self.op(GdbOp::ReadMem(addr, len)) {
            Some(GdbReply::Mem(m)) => m,
            _ => None,
        }
    }

    fn write_memory(&mut self, addr: u32, data: &[u8]) -> bool {
        matches!(self.op(GdbOp::WriteMem(addr, data.to_vec())), Some(GdbReply::Done(true)))
    }

    fn step(&mut self) -> StopEvent {
        match self.op(GdbOp::Step) {
            Some(GdbReply::Stop(Some(e))) => e,
            _ => StopEvent::Trap,
        }
    }

    fn resume(&mut self) {
        self.op(GdbOp::Resume);
    }

    fn poll_stop(&mut self) -> Option<StopEvent> {
        match self.op(GdbOp::PollStop) {
            Some(GdbReply::Stop(e)) => e,
            _ => Some(StopEvent::Interrupted),
        }
    }

    fn halt(&mut self) -> StopEvent {
        match self.op(GdbOp::Halt) {
            Some(GdbReply::Stop(Some(e))) => e,
            _ => StopEvent::Interrupted,
        }
    }

    fn set_breakpoint(&mut self, addr: u32, set: bool) {
        self.op(GdbOp::Breakpoint(addr, set));
    }

    fn monitor(&mut self, cmd: &str) -> String {
        match self.op(GdbOp::Monitor(cmd.to_string())) {
            Some(GdbReply::Text(t)) => t,
            _ => String::new(),
        }
    }

    fn attached(&mut self, on: bool) {
        self.op(GdbOp::Attach(on));
    }
}

/// Accept GDB connections one at a time on `addr` (blocking thread).
pub fn spawn(addr: String, sim: SimHandle) -> std::io::Result<u16> {
    let listener = TcpListener::bind(&addr)?;
    let port = listener.local_addr()?.port();
    std::thread::Builder::new().name("twin-gdb".into()).spawn(move || {
        for conn in listener.incoming() {
            match conn {
                Ok(stream) => {
                    let peer = stream.peer_addr().map(|p| p.to_string()).unwrap_or_default();
                    tracing::info!(%peer, "GDB client attached");
                    let mut target = ChannelTarget { sim: sim.clone() };
                    if let Err(e) = twin_gdb::serve(&mut target, stream) {
                        tracing::warn!(%peer, error = %e, "GDB session ended with error");
                    } else {
                        tracing::info!(%peer, "GDB client detached");
                    }
                }
                Err(e) => tracing::warn!(error = %e, "GDB accept failed"),
            }
        }
    })?;
    Ok(port)
}
