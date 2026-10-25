//! USART (asynchronous mode) with frame-accurate timing (RM0090 §30).

use serde::Serialize;
use std::collections::VecDeque;

const SR_PE: u32 = 1 << 0;
const SR_FE: u32 = 1 << 1;
const SR_ORE: u32 = 1 << 3;
const SR_IDLE: u32 = 1 << 4;
const SR_RXNE: u32 = 1 << 5;
const SR_TC: u32 = 1 << 6;
const SR_TXE: u32 = 1 << 7;

const CR1_RE: u32 = 1 << 2;
const CR1_TE: u32 = 1 << 3;
const CR1_IDLEIE: u32 = 1 << 4;
const CR1_RXNEIE: u32 = 1 << 5;
const CR1_TCIE: u32 = 1 << 6;
const CR1_TXEIE: u32 = 1 << 7;
const CR1_PEIE: u32 = 1 << 8;
const CR1_M: u32 = 1 << 12;
const CR1_UE: u32 = 1 << 13;
const CR1_OVER8: u32 = 1 << 15;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct RxByte {
    pub data: u16,
    pub framing_error: bool,
}

/// A frame that finished shifting out of the transmitter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TxDone {
    pub cycle: u64,
    pub data: u16,
}

/// A received frame delivered (or lost) at the receiver.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RxDone {
    pub cycle: u64,
    pub byte: RxByte,
    pub overrun: bool,
    pub dropped: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Usart {
    pub num: u8,
    pub sr: u32,
    rdr: u16,
    tdr: Option<u16>,
    shift: Option<(u16, u64)>,
    pub brr: u32,
    pub cr1: u32,
    pub cr2: u32,
    pub cr3: u32,
    pub gtpr: u32,
    sr_read: bool,
    #[serde(skip)]
    pub rx_queue: VecDeque<RxByte>,
    rx_next: Option<u64>,
    idle_at: Option<u64>,
    /// Frame duration of the far-end transmitter, in HCLK cycles.
    pub ext_frame_cycles: u64,
    /// HCLK cycles per PCLK cycle.
    pub apb_div: u64,
    pub tx_count: u64,
    pub rx_count: u64,
}

impl Usart {
    pub fn new(num: u8) -> Self {
        Usart {
            num,
            sr: SR_TXE | SR_TC,
            rdr: 0,
            tdr: None,
            shift: None,
            brr: 0,
            cr1: 0,
            cr2: 0,
            cr3: 0,
            gtpr: 0,
            sr_read: false,
            rx_queue: VecDeque::new(),
            rx_next: None,
            idle_at: None,
            ext_frame_cycles: 0,
            apb_div: 1,
            tx_count: 0,
            rx_count: 0,
        }
    }

    pub fn reset(&mut self) {
        let apb = self.apb_div;
        let ext = self.ext_frame_cycles;
        *self = Usart::new(self.num);
        self.apb_div = apb;
        self.ext_frame_cycles = ext;
    }

    pub fn enabled(&self) -> bool {
        self.cr1 & CR1_UE != 0
    }

    pub fn tx_enabled(&self) -> bool {
        self.enabled() && self.cr1 & CR1_TE != 0
    }

    pub fn rx_enabled(&self) -> bool {
        self.enabled() && self.cr1 & CR1_RE != 0
    }

    /// Bit time in PCLK cycles.
    pub fn bit_pclk(&self) -> u64 {
        if self.cr1 & CR1_OVER8 != 0 {
            ((self.brr >> 4) as u64) * 8 + (self.brr & 7) as u64
        } else {
            self.brr as u64 & 0xFFFF
        }
    }

    pub fn baud(&self, pclk: u64) -> f64 {
        let bit = self.bit_pclk();
        if bit == 0 { 0.0 } else { pclk as f64 / bit as f64 }
    }

    fn data_bits(&self) -> u64 {
        if self.cr1 & CR1_M != 0 { 9 } else { 8 }
    }

    /// Stop bits in half-bit units.
    fn stop_halfbits(&self) -> u64 {
        match (self.cr2 >> 12) & 3 {
            0 => 2,
            1 => 1,
            2 => 4,
            _ => 3,
        }
    }

    /// Duration of one frame in HCLK cycles.
    pub fn frame_cycles(&self) -> u64 {
        let halfbits = 2 * (1 + self.data_bits()) + self.stop_halfbits();
        (halfbits * self.bit_pclk().max(1) * self.apb_div).div_ceil(2).max(1)
    }

    pub fn next_event(&self) -> Option<u64> {
        [self.shift.map(|s| s.1), self.rx_next, self.idle_at].into_iter().flatten().min()
    }

    /// Queue bytes from the far end. Delivery is paced at `ext_frame_cycles`.
    pub fn inject_rx(&mut self, now: u64, bytes: impl IntoIterator<Item = RxByte>) {
        self.rx_queue.extend(bytes);
        if self.rx_next.is_none() && !self.rx_queue.is_empty() {
            self.rx_next = Some(now + self.ext_frame_cycles.max(1));
        }
    }

    pub fn advance(&mut self, now: u64, tx: &mut Vec<TxDone>, rx: &mut Vec<RxDone>) {
        loop {
            let Some(t) = self.next_event() else { break };
            if t > now {
                break;
            }
            if let Some((data, done)) = self.shift
                && done == t
            {
                tx.push(TxDone { cycle: t, data });
                self.tx_count += 1;
                if let Some(next) = self.tdr.take() {
                    self.shift = Some((next, t + self.frame_cycles()));
                    self.sr |= SR_TXE;
                } else {
                    self.shift = None;
                    self.sr |= SR_TC;
                }
                continue;
            }
            if self.rx_next == Some(t) {
                let byte = self.rx_queue.pop_front().expect("rx_next implies queued byte");
                let mut ev = RxDone { cycle: t, byte, overrun: false, dropped: false };
                if !self.rx_enabled() {
                    ev.dropped = true;
                } else if self.sr & SR_RXNE != 0 {
                    self.sr |= SR_ORE;
                    ev.overrun = true;
                } else {
                    self.rdr = byte.data;
                    self.sr |= SR_RXNE;
                    if byte.framing_error {
                        self.sr |= SR_FE;
                    }
                    self.rx_count += 1;
                }
                rx.push(ev);
                self.rx_next = if self.rx_queue.is_empty() { None } else { Some(t + self.ext_frame_cycles.max(1)) };
                self.idle_at = if self.rx_next.is_none() && self.rx_enabled() { Some(t + self.frame_cycles()) } else { None };
                continue;
            }
            if self.idle_at == Some(t) {
                self.sr |= SR_IDLE;
                self.idle_at = None;
            }
        }
    }

    pub fn irq_asserted(&self) -> bool {
        let sr = self.sr;
        let cr1 = self.cr1;
        (sr & SR_TXE != 0 && cr1 & CR1_TXEIE != 0)
            || (sr & SR_TC != 0 && cr1 & CR1_TCIE != 0)
            || (sr & (SR_RXNE | SR_ORE) != 0 && cr1 & CR1_RXNEIE != 0)
            || (sr & SR_IDLE != 0 && cr1 & CR1_IDLEIE != 0)
            || (sr & SR_PE != 0 && cr1 & CR1_PEIE != 0)
    }

    pub fn read(&mut self, off: u32, side_effects: bool) -> u32 {
        match off {
            0x00 => {
                if side_effects {
                    self.sr_read = true;
                }
                self.sr
            }
            0x04 => {
                let v = self.rdr as u32;
                if side_effects {
                    self.sr &= !SR_RXNE;
                    if self.sr_read {
                        self.sr &= !(SR_ORE | SR_FE | SR_IDLE | SR_PE | 0x4);
                    }
                    self.sr_read = false;
                }
                v
            }
            0x08 => self.brr,
            0x0C => self.cr1,
            0x10 => self.cr2,
            0x14 => self.cr3,
            0x18 => self.gtpr,
            _ => 0,
        }
    }

    /// Returns true if a byte was written while the transmitter is disabled.
    pub fn write(&mut self, off: u32, v: u32, now: u64) -> bool {
        match off {
            0x00 => {
                // Only RXNE and TC are writable (clear-only).
                self.sr &= !((!v) & (SR_RXNE | SR_TC | (1 << 8) | (1 << 9)));
            }
            0x04 => {
                let data = (v & 0x1FF) as u16;
                if self.sr_read {
                    self.sr &= !SR_TC;
                    self.sr_read = false;
                }
                self.sr &= !SR_TC;
                if !self.tx_enabled() {
                    self.tdr = Some(data);
                    self.sr &= !SR_TXE;
                    return true;
                }
                if self.shift.is_none() {
                    self.shift = Some((data, now + self.frame_cycles()));
                    self.sr |= SR_TXE;
                } else {
                    self.tdr = Some(data);
                    self.sr &= !SR_TXE;
                }
            }
            0x08 => self.brr = v & 0xFFFF,
            0x0C => {
                let was_te = self.tx_enabled();
                self.cr1 = v & 0xBFFF;
                if !was_te && self.tx_enabled() && self.shift.is_none() {
                    if let Some(data) = self.tdr.take() {
                        self.shift = Some((data, now + self.frame_cycles()));
                        self.sr |= SR_TXE;
                    }
                }
            }
            0x10 => self.cr2 = v & 0x7F7F,
            0x14 => self.cr3 = v & 0x0FFF,
            0x18 => self.gtpr = v & 0xFFFF,
            _ => {}
        }
        false
    }
}

/// What a UART receiver sampling at `rx_bit` (seconds) decodes from an 8N1
/// frame transmitted at `tx_bit`. Samples each bit at its nominal centre and
/// checks the stop bit, so large baud mismatches produce garbled bytes and
/// framing errors exactly like a real receiver.
pub fn resample_8n1(byte: u8, tx_bit: f64, rx_bit: f64) -> (u8, bool) {
    let level_at = |t: f64| -> bool {
        let bit = (t / tx_bit).floor() as i64;
        match bit {
            0 => false,
            1..=8 => (byte >> (bit - 1)) & 1 != 0,
            _ => true, // stop bit and idle line
        }
    };
    let mut out = 0u8;
    for k in 0..8 {
        if level_at((k as f64 + 1.5) * rx_bit) {
            out |= 1 << k;
        }
    }
    let stop_ok = level_at(9.5 * rx_bit);
    (out, !stop_ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usart_115200_at_42mhz() -> Usart {
        let mut u = Usart::new(2);
        u.apb_div = 4; // HCLK 168 MHz, PCLK1 42 MHz
        u.write(0x08, 0x16D, 0); // 42e6/115200 = 364.58 → 0x16D (22.8125)
        u.write(0x0C, CR1_UE | CR1_TE | CR1_RE, 0);
        u
    }

    #[test]
    fn tx_timing_and_flags() {
        let mut u = usart_115200_at_42mhz();
        let frame = u.frame_cycles();
        assert_eq!(frame, 10 * 0x16D * 4);
        assert!((u.baud(42_000_000) - 115_068.5).abs() < 1.0);
        u.write(0x04, b'A' as u32, 0);
        assert!(u.sr & SR_TXE != 0, "TDR empty after move to shift register");
        u.write(0x04, b'B' as u32, 10);
        assert_eq!(u.sr & SR_TXE, 0);
        let (mut tx, mut rx) = (vec![], vec![]);
        u.advance(frame, &mut tx, &mut rx);
        assert_eq!(tx, vec![TxDone { cycle: frame, data: b'A' as u16 }]);
        assert!(u.sr & SR_TXE != 0 && u.sr & SR_TC == 0);
        u.advance(2 * frame, &mut tx, &mut rx);
        assert_eq!(tx.len(), 2);
        assert!(u.sr & SR_TC != 0);
    }

    #[test]
    fn rx_overrun() {
        let mut u = usart_115200_at_42mhz();
        u.ext_frame_cycles = 1000;
        u.inject_rx(0, [b'x', b'y'].map(|b| RxByte { data: b as u16, framing_error: false }));
        let (mut tx, mut rx) = (vec![], vec![]);
        u.advance(2000, &mut tx, &mut rx);
        assert_eq!(rx.len(), 2);
        assert!(rx[1].overrun);
        assert_eq!(u.read(0x04, true), b'x' as u32);
        assert!(u.sr & SR_ORE != 0, "ORE needs SR read before DR read to clear");
        u.read(0x00, true);
        u.read(0x04, true);
        assert_eq!(u.sr & SR_ORE, 0);
    }

    #[test]
    fn resampling_baud_mismatch() {
        let bit = 1.0 / 115_200.0;
        assert_eq!(resample_8n1(0x5A, bit, bit), (0x5A, false));
        // 2 % error is tolerated by mid-bit sampling.
        assert_eq!(resample_8n1(0x5A, bit * 1.02, bit), (0x5A, false));
        // 10 % error corrupts the frame.
        let (b, fe) = resample_8n1(0x5A, bit * 1.10, bit);
        assert!(b != 0x5A || fe);
    }
}
