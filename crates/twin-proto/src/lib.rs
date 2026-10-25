//! TWF1 — the Twin Wire Format.
//!
//! Server → client frames are little-endian binary with a 16-byte header:
//!
//! ```text
//! 0  u32 magic  "TWF1" (0x31465754)
//! 4  u8  kind   (FrameKind)
//! 5  u8  version (1)
//! 6  u16 reserved
//! 8  u32 seq    (monotonic per server)
//! 12 u32 payload length
//! ```
//!
//! Every section inside a payload starts on a 4-byte boundary so clients can
//! read bulk arrays through typed-array views without copying. Frames are
//! encoded once and shared between all subscribers (`bytes::Bytes` is
//! reference counted), so fan-out costs no per-client serialisation.
//! Client → server messages are JSON commands (see `twin_engine::Command`).
//! The full layout is documented in docs/wire-protocol.md and mirrored by
//! web/src/proto.ts; `tests/fixtures` holds golden frames both sides decode.

use bytes::{BufMut, Bytes, BytesMut};

pub const MAGIC: u32 = 0x3146_5754;
pub const VERSION: u8 = 1;
pub const HEADER_LEN: usize = 16;

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameKind {
    Telemetry = 1,
    Edges = 2,
    BusEvents = 3,
    Console = 4,
    Power = 5,
    /// UTF-8 JSON payload: hello, diagnostics, fault records, command results, stops.
    Log = 6,
}

impl FrameKind {
    pub fn from_u8(v: u8) -> Option<FrameKind> {
        Some(match v {
            1 => FrameKind::Telemetry,
            2 => FrameKind::Edges,
            3 => FrameKind::BusEvents,
            4 => FrameKind::Console,
            5 => FrameKind::Power,
            6 => FrameKind::Log,
            _ => return None,
        })
    }
}

/// Run state of the session as shown by the Studio.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunState {
    Paused = 0,
    Running = 1,
    Halted = 2,
    NoFirmware = 3,
}

/// Core state.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CoreState {
    Running = 0,
    Sleep = 1,
    DeepSleep = 2,
    Lockup = 3,
    HeldInReset = 4,
}

/// Console channel ids that are not USART numbers.
pub const CHANNEL_SEMIHOST: u8 = 0xFE;
pub const CHANNEL_ITM: u8 = 0xFD;

/// Bus event type codes (BusEvents frame).
pub mod bus {
    pub const UART_TX: u8 = 1;
    pub const UART_RX: u8 = 2;
    pub const SPI_SELECT: u8 = 3;
    pub const SPI_DESELECT: u8 = 4;
    pub const SPI_XFER: u8 = 5;
    pub const I2C_START: u8 = 6;
    pub const I2C_ADDR: u8 = 7;
    pub const I2C_DATA: u8 = 8;
    pub const I2C_STOP: u8 = 9;
    pub const IRQ: u8 = 10;
    pub const RESET: u8 = 11;
    pub const FAULT: u8 = 12;
}

/// Telemetry payload, fixed part. Field order is the wire order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Telemetry {
    pub t_ps: u64,
    pub cycles: u64,
    pub instructions: u64,
    pub run_state: u8,
    pub core_state: u8,
    pub gdb_attached: u8,
    pub flags: u8,
    pub hclk_hz: u32,
    /// r0..r15, xpsr, msp, psp, primask, basepri, faultmask, control
    pub regs: [u32; 23],
    pub speed: f32,
    pub realtime: f32,
    pub mips: f32,
    pub power: [f32; 7],
    pub avg_ma: f32,
    pub energy_mj: f32,
    pub junction_c: f32,
    pub board_c: f32,
    pub ambient_c: f32,
    pub vdd: f32,
    /// NVIC pending/active/enabled bitmaps (exceptions 0..127).
    pub nvic: [u128; 3],
    /// Per port A..I: (MODER, ODR | IDR << 16).
    pub gpio: [(u32, u32); 9],
    pub led_duty: Vec<f32>,
    pub buttons: Vec<u8>,
    /// Register values in `regmap::register_list()` order.
    pub registers: Vec<u32>,
}

pub const POWER_FIELDS: [&str; 7] = ["total_ma", "core_ma", "peripherals_ma", "leds_ma", "devices_ma", "board_ma", "cpu_active"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Edge {
    pub t_ps: u64,
    pub port: u8,
    pub pin: u8,
    pub level: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BusRecord {
    pub t_ps: u64,
    pub kind: u8,
    pub bus: u8,
    pub b0: u8,
    pub b1: u8,
    pub flags: u8,
    pub device: u8,
    pub aux: u16,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PowerRecord {
    pub t_ps: u64,
    pub values: [f32; 7],
}

/// Frame encoder with a reusable buffer.
pub struct Encoder {
    buf: BytesMut,
    seq: u32,
}

impl Default for Encoder {
    fn default() -> Self {
        Self::new()
    }
}

impl Encoder {
    pub fn new() -> Self {
        Encoder { buf: BytesMut::with_capacity(64 * 1024), seq: 0 }
    }

    fn begin(&mut self, kind: FrameKind) {
        self.buf.clear();
        self.buf.put_u32_le(MAGIC);
        self.buf.put_u8(kind as u8);
        self.buf.put_u8(VERSION);
        self.buf.put_u16_le(0);
        self.buf.put_u32_le(self.seq);
        self.buf.put_u32_le(0); // patched in finish()
        self.seq = self.seq.wrapping_add(1);
    }

    fn align4(&mut self) {
        while !self.buf.len().is_multiple_of(4) {
            self.buf.put_u8(0);
        }
    }

    fn finish(&mut self) -> Bytes {
        self.align4();
        let len = (self.buf.len() - HEADER_LEN) as u32;
        self.buf[12..16].copy_from_slice(&len.to_le_bytes());
        self.buf.split().freeze()
    }

    pub fn telemetry(&mut self, t: &Telemetry) -> Bytes {
        self.begin(FrameKind::Telemetry);
        let b = &mut self.buf;
        b.put_u64_le(t.t_ps);
        b.put_u64_le(t.cycles);
        b.put_u64_le(t.instructions);
        b.put_u8(t.run_state);
        b.put_u8(t.core_state);
        b.put_u8(t.gdb_attached);
        b.put_u8(t.flags);
        b.put_u32_le(t.hclk_hz);
        for r in t.regs {
            b.put_u32_le(r);
        }
        b.put_f32_le(t.speed);
        b.put_f32_le(t.realtime);
        b.put_f32_le(t.mips);
        for p in t.power {
            b.put_f32_le(p);
        }
        for v in [t.avg_ma, t.energy_mj, t.junction_c, t.board_c, t.ambient_c, t.vdd] {
            b.put_f32_le(v);
        }
        for n in t.nvic {
            b.put_u128_le(n);
        }
        for (moder, io) in t.gpio {
            b.put_u32_le(moder);
            b.put_u32_le(io);
        }
        b.put_u16_le(t.led_duty.len() as u16);
        b.put_u16_le(t.buttons.len() as u16);
        for d in &t.led_duty {
            b.put_f32_le(*d);
        }
        for p in &t.buttons {
            b.put_u8(*p);
        }
        self.align4();
        let b = &mut self.buf;
        b.put_u32_le(t.registers.len() as u32);
        for r in &t.registers {
            b.put_u32_le(*r);
        }
        self.finish()
    }

    pub fn edges(&mut self, edges: &[Edge]) -> Bytes {
        self.begin(FrameKind::Edges);
        self.buf.put_u32_le(edges.len() as u32);
        for e in edges {
            self.buf.put_u64_le(e.t_ps);
            self.buf.put_u8(e.port);
            self.buf.put_u8(e.pin);
            self.buf.put_u8(e.level as u8);
            self.buf.put_u8(0);
        }
        self.finish()
    }

    pub fn bus_events(&mut self, recs: &[BusRecord]) -> Bytes {
        self.begin(FrameKind::BusEvents);
        self.buf.put_u32_le(recs.len() as u32);
        for r in recs {
            self.buf.put_u64_le(r.t_ps);
            self.buf.put_u8(r.kind);
            self.buf.put_u8(r.bus);
            self.buf.put_u8(r.b0);
            self.buf.put_u8(r.b1);
            self.buf.put_u8(r.flags);
            self.buf.put_u8(r.device);
            self.buf.put_u16_le(r.aux);
        }
        self.finish()
    }

    /// Console bytes as (channel, byte) pairs.
    pub fn console(&mut self, data: &[(u8, u8)]) -> Bytes {
        self.begin(FrameKind::Console);
        self.buf.put_u32_le(data.len() as u32);
        for (ch, b) in data {
            self.buf.put_u8(*ch);
            self.buf.put_u8(*b);
        }
        self.finish()
    }

    pub fn power(&mut self, recs: &[PowerRecord]) -> Bytes {
        self.begin(FrameKind::Power);
        self.buf.put_u32_le(recs.len() as u32);
        self.buf.put_u32_le(0); // pad so the u64 timestamps stay 8-byte aligned
        for r in recs {
            self.buf.put_u64_le(r.t_ps);
            for v in r.values {
                self.buf.put_f32_le(v);
            }
            self.buf.put_u32_le(0);
        }
        self.finish()
    }

    pub fn log(&mut self, json: &serde_json::Value) -> Bytes {
        self.begin(FrameKind::Log);
        let s = serde_json::to_vec(json).unwrap_or_default();
        self.buf.put_u32_le(s.len() as u32);
        self.buf.put_slice(&s);
        self.finish()
    }
}

// ------------------------------------------------------------------ decoding
// The server never decodes its own frames; this decoder backs tests, the CLI
// `tail` tooling and third-party Rust clients.

#[derive(Debug, PartialEq)]
pub enum Frame {
    Telemetry(Box<Telemetry>),
    Edges(Vec<Edge>),
    BusEvents(Vec<BusRecord>),
    Console(Vec<(u8, u8)>),
    Power(Vec<PowerRecord>),
    Log(serde_json::Value),
}

#[derive(Debug, PartialEq, Eq)]
pub struct DecodeError(pub &'static str);

struct Rd<'a> {
    b: &'a [u8],
    p: usize,
}

impl<'a> Rd<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], DecodeError> {
        let s = self.b.get(self.p..self.p + n).ok_or(DecodeError("truncated frame"))?;
        self.p += n;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8, DecodeError> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16, DecodeError> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> Result<u32, DecodeError> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u64(&mut self) -> Result<u64, DecodeError> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn u128(&mut self) -> Result<u128, DecodeError> {
        Ok(u128::from_le_bytes(self.take(16)?.try_into().unwrap()))
    }
    fn f32(&mut self) -> Result<f32, DecodeError> {
        Ok(f32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn align4(&mut self) {
        self.p = self.p.div_ceil(4) * 4;
    }
}

/// Decode one frame; returns the frame and its sequence number.
pub fn decode(data: &[u8]) -> Result<(u32, Frame), DecodeError> {
    let mut r = Rd { b: data, p: 0 };
    if r.u32()? != MAGIC {
        return Err(DecodeError("bad magic"));
    }
    let kind = FrameKind::from_u8(r.u8()?).ok_or(DecodeError("unknown frame kind"))?;
    if r.u8()? != VERSION {
        return Err(DecodeError("unsupported version"));
    }
    r.u16()?;
    let seq = r.u32()?;
    let len = r.u32()? as usize;
    if data.len() != HEADER_LEN + len {
        return Err(DecodeError("length mismatch"));
    }
    let frame = match kind {
        FrameKind::Telemetry => {
            let mut t = Telemetry { t_ps: r.u64()?, cycles: r.u64()?, instructions: r.u64()?, ..Default::default() };
            t.run_state = r.u8()?;
            t.core_state = r.u8()?;
            t.gdb_attached = r.u8()?;
            t.flags = r.u8()?;
            t.hclk_hz = r.u32()?;
            for i in 0..23 {
                t.regs[i] = r.u32()?;
            }
            t.speed = r.f32()?;
            t.realtime = r.f32()?;
            t.mips = r.f32()?;
            for i in 0..7 {
                t.power[i] = r.f32()?;
            }
            t.avg_ma = r.f32()?;
            t.energy_mj = r.f32()?;
            t.junction_c = r.f32()?;
            t.board_c = r.f32()?;
            t.ambient_c = r.f32()?;
            t.vdd = r.f32()?;
            for i in 0..3 {
                t.nvic[i] = r.u128()?;
            }
            for i in 0..9 {
                t.gpio[i] = (r.u32()?, r.u32()?);
            }
            let nl = r.u16()? as usize;
            let nb = r.u16()? as usize;
            t.led_duty = (0..nl).map(|_| r.f32()).collect::<Result<_, _>>()?;
            t.buttons = (0..nb).map(|_| r.u8()).collect::<Result<_, _>>()?;
            r.align4();
            let n = r.u32()? as usize;
            t.registers = (0..n).map(|_| r.u32()).collect::<Result<_, _>>()?;
            Frame::Telemetry(Box::new(t))
        }
        FrameKind::Edges => {
            let n = r.u32()? as usize;
            let mut v = Vec::with_capacity(n);
            for _ in 0..n {
                let t_ps = r.u64()?;
                let port = r.u8()?;
                let pin = r.u8()?;
                let level = r.u8()? != 0;
                r.u8()?;
                v.push(Edge { t_ps, port, pin, level });
            }
            Frame::Edges(v)
        }
        FrameKind::BusEvents => {
            let n = r.u32()? as usize;
            let mut v = Vec::with_capacity(n);
            for _ in 0..n {
                v.push(BusRecord {
                    t_ps: r.u64()?,
                    kind: r.u8()?,
                    bus: r.u8()?,
                    b0: r.u8()?,
                    b1: r.u8()?,
                    flags: r.u8()?,
                    device: r.u8()?,
                    aux: r.u16()?,
                });
            }
            Frame::BusEvents(v)
        }
        FrameKind::Console => {
            let n = r.u32()? as usize;
            let mut v = Vec::with_capacity(n);
            for _ in 0..n {
                v.push((r.u8()?, r.u8()?));
            }
            Frame::Console(v)
        }
        FrameKind::Power => {
            let n = r.u32()? as usize;
            r.u32()?;
            let mut v = Vec::with_capacity(n);
            for _ in 0..n {
                let t_ps = r.u64()?;
                let mut values = [0f32; 7];
                for x in values.iter_mut() {
                    *x = r.f32()?;
                }
                r.u32()?;
                v.push(PowerRecord { t_ps, values });
            }
            Frame::Power(v)
        }
        FrameKind::Log => {
            let n = r.u32()? as usize;
            let s = r.take(n)?;
            Frame::Log(serde_json::from_slice(s).map_err(|_| DecodeError("bad JSON in log frame"))?)
        }
    };
    Ok((seq, frame))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    pub fn sample_telemetry() -> Telemetry {
        let mut regs = [0u32; 23];
        for (i, r) in regs.iter_mut().enumerate() {
            *r = 0x1000_0000 + i as u32;
        }
        Telemetry {
            t_ps: 1_234_567_890_123,
            cycles: 168_000_000,
            instructions: 42_000_000,
            run_state: RunState::Running as u8,
            core_state: CoreState::Sleep as u8,
            gdb_attached: 1,
            flags: 0,
            hclk_hz: 168_000_000,
            regs,
            speed: 1.0,
            realtime: 0.98,
            mips: 37.5,
            power: [21.5, 13.0, 4.0, 3.5, 0.5, 0.08, 0.25],
            avg_ma: 20.75,
            energy_mj: 85.25,
            junction_c: 27.5,
            board_c: 25.75,
            ambient_c: 25.0,
            vdd: 3.3,
            nvic: [1 << 15, 1u128 << 54, (1u128 << 22) | (1u128 << 54)],
            gpio: [
                (0xA800_0000, 0x0001_0000),
                (0, 0),
                (0, 0),
                (0xAA00_0000, 0xF000_F000),
                (0x40, 0x0008_0008),
                (0, 0),
                (0, 0),
                (0, 0),
                (0, 0),
            ],
            led_duty: vec![0.25, 0.5, 0.75, 1.0],
            buttons: vec![1],
            registers: vec![0xDEAD_BEEF, 0x0000_0083, 0x2400_3010],
        }
    }

    fn fixtures() -> std::path::PathBuf {
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
    }

    fn golden_frames() -> Vec<(&'static str, Bytes)> {
        let mut enc = Encoder::new();
        vec![
            ("telemetry.bin", enc.telemetry(&sample_telemetry())),
            (
                "edges.bin",
                enc.edges(&[Edge { t_ps: 1_000, port: 3, pin: 12, level: true }, Edge { t_ps: 501_000, port: 3, pin: 12, level: false }]),
            ),
            (
                "bus.bin",
                enc.bus_events(&[
                    BusRecord { t_ps: 7, kind: bus::UART_TX, bus: 2, b0: b'A', b1: 0, flags: 0, device: 0, aux: 0 },
                    BusRecord { t_ps: 9, kind: bus::I2C_ADDR, bus: 1, b0: 0x48, b1: 0, flags: 0b11, device: 0, aux: 0 },
                    BusRecord { t_ps: 11, kind: bus::IRQ, bus: 0, b0: 0, b1: 0, flags: 0, device: 0, aux: 54 },
                ]),
            ),
            ("console.bin", enc.console(&[(2, b'h'), (2, b'i'), (CHANNEL_SEMIHOST, b'!')])),
            ("power.bin", enc.power(&[PowerRecord { t_ps: 500_000_000, values: [20.0, 12.0, 4.0, 3.0, 0.5, 0.08, 0.3] }])),
            ("log.bin", enc.log(&json!({"type": "hello", "version": "test"}))),
        ]
    }

    #[test]
    fn roundtrip_all_frames() {
        for (name, bytes) in golden_frames() {
            assert_eq!(bytes.len() % 4, 0, "{name} not 4-byte aligned");
            let (_, f) = decode(&bytes).unwrap_or_else(|e| panic!("{name}: {e:?}"));
            if name == "telemetry.bin" {
                assert_eq!(f, Frame::Telemetry(Box::new(sample_telemetry())));
            }
        }
    }

    /// Golden fixtures shared with the TypeScript decoder (web/src/proto.test.ts).
    /// Regenerate with `UPDATE_FIXTURES=1 cargo test -p twin-proto`.
    #[test]
    fn golden_fixtures_match() {
        let dir = fixtures();
        let update = std::env::var("UPDATE_FIXTURES").is_ok();
        for (name, bytes) in golden_frames() {
            let path = dir.join(name);
            if update {
                std::fs::create_dir_all(&dir).unwrap();
                std::fs::write(&path, &bytes).unwrap();
            } else {
                let golden =
                    std::fs::read(&path).unwrap_or_else(|_| panic!("missing fixture {}; run with UPDATE_FIXTURES=1", path.display()));
                assert_eq!(golden, bytes.as_ref(), "{name} changed: wire format break (bump VERSION and update web/src/proto.ts)");
            }
        }
    }

    #[test]
    fn rejects_corrupt_frames() {
        let mut enc = Encoder::new();
        let f = enc.console(&[(2, b'x')]);
        assert_eq!(decode(&f[..f.len() - 4]), Err(DecodeError("length mismatch")));
        let mut bad = f.to_vec();
        bad[0] ^= 1;
        assert_eq!(decode(&bad), Err(DecodeError("bad magic")));
    }
}
