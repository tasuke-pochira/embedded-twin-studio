//! GDB RSP client: drives QEMU's gdbstub (or the twin's own stub).

use crate::packet::*;
use std::io::{self, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

pub struct RspClient {
    stream: TcpStream,
    reader: PacketReader,
    no_ack: bool,
    /// Console output received in `O` packets.
    pub console: Vec<u8>,
}

fn proto_err(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

impl RspClient {
    /// Connect, retrying until `timeout` (the stub may still be starting).
    pub fn connect(addr: &str, timeout: Duration) -> io::Result<RspClient> {
        let deadline = Instant::now() + timeout;
        loop {
            match TcpStream::connect(addr) {
                Ok(stream) => {
                    stream.set_nodelay(true)?;
                    let mut c = RspClient { stream, reader: PacketReader::new(), no_ack: false, console: Vec::new() };
                    c.request("qSupported:swbreak+;hwbreak+;xmlRegisters=arm")?;
                    if c.request("QStartNoAckMode")? == "OK" {
                        c.no_ack = true;
                    }
                    return Ok(c);
                }
                Err(e) if Instant::now() >= deadline => return Err(e),
                Err(_) => std::thread::sleep(Duration::from_millis(50)),
            }
        }
    }

    fn read_item(&mut self, timeout: Option<Duration>) -> io::Result<Option<Incoming>> {
        self.stream.set_read_timeout(timeout)?;
        loop {
            if let Some(item) = self.reader.poll() {
                return Ok(Some(item));
            }
            match self.reader.fill(&mut self.stream) {
                Ok(0) => return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "stub closed the connection")),
                Ok(_) => {}
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => return Ok(None),
                Err(e) => return Err(e),
            }
        }
    }

    /// Wait for the next non-console reply packet.
    fn read_reply(&mut self, timeout: Option<Duration>) -> io::Result<Option<String>> {
        loop {
            match self.read_item(timeout)? {
                None => return Ok(None),
                Some(Incoming::Packet(p)) => {
                    if !self.no_ack {
                        self.stream.write_all(b"+")?;
                    }
                    if p.first() == Some(&b'O')
                        && p.len() > 1
                        && p != b"OK"
                        && let Some(text) = from_hex(&String::from_utf8_lossy(&p[1..]))
                    {
                        self.console.extend(text);
                        continue;
                    }
                    return Ok(Some(String::from_utf8_lossy(&p).into_owned()));
                }
                Some(Incoming::Nack) => return Err(proto_err("stub rejected packet (NACK)")),
                Some(_) => {}
            }
        }
    }

    fn send(&mut self, payload: &str) -> io::Result<()> {
        send_packet(&mut self.stream, payload.as_bytes())
    }

    /// Send a packet and wait for its reply.
    pub fn request(&mut self, payload: &str) -> io::Result<String> {
        self.send(payload)?;
        self.read_reply(Some(Duration::from_secs(10)))?.ok_or_else(|| proto_err(format!("timeout waiting for reply to {payload}")))
    }

    pub fn read_registers(&mut self) -> io::Result<Vec<u32>> {
        let r = self.request("g")?;
        if r.starts_with('E') {
            return Err(proto_err(format!("g failed: {r}")));
        }
        Ok((0..r.len() / 8).filter_map(|i| parse_hex_u32_le(&r[8 * i..8 * i + 8])).collect())
    }

    /// r0..r15 and xPSR, independent of the stub's `g` layout: modern
    /// M-profile stubs send 17 words, older QEMU (≤ 7.x) appends the legacy
    /// FPA block (8×96-bit f0–f7, FPS) before CPSR for 42 words.
    pub fn read_core_registers(&mut self) -> io::Result<([u32; 16], u32)> {
        let g = self.read_registers()?;
        if g.len() < 16 {
            return Err(proto_err(format!("g packet too short ({} words)", g.len())));
        }
        let mut core = [0u32; 16];
        core.copy_from_slice(&g[..16]);
        let xpsr = match g.len() {
            17.. if g.len() < 42 => g[16],
            42.. => g[41],
            _ => self.read_register(25)?,
        };
        Ok((core, xpsr))
    }

    pub fn read_register(&mut self, n: usize) -> io::Result<u32> {
        let r = self.request(&format!("p{n:x}"))?;
        parse_hex_u32_le(r.get(..8).unwrap_or("")).ok_or_else(|| proto_err(format!("p{n:x} → {r}")))
    }

    pub fn write_register(&mut self, n: usize, v: u32) -> io::Result<()> {
        let r = self.request(&format!("P{n:x}={}", hex_u32_le(v)))?;
        if r == "OK" { Ok(()) } else { Err(proto_err(format!("P{n:x} → {r}"))) }
    }

    pub fn read_memory(&mut self, addr: u32, len: usize) -> io::Result<Vec<u8>> {
        let mut out = Vec::with_capacity(len);
        let mut a = addr;
        while out.len() < len {
            let chunk = (len - out.len()).min(1024);
            let r = self.request(&format!("m{a:x},{chunk:x}"))?;
            let bytes = from_hex(&r).ok_or_else(|| proto_err(format!("m{a:x} → {r}")))?;
            if bytes.is_empty() {
                return Err(proto_err(format!("m{a:x}: empty reply")));
            }
            a = a.wrapping_add(bytes.len() as u32);
            out.extend(bytes);
        }
        Ok(out)
    }

    pub fn read_u32(&mut self, addr: u32) -> io::Result<u32> {
        let b = self.read_memory(addr, 4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub fn write_memory(&mut self, addr: u32, data: &[u8]) -> io::Result<()> {
        let r = self.request(&format!("M{addr:x},{:x}:{}", data.len(), to_hex(data)))?;
        if r == "OK" { Ok(()) } else { Err(proto_err(format!("M{addr:x} → {r}"))) }
    }

    /// Single-step; returns the stop reply.
    pub fn step(&mut self) -> io::Result<String> {
        self.request("vCont;s:1")
    }

    pub fn set_breakpoint(&mut self, addr: u32, set: bool) -> io::Result<()> {
        let r = self.request(&format!("{}0,{addr:x},2", if set { 'Z' } else { 'z' }))?;
        if r == "OK" { Ok(()) } else { Err(proto_err(format!("breakpoint 0x{addr:08x} → {r}"))) }
    }

    /// Resume without waiting.
    pub fn cont(&mut self) -> io::Result<()> {
        self.send("vCont;c")
    }

    /// Wait for a stop reply after `cont`.
    pub fn wait_stop(&mut self, timeout: Duration) -> io::Result<Option<String>> {
        self.read_reply(Some(timeout))
    }

    /// Send ^C and wait for the stop reply.
    pub fn interrupt(&mut self) -> io::Result<String> {
        self.stream.write_all(&[0x03])?;
        self.read_reply(Some(Duration::from_secs(5)))?.ok_or_else(|| proto_err("no stop reply after interrupt"))
    }

    pub fn target_xml(&mut self) -> io::Result<String> {
        let mut xml = String::new();
        loop {
            let r = self.request(&format!("qXfer:features:read:target.xml:{:x},800", xml.len()))?;
            let (marker, body) = r.split_at(r.len().min(1));
            xml.push_str(body);
            if marker != "m" {
                return Ok(xml);
            }
        }
    }

    pub fn monitor(&mut self, cmd: &str) -> io::Result<String> {
        self.console.clear();
        self.request(&format!("qRcmd,{}", to_hex(cmd.as_bytes())))?;
        Ok(String::from_utf8_lossy(&self.console).into_owned())
    }

    pub fn detach(&mut self) -> io::Result<()> {
        let _ = self.request("D");
        Ok(())
    }
}
