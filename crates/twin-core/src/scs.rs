//! System Control Space (0xE000_0000 private peripheral bus): NVIC, SCB,
//! SysTick, DWT cycle counter, ITM stimulus port and the (non-enforcing) MPU
//! register file.

use serde::Serialize;

/// Number of external interrupts on the STM32F407.
pub const NUM_IRQ: usize = 82;
/// Total exception numbers (16 system + IRQs).
pub const NUM_EXC: usize = 16 + NUM_IRQ;

pub const EXC_RESET: usize = 1;
pub const EXC_NMI: usize = 2;
pub const EXC_HARDFAULT: usize = 3;
pub const EXC_MEMMANAGE: usize = 4;
pub const EXC_BUSFAULT: usize = 5;
pub const EXC_USAGEFAULT: usize = 6;
pub const EXC_SVCALL: usize = 11;
pub const EXC_DEBUGMON: usize = 12;
pub const EXC_PENDSV: usize = 14;
pub const EXC_SYSTICK: usize = 15;

// CFSR bits
pub const CFSR_IACCVIOL: u32 = 1 << 0;
pub const CFSR_MUNSTKERR: u32 = 1 << 3;
pub const CFSR_MSTKERR: u32 = 1 << 4;
pub const CFSR_IBUSERR: u32 = 1 << 8;
pub const CFSR_PRECISERR: u32 = 1 << 9;
pub const CFSR_UNSTKERR: u32 = 1 << 11;
pub const CFSR_STKERR: u32 = 1 << 12;
pub const CFSR_BFARVALID: u32 = 1 << 15;
pub const CFSR_UNDEFINSTR: u32 = 1 << 16;
pub const CFSR_INVSTATE: u32 = 1 << 17;
pub const CFSR_INVPC: u32 = 1 << 18;
pub const CFSR_NOCP: u32 = 1 << 19;
pub const CFSR_UNALIGNED: u32 = 1 << 24;
pub const CFSR_DIVBYZERO: u32 = 1 << 25;
pub const HFSR_VECTTBL: u32 = 1 << 1;
pub const HFSR_FORCED: u32 = 1 << 30;
pub const HFSR_DEBUGEVT: u32 = 1 << 31;

/// Number of implemented priority bits (STM32F4: 4, i.e. the upper nibble).
const PRIO_MASK: u8 = 0xF0;

#[derive(Clone, Debug, Default, Serialize)]
pub struct SysTick {
    pub ctrl: u32,
    pub load: u32,
    /// Counter value at `sync_cycle`.
    val0: u32,
    sync_cycle: u64,
    countflag: bool,
    /// Cycle of the next counter wrap, if the counter is running.
    next_wrap: Option<u64>,
}

impl SysTick {
    fn enabled(&self) -> bool {
        self.ctrl & 1 != 0
    }

    fn divider(&self) -> u64 {
        if self.ctrl & 4 != 0 { 1 } else { 8 }
    }

    fn ticks_since_sync(&self, now: u64) -> u64 {
        (now.saturating_sub(self.sync_cycle)) / self.divider()
    }

    fn first_zero(&self) -> u64 {
        if self.val0 > 0 { self.val0 as u64 } else { self.load as u64 + 1 }
    }

    fn value_at(&self, now: u64) -> u32 {
        if !self.enabled() {
            return self.val0;
        }
        let k = self.ticks_since_sync(now);
        let first = self.first_zero();
        if k < first {
            if self.val0 > 0 {
                self.val0 - k as u32
            } else if k == 0 {
                0
            } else {
                self.load - (k as u32 - 1)
            }
        } else if self.load == 0 {
            0
        } else {
            let m = (k - first) % (self.load as u64 + 1);
            if m == 0 { 0 } else { self.load - (m as u32 - 1) }
        }
    }

    fn resync(&mut self, now: u64) {
        self.val0 = self.value_at(now);
        self.sync_cycle = now;
        self.schedule();
    }

    fn schedule(&mut self) {
        self.next_wrap = if self.enabled() && !(self.load == 0 && self.val0 == 0) {
            Some(self.sync_cycle + self.first_zero() * self.divider())
        } else {
            None
        };
    }

    /// Process counter wraps up to `now`. Returns the number of wraps.
    fn advance(&mut self, now: u64) -> u32 {
        let mut wraps = 0;
        while let Some(t) = self.next_wrap {
            if t > now {
                break;
            }
            wraps += 1;
            self.countflag = true;
            // Re-anchor at the wrap point with VAL=0; the next zero is LOAD+1 ticks later.
            self.val0 = 0;
            self.sync_cycle = t;
            self.schedule();
            if self.load == 0 {
                break;
            }
        }
        wraps
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Scs {
    pub pending: u128,
    pub active: u128,
    /// NVIC enable bits, indexed by exception number (bits 16..).
    pub enabled: u128,
    #[serde(skip)]
    pub prio: [u8; NUM_EXC],
    pub vtor: u32,
    pub prigroup: u32,
    pub scr: u32,
    pub ccr: u32,
    pub shcsr: u32,
    pub cfsr: u32,
    pub hfsr: u32,
    pub dfsr: u32,
    pub mmfar: u32,
    pub bfar: u32,
    pub cpacr: u32,
    pub systick: SysTick,
    pub dwt_ctrl: u32,
    cyccnt_base: u32,
    cyccnt_sync: u64,
    pub demcr: u32,
    pub itm_ter: u32,
    pub itm_tcr: u32,
    #[serde(skip)]
    pub mpu: [u32; 4],
    #[serde(skip)]
    pub mpu_regions: [(u32, u32); 8],
    /// Set by AIRCR.SYSRESETREQ; consumed by the machine.
    pub reset_request: bool,
    /// Bytes written to ITM stimulus port 0 (SWO console).
    #[serde(skip)]
    pub itm_out: Vec<u8>,
    /// Per-exception entry counters (diagnostics / UI).
    #[serde(skip)]
    pub entry_count: Vec<u64>,
}

impl Default for Scs {
    fn default() -> Self {
        Self::new()
    }
}

impl Scs {
    pub fn new() -> Self {
        Scs {
            pending: 0,
            active: 0,
            enabled: 0,
            prio: [0; NUM_EXC],
            vtor: 0,
            prigroup: 0,
            scr: 0,
            ccr: 0x200, // STKALIGN
            shcsr: 0,
            cfsr: 0,
            hfsr: 0,
            dfsr: 0,
            mmfar: 0,
            bfar: 0,
            cpacr: 0,
            systick: SysTick::default(),
            dwt_ctrl: 0x4000_0000,
            cyccnt_base: 0,
            cyccnt_sync: 0,
            demcr: 0,
            itm_ter: 0,
            itm_tcr: 0,
            mpu: [0; 4],
            mpu_regions: [(0, 0); 8],
            reset_request: false,
            itm_out: Vec::new(),
            entry_count: vec![0; NUM_EXC],
        }
    }

    pub fn reset(&mut self) {
        let counts = std::mem::take(&mut self.entry_count);
        *self = Scs::new();
        self.entry_count = counts;
    }

    pub fn set_pending(&mut self, exc: usize) {
        self.pending |= 1u128 << exc;
    }

    pub fn clear_pending(&mut self, exc: usize) {
        self.pending &= !(1u128 << exc);
    }

    pub fn is_pending(&self, exc: usize) -> bool {
        self.pending & (1u128 << exc) != 0
    }

    pub fn is_active(&self, exc: usize) -> bool {
        self.active & (1u128 << exc) != 0
    }

    /// Pend an external interrupt line (IRQn).
    pub fn pend_irq(&mut self, irq: usize) {
        self.set_pending(16 + irq);
    }

    pub fn irq_enabled(&self, irq: usize) -> bool {
        self.enabled & (1u128 << (16 + irq)) != 0
    }

    /// Whether a fault handler is enabled via SHCSR (faults escalate otherwise).
    pub fn fault_enabled(&self, exc: usize) -> bool {
        match exc {
            EXC_MEMMANAGE => self.shcsr & (1 << 16) != 0,
            EXC_BUSFAULT => self.shcsr & (1 << 17) != 0,
            EXC_USAGEFAULT => self.shcsr & (1 << 18) != 0,
            _ => true,
        }
    }

    /// Full (group+sub) priority of an exception, negative for fixed priorities.
    pub fn priority(&self, exc: usize) -> i32 {
        match exc {
            EXC_RESET => -3,
            EXC_NMI => -2,
            EXC_HARDFAULT => -1,
            _ => self.prio[exc] as i32,
        }
    }

    /// Group priority (subpriority bits masked off according to PRIGROUP).
    pub fn group_priority(&self, exc: usize) -> i32 {
        let p = self.priority(exc);
        if p < 0 { p } else { self.group_of(p as u8) }
    }

    pub fn group_of(&self, prio: u8) -> i32 {
        let sub_bits = self.prigroup + 1;
        let mask: u32 = if sub_bits >= 8 { 0 } else { 0xFFu32 << sub_bits };
        (prio as u32 & mask) as i32
    }

    /// Whether an exception participates in arbitration (enabled for IRQs).
    fn can_pend_fire(&self, exc: usize) -> bool {
        if exc >= 16 {
            self.enabled & (1u128 << exc) != 0
        } else {
            true
        }
    }

    /// Highest-priority pending exception that is enabled.
    pub fn highest_pending(&self) -> Option<usize> {
        let mut best: Option<(i32, i32, usize)> = None;
        let mut bitsleft = self.pending;
        while bitsleft != 0 {
            let exc = bitsleft.trailing_zeros() as usize;
            bitsleft &= bitsleft - 1;
            if !self.can_pend_fire(exc) {
                continue;
            }
            let key = (self.group_priority(exc), self.priority(exc), exc);
            if best.is_none_or(|b| (key.0, key.1, key.2) < b) {
                best = Some(key);
            }
        }
        best.map(|b| b.2)
    }

    /// Lowest group priority among active exceptions (256 when none).
    pub fn active_priority(&self) -> i32 {
        let mut prio = 256;
        let mut bitsleft = self.active;
        while bitsleft != 0 {
            let exc = bitsleft.trailing_zeros() as usize;
            bitsleft &= bitsleft - 1;
            prio = prio.min(self.group_priority(exc));
        }
        prio
    }

    pub fn active_count(&self) -> u32 {
        self.active.count_ones()
    }

    // ---- time-dependent units ----

    pub fn next_event(&self) -> Option<u64> {
        self.systick.next_wrap
    }

    pub fn advance(&mut self, now: u64) {
        if self.systick.advance(now) > 0 && self.systick.ctrl & 2 != 0 {
            self.set_pending(EXC_SYSTICK);
        }
    }

    fn cyccnt(&self, now: u64) -> u32 {
        if self.dwt_ctrl & 1 != 0 {
            self.cyccnt_base.wrapping_add((now - self.cyccnt_sync) as u32)
        } else {
            self.cyccnt_base
        }
    }

    // ---- MMIO ----

    /// Read a 32-bit word from the PPB. `None` means the address is unmapped.
    pub fn read(&mut self, addr: u32, now: u64, cur_exc: u32) -> Option<u32> {
        let v = match addr {
            0xE000_0000..=0xE000_007C => 1, // ITM stimulus ports: FIFO always ready
            0xE000_0E00 => self.itm_ter,
            0xE000_0E80 => self.itm_tcr,
            0xE000_1000 => self.dwt_ctrl,
            0xE000_1004 => self.cyccnt(now),
            0xE000_1008..=0xE000_1FFF => 0,
            0xE000_E004 => ((NUM_IRQ as u32).div_ceil(32)) - 1,
            0xE000_E008 => 0,
            0xE000_E010 => {
                let flag = self.systick.countflag;
                self.systick.countflag = false;
                self.systick.ctrl | ((flag as u32) << 16)
            }
            0xE000_E014 => self.systick.load,
            0xE000_E018 => self.systick.value_at(now),
            0xE000_E01C => 0x4000_0000 | 20999, // NOREF, TENMS for 21 MHz (168/8)
            0xE000_E100..=0xE000_E11C => self.bank_bits(self.enabled, addr - 0xE000_E100),
            0xE000_E180..=0xE000_E19C => self.bank_bits(self.enabled, addr - 0xE000_E180),
            0xE000_E200..=0xE000_E21C => self.bank_bits(self.pending, addr - 0xE000_E200),
            0xE000_E280..=0xE000_E29C => self.bank_bits(self.pending, addr - 0xE000_E280),
            0xE000_E300..=0xE000_E31C => self.bank_bits(self.active, addr - 0xE000_E300),
            0xE000_E400..=0xE000_E5EC => {
                let base = 16 + (addr - 0xE000_E400) as usize;
                self.prio_word(base)
            }
            0xE000_ED00 => 0x410F_C241,
            0xE000_ED04 => self.icsr(cur_exc),
            0xE000_ED08 => self.vtor,
            0xE000_ED0C => 0xFA05_0000 | (self.prigroup << 8),
            0xE000_ED10 => self.scr,
            0xE000_ED14 => self.ccr,
            0xE000_ED18 => self.prio_word(4),
            0xE000_ED1C => self.prio_word(8),
            0xE000_ED20 => self.prio_word(12),
            0xE000_ED24 => self.shcsr_read(),
            0xE000_ED28 => self.cfsr,
            0xE000_ED2C => self.hfsr,
            0xE000_ED30 => self.dfsr,
            0xE000_ED34 => self.mmfar,
            0xE000_ED38 => self.bfar,
            0xE000_ED3C => 0,
            0xE000_ED40..=0xE000_ED7C => 0, // CPUID feature registers (not modelled)
            0xE000_ED88 => self.cpacr,
            0xE000_ED90 => 0x0000_0800, // MPU_TYPE: 8 data regions
            0xE000_ED94 => self.mpu[0],
            0xE000_ED98 => self.mpu[1],
            0xE000_ED9C => self.mpu_regions[(self.mpu[1] & 7) as usize].0,
            0xE000_EDA0 => self.mpu_regions[(self.mpu[1] & 7) as usize].1,
            0xE000_EDF0 => 0, // DHCSR: no debugger halt state exposed to firmware
            0xE000_EDFC => self.demcr,
            0xE000_EF34 | 0xE000_EF38 | 0xE000_EF3C => 0, // FPCCR/FPCAR/FPDSCR
            _ => return None,
        };
        Some(v)
    }

    /// Write a value of `size` bytes to the PPB. Returns false when unmapped.
    pub fn write(&mut self, addr: u32, value: u32, size: u32, now: u64) -> bool {
        // Byte-accessible priority registers.
        if (0xE000_E400..=0xE000_E5EF).contains(&addr) || (0xE000_ED18..=0xE000_ED23).contains(&addr) {
            let base = if addr >= 0xE000_ED18 { 4 + (addr - 0xE000_ED18) as usize } else { 16 + (addr - 0xE000_E400) as usize };
            for i in 0..size as usize {
                let exc = base + i;
                if exc < NUM_EXC && exc >= 4 {
                    self.prio[exc] = ((value >> (8 * i)) as u8) & PRIO_MASK;
                }
            }
            return true;
        }
        match addr & !3 {
            0xE000_0000..=0xE000_007C => {
                let port = (addr - 0xE000_0000) / 4;
                if self.itm_tcr & 1 != 0 && self.itm_ter & (1 << port) != 0 && port == 0 {
                    for i in 0..size {
                        self.itm_out.push((value >> (8 * i)) as u8);
                    }
                }
            }
            0xE000_0E00 => self.itm_ter = value,
            0xE000_0E80 => self.itm_tcr = value,
            0xE000_0FB0 => {} // ITM lock access
            0xE000_1000 => {
                let c = self.cyccnt(now);
                self.cyccnt_base = c;
                self.cyccnt_sync = now;
                self.dwt_ctrl = (self.dwt_ctrl & 0xF000_0000) | (value & 0x0FFF_FFFF);
            }
            0xE000_1004 => {
                self.cyccnt_base = value;
                self.cyccnt_sync = now;
            }
            0xE000_1008..=0xE000_1FFF => {}
            0xE000_E008 => {}
            0xE000_E010 => {
                self.systick.resync(now);
                self.systick.ctrl = value & 0x7;
                self.systick.sync_cycle = now;
                self.systick.schedule();
            }
            0xE000_E014 => {
                self.systick.resync(now);
                self.systick.load = value & 0x00FF_FFFF;
                self.systick.schedule();
            }
            0xE000_E018 => {
                self.systick.val0 = 0;
                self.systick.sync_cycle = now;
                self.systick.countflag = false;
                self.systick.schedule();
            }
            0xE000_E100..=0xE000_E11C => self.enabled |= bank_mask(value, addr - 0xE000_E100),
            0xE000_E180..=0xE000_E19C => self.enabled &= !bank_mask(value, addr - 0xE000_E180),
            0xE000_E200..=0xE000_E21C => self.pending |= bank_mask(value, addr - 0xE000_E200),
            0xE000_E280..=0xE000_E29C => self.pending &= !bank_mask(value, addr - 0xE000_E280),
            0xE000_EF00 => {
                let irq = (value & 0x1FF) as usize;
                if irq < NUM_IRQ {
                    self.pend_irq(irq);
                }
            }
            0xE000_ED04 => {
                if value & (1 << 31) != 0 {
                    self.set_pending(EXC_NMI);
                }
                if value & (1 << 28) != 0 {
                    self.set_pending(EXC_PENDSV);
                }
                if value & (1 << 27) != 0 {
                    self.clear_pending(EXC_PENDSV);
                }
                if value & (1 << 26) != 0 {
                    self.set_pending(EXC_SYSTICK);
                }
                if value & (1 << 25) != 0 {
                    self.clear_pending(EXC_SYSTICK);
                }
            }
            0xE000_ED08 => self.vtor = value & 0xFFFF_FF80,
            0xE000_ED0C => {
                if value >> 16 == 0x05FA {
                    self.prigroup = (value >> 8) & 7;
                    if value & 4 != 0 {
                        self.reset_request = true;
                    }
                }
            }
            0xE000_ED10 => self.scr = value & 0x16,
            0xE000_ED14 => self.ccr = (value & 0x31B) | 0x200,
            0xE000_ED24 => self.shcsr = value & 0x0007_FD8B,
            0xE000_ED28 => self.cfsr &= !value,
            0xE000_ED2C => self.hfsr &= !value,
            0xE000_ED30 => self.dfsr &= !value,
            0xE000_ED34 => self.mmfar = value,
            0xE000_ED38 => self.bfar = value,
            0xE000_ED88 => self.cpacr = value & 0x00F0_0000,
            0xE000_ED94 => self.mpu[0] = value & 7,
            0xE000_ED98 => self.mpu[1] = value & 0xFF,
            0xE000_ED9C => {
                let region = if value & 0x10 != 0 { value & 7 } else { self.mpu[1] & 7 };
                self.mpu[1] = region;
                self.mpu_regions[region as usize].0 = value & !0x1F;
            }
            0xE000_EDA0 => self.mpu_regions[(self.mpu[1] & 7) as usize].1 = value,
            0xE000_EDF0..=0xE000_EDF8 => {}
            0xE000_EDFC => self.demcr = value & 0x010F_07F1,
            0xE000_EF34..=0xE000_EF3C => {}
            _ => return false,
        }
        true
    }

    fn bank_bits(&self, set: u128, off: u32) -> u32 {
        let shift = 16 + 32 * (off / 4) as usize;
        if shift >= 128 { 0 } else { (set >> shift) as u32 }
    }

    fn prio_word(&self, base: usize) -> u32 {
        (0..4).fold(0, |acc, i| {
            let p = if base + i < NUM_EXC { self.prio[base + i] as u32 } else { 0 };
            acc | (p << (8 * i))
        })
    }

    fn icsr(&self, cur_exc: u32) -> u32 {
        let mut v = cur_exc & 0x1FF;
        if let Some(p) = self.highest_pending() {
            v |= (p as u32) << 12;
        }
        if self.pending >> 16 != 0 {
            v |= 1 << 22;
        }
        if self.active_count() <= 1 {
            v |= 1 << 11; // RETTOBASE
        }
        if self.is_pending(EXC_NMI) {
            v |= 1 << 31;
        }
        if self.is_pending(EXC_PENDSV) {
            v |= 1 << 28;
        }
        if self.is_pending(EXC_SYSTICK) {
            v |= 1 << 26;
        }
        v
    }

    fn shcsr_read(&self) -> u32 {
        let mut v = self.shcsr & 0x0007_0000;
        let bitmap = [
            (EXC_MEMMANAGE, 0, true),
            (EXC_BUSFAULT, 1, true),
            (EXC_USAGEFAULT, 3, true),
            (EXC_SVCALL, 7, true),
            (EXC_DEBUGMON, 8, true),
            (EXC_PENDSV, 10, true),
            (EXC_SYSTICK, 11, true),
            (EXC_USAGEFAULT, 12, false),
            (EXC_MEMMANAGE, 13, false),
            (EXC_BUSFAULT, 14, false),
            (EXC_SVCALL, 15, false),
        ];
        for (exc, b, active) in bitmap {
            let set = if active { self.is_active(exc) } else { self.is_pending(exc) };
            if set {
                v |= 1 << b;
            }
        }
        v
    }
}

fn bank_mask(value: u32, off: u32) -> u128 {
    let shift = 16 + 32 * (off / 4) as usize;
    if shift >= 128 {
        return 0;
    }
    let mut m = (value as u128) << shift;
    // Mask off non-existent IRQs.
    m &= (1u128 << NUM_EXC) - 1;
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn systick_wraps_and_pends() {
        let mut s = Scs::new();
        s.write(0xE000_E014, 99, 4, 0); // LOAD = 99 → period 100 cycles
        s.write(0xE000_E018, 0, 4, 0);
        s.write(0xE000_E010, 0b111, 4, 0);
        // VAL=0 at enable: first reload tick then 99 decrements → zero at 100.
        assert_eq!(s.next_event(), Some(100));
        assert_eq!(s.read(0xE000_E018, 1, 0), Some(99));
        assert_eq!(s.read(0xE000_E018, 50, 0), Some(50));
        s.advance(100);
        assert!(s.is_pending(EXC_SYSTICK));
        assert_eq!(s.next_event(), Some(200));
        s.advance(1000);
        assert_eq!(s.next_event(), Some(1100));
        assert_eq!(s.read(0xE000_E018, 1050, 0), Some(50));
        // COUNTFLAG clears on read.
        assert_eq!(s.read(0xE000_E010, 1050, 0).unwrap() >> 16, 1);
        assert_eq!(s.read(0xE000_E010, 1050, 0).unwrap() >> 16, 0);
    }

    #[test]
    fn nvic_priority_arbitration() {
        let mut s = Scs::new();
        s.write(0xE000_E100, (1 << 6) | (1 << 7), 4, 0); // enable IRQ6, IRQ7
        s.write(0xE000_E400 + 6, 0x40, 1, 0);
        s.write(0xE000_E400 + 7, 0x20, 1, 0);
        s.pend_irq(6);
        s.pend_irq(7);
        s.pend_irq(9); // not enabled
        assert_eq!(s.highest_pending(), Some(16 + 7));
        assert_eq!(s.read(0xE000_E200, 0, 0), Some((1 << 6) | (1 << 7) | (1 << 9)));
        // Priority bits below the implemented nibble read as zero.
        s.write(0xE000_E400 + 8, 0xFF, 1, 0);
        assert_eq!(s.prio[16 + 8], 0xF0);
    }

    #[test]
    fn prigroup_masks_subpriority() {
        let mut s = Scs::new();
        s.write(0xE000_ED0C, 0x05FA_0500, 4, 0); // PRIGROUP=5 → 2 group bits [7:6]
        assert_eq!(s.group_of(0x70), 0x40);
        assert_eq!(s.read(0xE000_ED0C, 0, 0), Some(0xFA05_0500));
    }
}
