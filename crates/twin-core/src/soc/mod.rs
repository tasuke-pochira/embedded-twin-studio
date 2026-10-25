//! The STM32F407 system-on-chip: memories, bus decode, peripherals and the
//! glue between them.

mod glue;
pub mod map;

use crate::board::BoardConfig;
use crate::cpu::instr::MemSize;
use crate::cpu::{Bus, BusError};
use crate::devices::Devices;
use crate::elf::FirmwareImage;
use crate::periph::adc::Adc;
use crate::periph::gpio::Gpio;
use crate::periph::i2c::I2c;
use crate::periph::misc::*;
use crate::periph::rcc::{Clocks, Rcc, ResetCause};
use crate::periph::spi::Spi;
use crate::periph::timer::Timer;
use crate::periph::usart::Usart;
use crate::rng::Rng;
use crate::scs::Scs;
use crate::trace::{Severity, TimeBase, Trace};
use map::*;
use std::collections::BTreeMap;

pub const SRAM_BASE: u32 = 0x2000_0000;
pub const SRAM_SIZE: usize = 128 * 1024;
pub const CCM_BASE: u32 = 0x1000_0000;
pub const CCM_SIZE: usize = 64 * 1024;
pub const BKPSRAM_BASE: u32 = 0x4002_4000;
pub const BKPSRAM_SIZE: usize = 4 * 1024;
const SYSMEM_BASE: u32 = 0x1FFF_0000;
const SYSMEM_SIZE: usize = 0x7A30;

/// Per-USART line impairments applied between the pin and the far end.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LineFault {
    pub drop_prob: f64,
    pub bitflip_prob: f64,
}

#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct SocStats {
    pub sleep_cycles: u64,
    pub deep_sleep_cycles: u64,
    pub mmio_reads: u64,
    pub mmio_writes: u64,
}

pub struct Soc {
    pub flash: Vec<u8>,
    pub sram: Vec<u8>,
    pub ccm: Vec<u8>,
    pub bkpsram: Vec<u8>,
    sysmem: Vec<u8>,
    pub scs: Scs,
    pub rcc: Rcc,
    pub flash_if: FlashIf,
    pub pwr: Pwr,
    pub crc: Crc,
    pub gpio: Vec<Gpio>,
    pub exti: Exti,
    pub syscfg: Syscfg,
    /// TIM1..TIM7 at index 0..6.
    pub tim: Vec<Timer>,
    /// USART1, USART2, USART3, USART6.
    pub usart: Vec<Usart>,
    pub spi: Vec<Spi>,
    pub i2c: Vec<I2c>,
    pub adc: Adc,
    pub iwdg: Iwdg,
    pub devices: Devices,
    pub clocks: Clocks,
    pub time: TimeBase,
    pub now: u64,
    pub trace: Trace,
    pub code_generation: u64,
    schedule_dirty: bool,
    next_ev_cache: u64,
    pub irq_dirty: bool,
    pub reset_request: Option<ResetCause>,
    /// Supply voltage (VDD = VDDA on this board).
    pub vdd: f64,
    pub die_temp_c: f64,
    pub vbat: f64,
    pub adc_noise_lsb: f64,
    pub rng: Rng,
    pub line_faults: [LineFault; 4],
    pub stats: SocStats,
    pub unmodeled_hits: BTreeMap<String, u64>,
    pub hse_nominal_hz: u64,
    pub hse_ppm: f64,
    /// (timer index, channel, port, pin) for timer outputs routed to pins.
    timer_routes: Vec<(usize, usize, u8, u8)>,
    /// Device addressed on each I2C bus during the current transaction.
    i2c_active: [Option<usize>; 3],
    pub board: BoardConfig,
}

impl Soc {
    pub fn new(board: &BoardConfig, seed: u64) -> Soc {
        let mut sysmem = vec![0xFFu8; SYSMEM_SIZE];
        // 96-bit unique device ID at 0x1FFF7A10 and flash size (KiB) at 0x1FFF7A22.
        let uid: [u8; 12] = [0x32, 0x00, 0x3A, 0x00, 0x0F, 0x47, 0x30, 0x34, 0x39, 0x31, 0x35, 0x37];
        sysmem[0x7A10..0x7A1C].copy_from_slice(&uid);
        sysmem[0x7A22..0x7A24].copy_from_slice(&1024u16.to_le_bytes());
        let mut soc = Soc {
            flash: vec![0xFF; FLASH_SIZE as usize],
            sram: vec![0; SRAM_SIZE],
            ccm: vec![0; CCM_SIZE],
            bkpsram: vec![0; BKPSRAM_SIZE],
            sysmem,
            scs: Scs::new(),
            rcc: Rcc::new(board.board.hse_hz),
            flash_if: FlashIf::default(),
            pwr: Pwr::default(),
            crc: Crc::default(),
            gpio: (0..9).map(Gpio::new).collect(),
            exti: Exti::default(),
            syscfg: Syscfg::default(),
            tim: (1..=7).map(Timer::new).collect(),
            usart: USART_NUMS.iter().map(|&n| Usart::new(n)).collect(),
            spi: (1..=3).map(Spi::new).collect(),
            i2c: (1..=3).map(I2c::new).collect(),
            adc: Adc::default(),
            iwdg: Iwdg::with_lsi(board.board.lsi_hz),
            devices: board.build_devices(),
            clocks: Clocks::reset(),
            time: TimeBase::new(crate::periph::rcc::HSI_HZ),
            now: 0,
            trace: Trace::new(),
            code_generation: 0,
            schedule_dirty: true,
            next_ev_cache: 0,
            irq_dirty: true,
            reset_request: None,
            vdd: board.board.vdd,
            die_temp_c: 25.0,
            vbat: 3.0,
            adc_noise_lsb: 1.0,
            rng: Rng::new(seed),
            line_faults: [LineFault::default(); 4],
            stats: SocStats::default(),
            unmodeled_hits: BTreeMap::new(),
            hse_nominal_hz: board.board.hse_hz,
            hse_ppm: 0.0,
            timer_routes: Vec::new(),
            i2c_active: [None; 3],
            board: board.clone(),
        };
        for ((port, pin), up) in board.external_pulls() {
            soc.gpio[port as usize].ext_pull[pin as usize] = Some(up);
        }
        soc.power_on_sram();
        soc.apply_board_inputs();
        soc.apply_clocks();
        for g in soc.gpio.iter_mut() {
            g.resolve();
        }
        soc
    }

    /// SRAM content is undefined after power-up; fill it with seeded noise so
    /// firmware reading uninitialised memory behaves deterministically wrong.
    fn power_on_sram(&mut self) {
        for chunk in self.sram.chunks_mut(8).chain(self.ccm.chunks_mut(8)) {
            let v = self.rng.next_u64().to_le_bytes();
            chunk.copy_from_slice(&v[..chunk.len()]);
        }
    }

    /// System reset of all peripherals (memories are retained unless power-on/brownout).
    pub fn reset(&mut self, cause: ResetCause) {
        self.scs.reset();
        self.rcc.reset(cause);
        self.flash_if = FlashIf::default();
        self.pwr = Pwr::default();
        self.crc = Crc::default();
        for g in self.gpio.iter_mut() {
            g.reset();
        }
        self.exti = Exti::default();
        self.syscfg = Syscfg::default();
        for t in self.tim.iter_mut() {
            t.reset();
        }
        for u in self.usart.iter_mut() {
            u.reset();
        }
        for s in self.spi.iter_mut() {
            s.reset();
        }
        for i in self.i2c.iter_mut() {
            i.reset();
        }
        self.adc.reset();
        self.i2c_active = [None; 3];
        self.iwdg = Iwdg::with_lsi(self.iwdg.lsi_hz);
        for slot in self.devices.spi.iter_mut() {
            slot.selected = false;
            slot.dev.select(false);
        }
        if matches!(cause, ResetCause::PowerOn | ResetCause::Brownout) {
            self.power_on_sram();
            self.bkpsram.iter_mut().for_each(|b| *b = 0);
        }
        self.reset_request = None;
        self.apply_clocks();
        self.route_af_outputs();
        let now = self.now;
        for port in 0..9u8 {
            let changed = self.gpio[port as usize].resolve();
            self.on_pin_changes(port, changed, now);
        }
        self.mark_dirty();
    }

    pub fn load_image(&mut self, img: &FirmwareImage) -> Result<(), String> {
        for seg in &img.segments {
            let (mem, off): (&mut Vec<u8>, usize) = match seg.addr {
                a if (0x0800_0000..0x0810_0000).contains(&a) => (&mut self.flash, (a - 0x0800_0000) as usize),
                a if a < 0x0010_0000 => (&mut self.flash, a as usize),
                a if (SRAM_BASE..SRAM_BASE + SRAM_SIZE as u32).contains(&a) => (&mut self.sram, (a - SRAM_BASE) as usize),
                a if (CCM_BASE..CCM_BASE + CCM_SIZE as u32).contains(&a) => (&mut self.ccm, (a - CCM_BASE) as usize),
                a => return Err(format!("segment at 0x{a:08x} is outside flash/SRAM/CCM")),
            };
            if off + seg.data.len() > mem.len() {
                return Err(format!("segment at 0x{:08x} ({} bytes) overflows its memory", seg.addr, seg.data.len()));
            }
            mem[off..off + seg.data.len()].copy_from_slice(&seg.data);
        }
        self.code_generation += 1;
        Ok(())
    }

    pub fn mark_dirty(&mut self) {
        self.schedule_dirty = true;
        self.irq_dirty = true;
    }

    pub fn now_ps(&self) -> u64 {
        self.time.ps_at(self.now)
    }

    fn diag(&mut self, sev: Severity, source: &str, msg: impl Into<String>) {
        let t = self.time.ps_at(self.now);
        self.trace.diag(t, sev, source, msg);
    }

    // ------------------------------------------------------------ memory

    #[inline]
    fn mem_slice(&self, addr: u32) -> Option<(&[u8], usize)> {
        match addr >> 24 {
            0x00 if addr < 0x0010_0000 => Some((&self.flash, addr as usize)),
            0x08 if addr < 0x0810_0000 => Some((&self.flash, (addr - 0x0800_0000) as usize)),
            0x20 if addr < SRAM_BASE + SRAM_SIZE as u32 => Some((&self.sram, (addr - SRAM_BASE) as usize)),
            0x10 if addr < CCM_BASE + CCM_SIZE as u32 => Some((&self.ccm, (addr - CCM_BASE) as usize)),
            0x1F if addr >= SYSMEM_BASE && addr < SYSMEM_BASE + SYSMEM_SIZE as u32 => {
                Some((&self.sysmem, (addr - SYSMEM_BASE) as usize))
            }
            0x40 if (BKPSRAM_BASE..BKPSRAM_BASE + BKPSRAM_SIZE as u32).contains(&addr) => {
                Some((&self.bkpsram, (addr - BKPSRAM_BASE) as usize))
            }
            _ => None,
        }
    }

    #[inline]
    fn mem_read(&self, addr: u32, n: usize) -> Option<u32> {
        let (mem, off) = self.mem_slice(addr)?;
        let bytes = mem.get(off..off + n)?;
        Some(match n {
            1 => bytes[0] as u32,
            2 => u16::from_le_bytes([bytes[0], bytes[1]]) as u32,
            _ => u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
        })
    }

    /// Debugger/UI memory read without side effects (peripherals peeked).
    pub fn peek(&mut self, addr: u32, size: MemSize) -> Option<u32> {
        let n = size.bytes() as usize;
        if let Some(v) = self.mem_read(addr, n) {
            return Some(v);
        }
        let word = match addr {
            0x4000_0000..=0x5FFF_FFFF => self.periph_read(addr & !3, false).ok()?,
            0xE000_0000..=0xE00F_FFFF => {
                let now = self.now;
                let saved = self.scs.systick.clone();
                let v = self.scs.read(addr & !3, now, 0);
                self.scs.systick = saved; // COUNTFLAG must not clear on a debugger read
                v?
            }
            _ => return None,
        };
        Some((word >> (8 * (addr & 3))) & size_mask(size))
    }

    /// Debugger memory write (flash writable directly, peripherals via the bus).
    pub fn poke(&mut self, addr: u32, size: MemSize, value: u32) -> bool {
        let n = size.bytes() as usize;
        let target: Option<(&mut Vec<u8>, usize)> = match addr >> 24 {
            0x00 if addr < 0x0010_0000 => Some((&mut self.flash, addr as usize)),
            0x08 if addr < 0x0810_0000 => Some((&mut self.flash, (addr - 0x0800_0000) as usize)),
            0x20 if addr < SRAM_BASE + SRAM_SIZE as u32 => Some((&mut self.sram, (addr - SRAM_BASE) as usize)),
            0x10 if addr < CCM_BASE + CCM_SIZE as u32 => Some((&mut self.ccm, (addr - CCM_BASE) as usize)),
            _ => None,
        };
        if let Some((mem, off)) = target {
            if off + n > mem.len() {
                return false;
            }
            for i in 0..n {
                mem[off + i] = (value >> (8 * i)) as u8;
            }
            self.code_generation += 1;
            return true;
        }
        self.write(addr, size, value).is_ok()
    }

    fn flash_write(&mut self, off: usize, size: MemSize, value: u32) {
        if !self.flash_if.programming() {
            self.flash_if.sr |= 1 << 7; // PGSERR
            self.diag(Severity::Warning, "FLASH", "write to flash without FLASH_CR.PG set (PGSERR); data ignored");
            return;
        }
        if self.flash_if.busy_until.is_some() {
            self.flash_if.sr |= 1 << 7;
            return;
        }
        let n = size.bytes() as usize;
        for i in 0..n {
            if let Some(b) = self.flash.get_mut(off + i) {
                // Programming can only clear bits.
                *b &= (value >> (8 * i)) as u8;
            }
        }
        self.code_generation += 1;
        // ~16 µs per program operation (x8..x32 parallelism, RM0090 table 13).
        let cycles = self.time.cycles_for_ps(16_000_000);
        self.flash_if.busy_until = Some((None, self.now + cycles));
        self.mark_dirty();
    }

    // ------------------------------------------------------------ bit-band

    fn bitband_target(addr: u32) -> (u32, u32) {
        let (alias_base, region_base) = if addr >= 0x4200_0000 { (0x4200_0000, 0x4000_0000) } else { (0x2200_0000, 0x2000_0000) };
        let off = addr - alias_base;
        let byte = region_base + off / 32;
        let bit = (off / 4) % 8;
        (byte, bit)
    }
}

pub fn size_mask(size: MemSize) -> u32 {
    match size {
        MemSize::Byte => 0xFF,
        MemSize::Half => 0xFFFF,
        MemSize::Word => 0xFFFF_FFFF,
    }
}

impl Bus for Soc {
    #[inline]
    fn read(&mut self, addr: u32, size: MemSize) -> Result<u32, BusError> {
        if let Some(v) = self.mem_read(addr, size.bytes() as usize) {
            return Ok(v);
        }
        match addr {
            0x2200_0000..=0x23FF_FFFF | 0x4200_0000..=0x43FF_FFFF => {
                let (byte, bit) = Self::bitband_target(addr);
                let v = self.read(byte, MemSize::Byte)?;
                Ok((v >> bit) & 1)
            }
            0x4000_0000..=0x5FFF_FFFF | 0xA000_0000..=0xA000_0FFF => {
                let now = self.now;
                self.advance_all(now);
                self.stats.mmio_reads += 1;
                let word = self.periph_read(addr & !3, true)?;
                self.mark_dirty();
                Ok((word >> (8 * (addr & 3))) & size_mask(size))
            }
            0xE000_0000..=0xE00F_FFFF => {
                let now = self.now;
                self.advance_all(now);
                let word = self.scs.read(addr & !3, now, 0).ok_or(BusError { addr })?;
                self.mark_dirty();
                Ok((word >> (8 * (addr & 3))) & size_mask(size))
            }
            _ => Err(BusError { addr }),
        }
    }

    fn write(&mut self, addr: u32, size: MemSize, value: u32) -> Result<(), BusError> {
        let n = size.bytes() as usize;
        match addr >> 24 {
            0x20 if addr < SRAM_BASE + SRAM_SIZE as u32 => {
                let off = (addr - SRAM_BASE) as usize;
                let dst = self.sram.get_mut(off..off + n).ok_or(BusError { addr })?;
                dst.copy_from_slice(&value.to_le_bytes()[..n]);
                return Ok(());
            }
            0x10 if addr < CCM_BASE + CCM_SIZE as u32 => {
                let off = (addr - CCM_BASE) as usize;
                let dst = self.ccm.get_mut(off..off + n).ok_or(BusError { addr })?;
                dst.copy_from_slice(&value.to_le_bytes()[..n]);
                return Ok(());
            }
            0x40 if (BKPSRAM_BASE..BKPSRAM_BASE + BKPSRAM_SIZE as u32).contains(&addr) => {
                if !self.rcc.enabled(crate::periph::rcc::BusId::Ahb1, 18) {
                    self.diag(Severity::Warning, "BKPSRAM", "write to backup SRAM with BKPSRAMEN clear; ignored");
                    return Ok(());
                }
                let off = (addr - BKPSRAM_BASE) as usize;
                if let Some(dst) = self.bkpsram.get_mut(off..off + n) {
                    dst.copy_from_slice(&value.to_le_bytes()[..n]);
                }
                return Ok(());
            }
            0x08 if addr < 0x0810_0000 => {
                self.flash_write((addr - 0x0800_0000) as usize, size, value);
                return Ok(());
            }
            0x00 if addr < 0x0010_0000 => {
                self.flash_write(addr as usize, size, value);
                return Ok(());
            }
            _ => {}
        }
        match addr {
            0x2200_0000..=0x23FF_FFFF | 0x4200_0000..=0x43FF_FFFF => {
                let (byte, bit) = Self::bitband_target(addr);
                if byte >= 0x4000_0000 {
                    // Peripheral bit-band: read-modify-write of the containing word.
                    let word_addr = byte & !3;
                    let bitpos = (byte & 3) * 8 + bit;
                    let old = self.read(word_addr, MemSize::Word)?;
                    let new = if value & 1 != 0 { old | (1 << bitpos) } else { old & !(1 << bitpos) };
                    self.write(word_addr, MemSize::Word, new)
                } else {
                    let old = self.read(byte, MemSize::Byte)?;
                    let new = if value & 1 != 0 { old | (1 << bit) } else { old & !(1 << bit) };
                    self.write(byte, MemSize::Byte, new)
                }
            }
            0x4000_0000..=0x5FFF_FFFF | 0xA000_0000..=0xA000_0FFF => {
                let now = self.now;
                self.advance_all(now);
                self.stats.mmio_writes += 1;
                self.mmio_write(addr, size, value)?;
                self.mark_dirty();
                Ok(())
            }
            0xE000_0000..=0xE00F_FFFF => {
                let now = self.now;
                self.advance_all(now);
                let shifted = value << (8 * (addr & 3));
                let ok = if (0xE000_E400..=0xE000_E5EF).contains(&addr) || (0xE000_ED18..=0xE000_ED23).contains(&addr) {
                    self.scs.write(addr, value, size.bytes(), now)
                } else if size == MemSize::Word {
                    self.scs.write(addr, value, 4, now)
                } else {
                    let old = self.scs.read(addr & !3, now, 0).unwrap_or(0);
                    let mask = size_mask(size) << (8 * (addr & 3));
                    self.scs.write(addr & !3, (old & !mask) | (shifted & mask), 4, now)
                };
                self.mark_dirty();
                if ok { Ok(()) } else { Err(BusError { addr }) }
            }
            _ => Err(BusError { addr }),
        }
    }

    #[inline]
    fn fetch16(&mut self, addr: u32) -> Result<u16, BusError> {
        // Peripheral and system regions are execute-never.
        self.mem_read(addr, 2).map(|v| v as u16).ok_or(BusError { addr })
    }

    fn scs(&mut self) -> &mut Scs {
        &mut self.scs
    }

    fn code_generation(&self) -> u64 {
        self.code_generation
    }

    #[inline]
    fn now(&self) -> u64 {
        self.now
    }

    #[inline]
    fn add_cycles(&mut self, n: u64) {
        self.now += n;
    }
}
