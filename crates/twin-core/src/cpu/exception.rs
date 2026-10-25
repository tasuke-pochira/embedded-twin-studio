//! Exception model: priority arbitration, stacking, tail-chaining, fault
//! escalation and lockup (ARMv7-M ARM B1.5).

use super::*;
use crate::scs::*;

impl Cpu {
    /// Current execution priority including PRIMASK/BASEPRI/FAULTMASK boosts.
    pub fn execution_priority(&self, scs: &Scs) -> i32 {
        let mut p = self.priority_without_primask(scs);
        if self.primask {
            p = p.min(0);
        }
        p
    }

    fn priority_without_primask(&self, scs: &Scs) -> i32 {
        let mut p = scs.active_priority();
        if self.basepri != 0 {
            p = p.min(scs.group_of(self.basepri));
        }
        if self.faultmask {
            p = p.min(-1);
        }
        p
    }

    /// Pending exception that would preempt right now, if any.
    pub fn deliverable_exception(&self, scs: &Scs) -> Option<usize> {
        let exc = scs.highest_pending()?;
        (scs.group_priority(exc) < self.execution_priority(scs)).then_some(exc)
    }

    /// Wake-up condition for WFI/WFE: a pending exception that would preempt
    /// if PRIMASK were clear (B1.5.19), or the event register for WFE.
    pub fn should_wake(&self, scs: &Scs) -> bool {
        let CpuState::Sleeping { wfe, .. } = self.state else {
            return false;
        };
        if wfe && self.event_register {
            return true;
        }
        match scs.highest_pending() {
            Some(exc) => scs.group_priority(exc) < self.priority_without_primask(scs),
            None => false,
        }
    }

    pub fn wake(&mut self) {
        if let CpuState::Sleeping { wfe, .. } = self.state {
            if wfe {
                self.event_register = false;
            }
            self.state = CpuState::Running;
        }
    }

    fn lockup(&mut self, reason: String) -> Event {
        self.state = CpuState::Lockup;
        self.lockup_reason = Some(reason);
        Event::Lockup
    }

    /// Push the exception frame and vector to `exc`.
    pub(crate) fn exception_entry<B: Bus>(&mut self, bus: &mut B, exc: usize, return_addr: u32) -> Event {
        let sp = self.sp();
        let force_align = bus.scs().ccr & 0x200 != 0;
        let frame_align = force_align && sp & 4 != 0;
        let frame = sp.wrapping_sub(0x20) & if force_align { !4 } else { !0 };
        let xpsr = (self.xpsr() & !(1 << 9)) | ((frame_align as u32) << 9);
        let words = [self.r[0], self.r[1], self.r[2], self.r[3], self.r[12], self.r[14], return_addr, xpsr];
        for (i, w) in words.iter().enumerate() {
            if bus.write(frame + 4 * i as u32, MemSize::Word, *w).is_err() {
                return self.stacking_error(bus, exc, frame + 4 * i as u32);
            }
        }
        self.set_sp(frame);
        self.r[14] = if self.handler_mode {
            0xFFFF_FFF1
        } else if self.using_psp() {
            0xFFFF_FFFD
        } else {
            0xFFFF_FFF9
        };
        self.exception_taken(bus, exc)
    }

    fn stacking_error<B: Bus>(&mut self, bus: &mut B, exc: usize, addr: u32) -> Event {
        let scs = bus.scs();
        scs.cfsr |= CFSR_STKERR;
        if exc == EXC_HARDFAULT || exc == EXC_NMI || self.execution_priority(scs) < 0 {
            return self.lockup(format!("stacking error at 0x{addr:08x} while entering exception {exc}"));
        }
        scs.hfsr |= HFSR_FORCED;
        scs.clear_pending(exc);
        // A second stacking attempt for HardFault at the same SP faults again → lockup.
        let sp = self.sp().wrapping_sub(0x20);
        if bus.write(sp, MemSize::Word, 0).is_err() {
            return self.lockup(format!("stack pointer 0x{:08x} is not writable (exception {exc})", self.sp()));
        }
        let ret = self.r[15];
        self.exception_entry(bus, EXC_HARDFAULT, ret)
    }

    fn exception_taken<B: Bus>(&mut self, bus: &mut B, exc: usize) -> Event {
        let vtor = bus.scs().vtor;
        let vector = match bus.read(vtor.wrapping_add(4 * exc as u32), MemSize::Word) {
            Ok(v) => v,
            Err(_) => {
                if exc == EXC_HARDFAULT {
                    return self.lockup("vector table read failed for HardFault".into());
                }
                bus.scs().hfsr |= HFSR_VECTTBL;
                return self.exception_taken(bus, EXC_HARDFAULT);
            }
        };
        self.handler_mode = true;
        self.ipsr = exc as u32;
        self.t = vector & 1 != 0;
        self.it = 0;
        self.control &= !2;
        self.exclusive = None;
        self.state = CpuState::Running;
        self.r[15] = vector & !1;
        let scs = bus.scs();
        scs.clear_pending(exc);
        scs.active |= 1u128 << exc;
        if let Some(c) = scs.entry_count.get_mut(exc) {
            *c += 1;
        }
        Event::None
    }

    /// Exception return triggered by loading an EXC_RETURN value into PC.
    pub(crate) fn exception_return<B: Bus>(&mut self, bus: &mut B, exc_return: u32) -> Result<(), Fault> {
        let returning = self.ipsr as usize;
        let mode = exc_return & 0xF;
        if !matches!(mode, 0x1 | 0x9 | 0xD) || exc_return & 0x0FFF_FFE0 != 0x0FFF_FFE0 {
            return Err(Fault::InvPc);
        }
        {
            let scs = bus.scs();
            if returning >= NUM_EXC || !scs.is_active(returning) {
                return Err(Fault::InvPc);
            }
            scs.active &= !(1u128 << returning);
        }
        if returning != EXC_NMI {
            self.faultmask = false;
        }
        // Tail-chain: a pending exception that can preempt the context we are
        // returning to is taken without unstacking.
        let to_thread = mode != 0x1;
        let scs = bus.scs();
        if let Some(exc) = scs.highest_pending() {
            let mut target_prio = scs.active_priority();
            if self.basepri != 0 {
                target_prio = target_prio.min(scs.group_of(self.basepri));
            }
            if self.primask {
                target_prio = target_prio.min(0);
            }
            if scs.group_priority(exc) < target_prio {
                bus.add_cycles(6);
                self.r[14] = exc_return;
                let _ = self.exception_taken(bus, exc);
                return Ok(());
            }
        }
        let frame = if mode == 0xD { self.psp } else { self.msp };
        let mut words = [0u32; 8];
        for (i, w) in words.iter_mut().enumerate() {
            match bus.read(frame.wrapping_add(4 * i as u32), MemSize::Word) {
                Ok(v) => *w = v,
                Err(_) => {
                    bus.scs().cfsr |= CFSR_UNSTKERR;
                    self.lockup(format!("unstacking error at 0x{:08x}", frame.wrapping_add(4 * i as u32)));
                    return Ok(());
                }
            }
        }
        bus.add_cycles(10);
        self.handler_mode = !to_thread;
        if mode == 0xD {
            self.control |= 2;
        } else {
            self.control &= !2;
        }
        self.r[0] = words[0];
        self.r[1] = words[1];
        self.r[2] = words[2];
        self.r[3] = words[3];
        self.r[12] = words[4];
        self.r[14] = words[5];
        self.r[15] = words[6] & !1;
        let psr = words[7];
        let new_sp = frame.wrapping_add(0x20).wrapping_add(if psr & (1 << 9) != 0 { 4 } else { 0 });
        if mode == 0xD {
            self.psp = new_sp;
        } else {
            self.msp = new_sp;
        }
        self.set_xpsr(psr);
        self.exclusive = None;
        if to_thread && bus.scs().scr & 2 != 0 {
            // SLEEPONEXIT (modelled as unstack-then-sleep, functionally equivalent).
            let deep = bus.scs().scr & 4 != 0;
            self.state = CpuState::Sleeping { wfe: false, deep };
        }
        Ok(())
    }

    /// Map a synchronous fault to its exception and take it (or escalate).
    pub(crate) fn take_fault<B: Bus>(&mut self, bus: &mut B, fault: Fault, addr: u32) -> Event {
        let scs = bus.scs();
        let exc = match fault {
            Fault::Undefined => {
                scs.cfsr |= CFSR_UNDEFINSTR;
                EXC_USAGEFAULT
            }
            Fault::InvState => {
                scs.cfsr |= CFSR_INVSTATE;
                EXC_USAGEFAULT
            }
            Fault::InvPc => {
                scs.cfsr |= CFSR_INVPC;
                EXC_USAGEFAULT
            }
            Fault::NoCp => {
                scs.cfsr |= CFSR_NOCP;
                EXC_USAGEFAULT
            }
            Fault::Unaligned(_) => {
                scs.cfsr |= CFSR_UNALIGNED;
                EXC_USAGEFAULT
            }
            Fault::DivByZero => {
                scs.cfsr |= CFSR_DIVBYZERO;
                EXC_USAGEFAULT
            }
            Fault::Bus(a) => {
                scs.cfsr |= CFSR_PRECISERR | CFSR_BFARVALID;
                scs.bfar = a;
                EXC_BUSFAULT
            }
            Fault::IBus(_) => {
                scs.cfsr |= CFSR_IBUSERR;
                EXC_BUSFAULT
            }
        };
        let prio = self.execution_priority(scs);
        if scs.fault_enabled(exc) && scs.group_priority(exc) < prio {
            bus.add_cycles(12);
            return self.exception_entry(bus, exc, addr);
        }
        if prio <= -1 {
            return self.lockup(format!("{fault:?} at 0x{addr:08x} while executing at priority {prio}"));
        }
        self.escalate_to_hardfault(bus, addr)
    }

    pub(crate) fn escalate_to_hardfault<B: Bus>(&mut self, bus: &mut B, return_addr: u32) -> Event {
        let prio = self.execution_priority(bus.scs());
        if prio <= -1 {
            return self.lockup(format!("HardFault escalation at 0x{return_addr:08x} while already at priority {prio}"));
        }
        bus.scs().hfsr |= HFSR_FORCED;
        bus.add_cycles(12);
        self.exception_entry(bus, EXC_HARDFAULT, return_addr)
    }

    pub(crate) fn take_svc<B: Bus>(&mut self, bus: &mut B, return_addr: u32) -> Event {
        let scs = bus.scs();
        if scs.group_priority(EXC_SVCALL) < self.execution_priority(scs) {
            self.exception_entry(bus, EXC_SVCALL, return_addr)
        } else {
            self.escalate_to_hardfault(bus, return_addr)
        }
    }
}
