//! I2C master (RM0090 §27) following the reference-manual event sequence:
//! EV5 (SB) → EV6 (ADDR) → EV8/EV8_2 (TXE/BTF) or EV7 (RXNE) → STOP.
//! Slave mode is not modelled.

use serde::Serialize;

const CR1_PE: u32 = 1 << 0;
const CR1_START: u32 = 1 << 8;
const CR1_STOP: u32 = 1 << 9;
const CR1_ACK: u32 = 1 << 10;
const CR1_SWRST: u32 = 1 << 15;

const SR1_SB: u32 = 1 << 0;
const SR1_ADDR: u32 = 1 << 1;
const SR1_BTF: u32 = 1 << 2;
const SR1_RXNE: u32 = 1 << 6;
const SR1_TXE: u32 = 1 << 7;
const SR1_AF: u32 = 1 << 10;

const SR2_MSL: u32 = 1 << 0;
const SR2_BUSY: u32 = 1 << 1;
const SR2_TRA: u32 = 1 << 2;

/// The bus side the controller talks to (implemented by the SoC over devices).
pub trait I2cTarget {
    /// Address phase. Returns ACK.
    fn start(&mut self, addr: u8, read: bool) -> bool;
    /// Master writes a byte. Returns ACK.
    fn write(&mut self, byte: u8) -> bool;
    /// Master reads a byte.
    fn read(&mut self) -> u8;
    fn stop(&mut self);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
enum Op {
    Start,
    Addr(u8),
    Tx(u8),
    Rx,
    Stop,
}

/// Protocol events for tracing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum I2cEvent {
    Start { repeated: bool },
    Addr { addr: u8, read: bool, ack: bool },
    Data { byte: u8, write: bool, ack: bool },
    Stop,
}

#[derive(Clone, Debug, Serialize)]
pub struct I2c {
    pub num: u8,
    pub cr1: u32,
    pub cr2: u32,
    pub oar1: u32,
    pub oar2: u32,
    pub sr1: u32,
    pub sr2: u32,
    pub ccr: u32,
    pub trise: u32,
    pub fltr: u32,
    dr_rx: u8,
    dr_tx: Option<u8>,
    held_rx: Option<u8>,
    op: Option<(Op, u64)>,
    addressed: bool,
    receiver: bool,
    in_transaction: bool,
    pending_stop: bool,
    pending_start: bool,
    sr1_read: bool,
    pub apb_div: u64,
    pub pclk: u64,
    pub bytes: u64,
}

impl I2c {
    pub fn new(num: u8) -> Self {
        I2c {
            num,
            cr1: 0,
            cr2: 0,
            oar1: 0,
            oar2: 0,
            sr1: 0,
            sr2: 0,
            ccr: 0,
            trise: 2,
            fltr: 0,
            dr_rx: 0,
            dr_tx: None,
            held_rx: None,
            op: None,
            addressed: false,
            receiver: false,
            in_transaction: false,
            pending_stop: false,
            pending_start: false,
            sr1_read: false,
            apb_div: 1,
            pclk: 16_000_000,
            bytes: 0,
        }
    }

    pub fn reset(&mut self) {
        let (apb, pclk) = (self.apb_div, self.pclk);
        *self = I2c::new(self.num);
        self.apb_div = apb;
        self.pclk = pclk;
    }

    /// SCL period in HCLK cycles derived from CCR.
    pub fn scl_cycles(&self) -> u64 {
        let ccr = (self.ccr & 0xFFF) as u64;
        let ccr = if ccr == 0 { (self.pclk / 200_000).max(1) } else { ccr };
        let pclk_cycles = if self.ccr & (1 << 15) != 0 { if self.ccr & (1 << 14) != 0 { 25 * ccr } else { 3 * ccr } } else { 2 * ccr };
        pclk_cycles * self.apb_div
    }

    pub fn scl_hz(&self, hclk: u64) -> f64 {
        hclk as f64 / self.scl_cycles() as f64
    }

    fn byte_cycles(&self) -> u64 {
        9 * self.scl_cycles()
    }

    pub fn next_event(&self) -> Option<u64> {
        self.op.map(|o| o.1)
    }

    fn schedule(&mut self, op: Op, now: u64) {
        let dur = match op {
            Op::Start | Op::Stop => self.scl_cycles(),
            _ => self.byte_cycles(),
        };
        self.op = Some((op, now + dur));
    }

    pub fn advance(&mut self, now: u64, bus: &mut dyn I2cTarget, events: &mut Vec<(u64, I2cEvent)>) {
        while let Some((op, t)) = self.op {
            if t > now {
                break;
            }
            self.op = None;
            match op {
                Op::Start => {
                    events.push((t, I2cEvent::Start { repeated: self.in_transaction }));
                    self.in_transaction = true;
                    self.addressed = false;
                    self.sr1 &= !(SR1_TXE | SR1_BTF);
                    self.sr1 |= SR1_SB;
                    self.sr2 |= SR2_MSL | SR2_BUSY;
                    self.cr1 &= !CR1_START;
                }
                Op::Addr(byte) => {
                    let read = byte & 1 != 0;
                    let ack = bus.start(byte >> 1, read);
                    events.push((t, I2cEvent::Addr { addr: byte >> 1, read, ack }));
                    if ack {
                        self.sr1 |= SR1_ADDR;
                        self.receiver = read;
                        if read {
                            self.sr2 &= !SR2_TRA;
                        } else {
                            self.sr2 |= SR2_TRA;
                        }
                    } else {
                        self.sr1 |= SR1_AF;
                    }
                    self.after_byte(t);
                }
                Op::Tx(byte) => {
                    let ack = bus.write(byte);
                    self.bytes += 1;
                    events.push((t, I2cEvent::Data { byte, write: true, ack }));
                    if !ack {
                        self.sr1 |= SR1_AF;
                    }
                    if let Some(next) = self.dr_tx.take().filter(|_| ack) {
                        self.schedule(Op::Tx(next), t);
                    } else {
                        self.sr1 |= SR1_TXE | SR1_BTF;
                    }
                    self.after_byte(t);
                }
                Op::Rx => {
                    let byte = bus.read();
                    let ack = self.cr1 & CR1_ACK != 0 && !self.pending_stop;
                    self.bytes += 1;
                    events.push((t, I2cEvent::Data { byte, write: false, ack }));
                    if self.sr1 & SR1_RXNE != 0 {
                        self.held_rx = Some(byte);
                        self.sr1 |= SR1_BTF;
                    } else {
                        self.dr_rx = byte;
                        self.sr1 |= SR1_RXNE;
                        if ack && !self.pending_stop && !self.pending_start {
                            self.schedule(Op::Rx, t);
                        }
                    }
                    self.after_byte(t);
                }
                Op::Stop => {
                    bus.stop();
                    events.push((t, I2cEvent::Stop));
                    self.cr1 &= !CR1_STOP;
                    self.sr2 &= !(SR2_MSL | SR2_BUSY | SR2_TRA);
                    self.sr1 &= !(SR1_TXE | SR1_BTF);
                    self.in_transaction = false;
                    self.addressed = false;
                    self.pending_stop = false;
                    if self.pending_start {
                        self.pending_start = false;
                        self.schedule(Op::Start, t);
                    }
                }
            }
        }
    }

    /// Issue a pending STOP/START once the bus is free between bytes.
    fn after_byte(&mut self, t: u64) {
        if self.op.is_some() || self.held_rx.is_some() {
            return;
        }
        if self.pending_stop {
            self.pending_stop = false;
            self.schedule(Op::Stop, t);
        } else if self.pending_start {
            self.pending_start = false;
            self.schedule(Op::Start, t);
        }
    }

    pub fn ev_irq(&self) -> bool {
        let ev = self.cr2 & (1 << 9) != 0 && self.sr1 & (SR1_SB | SR1_ADDR | SR1_BTF | 0x18) != 0;
        let buf = self.cr2 & (3 << 9) == (3 << 9) && self.sr1 & (SR1_TXE | SR1_RXNE) != 0;
        ev || buf
    }

    pub fn er_irq(&self) -> bool {
        self.cr2 & (1 << 8) != 0 && self.sr1 & 0xDF00 != 0
    }

    pub fn read(&mut self, off: u32, side_effects: bool, now: u64) -> u32 {
        match off {
            0x00 => self.cr1,
            0x04 => self.cr2,
            0x08 => self.oar1,
            0x0C => self.oar2,
            0x10 => {
                let v = self.dr_rx as u32;
                if side_effects {
                    if self.sr1 & SR1_RXNE != 0 {
                        self.sr1 &= !SR1_RXNE;
                        if let Some(b) = self.held_rx.take() {
                            self.dr_rx = b;
                            self.sr1 |= SR1_RXNE;
                            self.sr1 &= !SR1_BTF;
                            let ack = self.cr1 & CR1_ACK != 0;
                            if ack && !self.pending_stop && !self.pending_start {
                                self.schedule(Op::Rx, now);
                            } else {
                                self.after_byte(now);
                            }
                        }
                    }
                    if self.sr1_read {
                        self.sr1 &= !SR1_BTF;
                    }
                    self.sr1_read = false;
                }
                v
            }
            0x14 => {
                if side_effects {
                    self.sr1_read = true;
                }
                self.sr1
            }
            0x18 => {
                if side_effects && self.sr1_read && self.sr1 & SR1_ADDR != 0 {
                    self.sr1 &= !SR1_ADDR;
                    self.addressed = true;
                    if self.receiver {
                        if self.op.is_none() {
                            self.schedule(Op::Rx, now);
                        }
                    } else {
                        self.sr1 |= SR1_TXE;
                    }
                    self.sr1_read = false;
                }
                self.sr2
            }
            0x1C => self.ccr,
            0x20 => self.trise,
            0x24 => self.fltr,
            _ => 0,
        }
    }

    pub fn write(&mut self, off: u32, v: u32, now: u64) {
        match off {
            0x00 => {
                if v & CR1_SWRST != 0 {
                    self.reset();
                    self.cr1 = CR1_SWRST;
                    return;
                }
                let start = v & CR1_START != 0 && self.cr1 & CR1_START == 0;
                let stop = v & CR1_STOP != 0 && self.cr1 & CR1_STOP == 0;
                self.cr1 = v & 0xBFFF;
                if self.cr1 & CR1_PE == 0 {
                    self.op = None;
                    self.sr1 = 0;
                    self.sr2 = 0;
                    self.in_transaction = false;
                    return;
                }
                if start {
                    if self.in_transaction {
                        self.pending_start = true;
                        if self.op.is_none() && self.held_rx.is_none() {
                            self.after_byte(now);
                        }
                    } else if self.op.is_none() {
                        self.schedule(Op::Start, now);
                    }
                }
                if stop {
                    self.pending_stop = true;
                    // With ADDR still set the stop is issued after the pending byte.
                    if self.op.is_none()
                        && self.held_rx.is_none()
                        && self.sr1 & SR1_ADDR == 0
                        && (!self.receiver || self.addressed || !self.in_transaction)
                    {
                        self.after_byte(now);
                    }
                }
            }
            0x04 => {
                self.cr2 = v & 0x1F3F;
            }
            0x08 => self.oar1 = v,
            0x0C => self.oar2 = v,
            0x10 => {
                let byte = v as u8;
                if self.sr1 & SR1_SB != 0 {
                    self.sr1 &= !SR1_SB;
                    self.sr1_read = false;
                    self.schedule(Op::Addr(byte), now);
                } else if self.addressed && !self.receiver {
                    self.sr1 &= !SR1_BTF;
                    if self.op.is_none() {
                        self.schedule(Op::Tx(byte), now);
                        self.sr1 |= SR1_TXE;
                    } else {
                        self.dr_tx = Some(byte);
                        self.sr1 &= !SR1_TXE;
                    }
                }
            }
            0x14 => self.sr1 &= !(!v & 0xDF00),
            0x1C => self.ccr = v & 0xCFFF,
            0x20 => self.trise = v & 0x3F,
            0x24 => self.fltr = v & 0x1F,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Register-file slave at 0x48 returning 0xA0+n on reads.
    struct Fake {
        log: Vec<String>,
        n: u8,
    }

    impl I2cTarget for Fake {
        fn start(&mut self, addr: u8, read: bool) -> bool {
            self.log.push(format!("S{addr:02x}{}", if read { 'r' } else { 'w' }));
            addr == 0x48
        }
        fn write(&mut self, byte: u8) -> bool {
            self.log.push(format!("W{byte:02x}"));
            true
        }
        fn read(&mut self) -> u8 {
            self.n += 1;
            0xA0 + self.n
        }
        fn stop(&mut self) {
            self.log.push("P".into());
        }
    }

    fn run(i: &mut I2c, f: &mut Fake, now: &mut u64) {
        let mut ev = vec![];
        while let Some(t) = i.next_event() {
            *now = t;
            i.advance(t, f, &mut ev);
            if i.sr1 & (SR1_SB | SR1_ADDR | SR1_TXE | SR1_RXNE | SR1_BTF | SR1_AF) != 0 {
                break;
            }
        }
    }

    #[test]
    fn write_then_two_byte_read() {
        let mut i = I2c::new(1);
        let mut f = Fake { log: vec![], n: 0 };
        let mut now = 0;
        i.write(0x04, 42, 0);
        i.write(0x1C, 210, 0);
        i.write(0x00, CR1_PE | CR1_ACK, 0);
        // EV5
        i.write(0x00, CR1_PE | CR1_ACK | CR1_START, now);
        run(&mut i, &mut f, &mut now);
        assert!(i.read(0x14, true, now) & SR1_SB != 0);
        i.write(0x10, 0x48 << 1, now);
        run(&mut i, &mut f, &mut now);
        // EV6
        assert!(i.read(0x14, true, now) & SR1_ADDR != 0);
        assert!(i.read(0x18, true, now) & SR2_TRA != 0);
        assert!(i.sr1 & SR1_TXE != 0);
        i.write(0x10, 0x00, now); // pointer register
        run(&mut i, &mut f, &mut now);
        // Repeated start, read 2 bytes.
        i.write(0x00, CR1_PE | CR1_ACK | CR1_START, now);
        run(&mut i, &mut f, &mut now);
        run(&mut i, &mut f, &mut now);
        assert!(i.read(0x14, true, now) & SR1_SB != 0);
        i.write(0x10, (0x48 << 1) | 1, now);
        run(&mut i, &mut f, &mut now);
        i.read(0x14, true, now);
        i.read(0x18, true, now);
        run(&mut i, &mut f, &mut now);
        assert!(i.sr1 & SR1_RXNE != 0);
        i.write(0x00, CR1_PE | CR1_STOP, now); // NACK + STOP after next byte
        let b0 = i.read(0x10, true, now);
        run(&mut i, &mut f, &mut now);
        let b1 = i.read(0x10, true, now);
        run(&mut i, &mut f, &mut now);
        assert_eq!((b0, b1), (0xA1, 0xA2));
        assert_eq!(f.log, vec!["S48w", "W00", "S48r", "P"]);
        assert_eq!(i.sr2 & SR2_BUSY, 0);
    }

    #[test]
    fn nack_sets_af() {
        let mut i = I2c::new(1);
        let mut f = Fake { log: vec![], n: 0 };
        let mut now = 0;
        i.write(0x00, CR1_PE | CR1_START, 0);
        run(&mut i, &mut f, &mut now);
        i.read(0x14, true, now);
        i.write(0x10, 0x50 << 1, now);
        run(&mut i, &mut f, &mut now);
        assert!(i.sr1 & SR1_AF != 0);
        i.write(0x14, !SR1_AF, now);
        assert_eq!(i.sr1 & SR1_AF, 0);
    }
}
