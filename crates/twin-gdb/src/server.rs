//! GDB stub serving any [`GdbTarget`]: lets `arm-none-eabi-gdb` /
//! `gdb-multiarch` attach to the digital twin like to a hardware probe.

use crate::packet::*;
use std::io::{self, Write};
use std::net::TcpStream;
use std::time::Duration;

/// Register numbering exposed through target.xml.
pub const NUM_REGS: usize = 23;
pub const REG_XPSR: usize = 16;

pub const TARGET_XML: &str = r#"<?xml version="1.0"?>
<!DOCTYPE target SYSTEM "gdb-target.dtd">
<target version="1.0">
  <architecture>arm</architecture>
  <feature name="org.gnu.gdb.arm.m-profile">
    <reg name="r0" bitsize="32" regnum="0"/>
    <reg name="r1" bitsize="32"/>
    <reg name="r2" bitsize="32"/>
    <reg name="r3" bitsize="32"/>
    <reg name="r4" bitsize="32"/>
    <reg name="r5" bitsize="32"/>
    <reg name="r6" bitsize="32"/>
    <reg name="r7" bitsize="32"/>
    <reg name="r8" bitsize="32"/>
    <reg name="r9" bitsize="32"/>
    <reg name="r10" bitsize="32"/>
    <reg name="r11" bitsize="32"/>
    <reg name="r12" bitsize="32"/>
    <reg name="sp" bitsize="32" type="data_ptr"/>
    <reg name="lr" bitsize="32"/>
    <reg name="pc" bitsize="32" type="code_ptr"/>
    <reg name="xpsr" bitsize="32" regnum="16"/>
  </feature>
  <feature name="org.gnu.gdb.arm.m-system">
    <reg name="msp" bitsize="32" type="data_ptr" regnum="17"/>
    <reg name="psp" bitsize="32" type="data_ptr"/>
    <reg name="primask" bitsize="32"/>
    <reg name="basepri" bitsize="32"/>
    <reg name="faultmask" bitsize="32"/>
    <reg name="control" bitsize="32"/>
  </feature>
</target>
"#;

/// Why the target stopped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StopEvent {
    /// SIGTRAP: breakpoint or single-step complete.
    Trap,
    /// SIGINT: halted on request.
    Interrupted,
    /// Program exited (semihosting) with code.
    Exited(u8),
    /// Core locked up (reported as SIGSEGV).
    Fault,
}

impl StopEvent {
    fn reply(&self) -> String {
        match self {
            StopEvent::Trap => "T05thread:01;".into(),
            StopEvent::Interrupted => "T02thread:01;".into(),
            StopEvent::Exited(c) => format!("W{c:02x}"),
            StopEvent::Fault => "T0bthread:01;".into(),
        }
    }
}

pub trait GdbTarget {
    fn read_registers(&mut self) -> [u32; NUM_REGS];
    fn write_register(&mut self, n: usize, value: u32);
    fn read_memory(&mut self, addr: u32, len: usize) -> Option<Vec<u8>>;
    fn write_memory(&mut self, addr: u32, data: &[u8]) -> bool;
    fn step(&mut self) -> StopEvent;
    /// Start running; stops are reported through `poll_stop`.
    fn resume(&mut self);
    fn poll_stop(&mut self) -> Option<StopEvent>;
    fn halt(&mut self) -> StopEvent;
    fn set_breakpoint(&mut self, addr: u32, set: bool);
    /// `monitor <cmd>`; returns console text.
    fn monitor(&mut self, cmd: &str) -> String;
    fn attached(&mut self, _on: bool) {}
}

struct Session<'a, T: GdbTarget> {
    target: &'a mut T,
    stream: TcpStream,
    reader: PacketReader,
    no_ack: bool,
}

impl<T: GdbTarget> Session<'_, T> {
    fn send(&mut self, payload: &str) -> io::Result<()> {
        send_packet(&mut self.stream, payload.as_bytes())
    }

    /// Next packet, answering acks; `None` on disconnect.
    fn next_packet(&mut self) -> io::Result<Option<Vec<u8>>> {
        loop {
            match self.reader.poll() {
                Some(Incoming::Packet(p)) => {
                    if !self.no_ack {
                        self.stream.write_all(b"+")?;
                    }
                    return Ok(Some(p));
                }
                Some(Incoming::Nack) => {
                    if !self.no_ack {
                        self.stream.write_all(b"-")?;
                    }
                }
                Some(_) => {}
                None => {
                    if self.reader.fill(&mut self.stream)? == 0 {
                        return Ok(None);
                    }
                }
            }
        }
    }

    /// Run until a stop or a ^C from the client.
    fn run_until_stop(&mut self) -> io::Result<StopEvent> {
        self.target.resume();
        self.stream.set_read_timeout(Some(Duration::from_millis(15)))?;
        let result = loop {
            if let Some(ev) = self.target.poll_stop() {
                break ev;
            }
            match self.reader.fill(&mut self.stream) {
                Ok(0) => {
                    self.stream.set_read_timeout(None)?;
                    return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "client disconnected"));
                }
                Ok(_) => {
                    if self.reader.buf_has_interrupt() {
                        break self.target.halt();
                    }
                }
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {}
                Err(e) => return Err(e),
            }
        };
        self.stream.set_read_timeout(None)?;
        Ok(result)
    }

    fn handle(&mut self, pkt: &[u8]) -> io::Result<bool> {
        let s = String::from_utf8_lossy(pkt).into_owned();
        let reply: String = match s.as_bytes().first().copied() {
            Some(b'?') => "S05".into(),
            Some(b'g') => self.target.read_registers().iter().map(|r| hex_u32_le(*r)).collect(),
            Some(b'G') => {
                let data = &s[1..];
                for i in 0..NUM_REGS.min(data.len() / 8) {
                    if let Some(v) = parse_hex_u32_le(&data[8 * i..8 * i + 8]) {
                        self.target.write_register(i, v);
                    }
                }
                "OK".into()
            }
            Some(b'p') => match usize::from_str_radix(&s[1..], 16) {
                Ok(n) if n < NUM_REGS => hex_u32_le(self.target.read_registers()[n]),
                _ => "E00".into(),
            },
            Some(b'P') => {
                let (n, v) = s[1..].split_once('=').unwrap_or(("", ""));
                match (usize::from_str_radix(n, 16), parse_hex_u32_le(v)) {
                    (Ok(n), Some(v)) if n < NUM_REGS => {
                        self.target.write_register(n, v);
                        "OK".into()
                    }
                    _ => "E00".into(),
                }
            }
            Some(b'm') => {
                let (a, l) = s[1..].split_once(',').unwrap_or(("", ""));
                match (u32::from_str_radix(a, 16), usize::from_str_radix(l, 16)) {
                    (Ok(a), Ok(l)) => match self.target.read_memory(a, l.min(0x4000)) {
                        Some(d) => to_hex(&d),
                        None => "E01".into(),
                    },
                    _ => "E00".into(),
                }
            }
            Some(b'M') => {
                let (head, data) = s[1..].split_once(':').unwrap_or(("", ""));
                let (a, _) = head.split_once(',').unwrap_or(("", ""));
                match (u32::from_str_radix(a, 16), from_hex(data)) {
                    (Ok(a), Some(d)) if self.target.write_memory(a, &d) => "OK".into(),
                    _ => "E01".into(),
                }
            }
            Some(b'X') => {
                let colon = pkt.iter().position(|&b| b == b':').unwrap_or(pkt.len());
                let head = String::from_utf8_lossy(&pkt[1..colon]).into_owned();
                let (a, _) = head.split_once(',').unwrap_or(("", ""));
                let data = unescape(pkt.get(colon + 1..).unwrap_or(&[]));
                match u32::from_str_radix(a, 16) {
                    Ok(_) if data.is_empty() => "OK".into(),
                    Ok(a) if self.target.write_memory(a, &data) => "OK".into(),
                    _ => "E01".into(),
                }
            }
            Some(b'c') => {
                if s.len() > 1
                    && let Ok(a) = u32::from_str_radix(&s[1..], 16)
                {
                    self.target.write_register(15, a);
                }
                self.run_until_stop()?.reply()
            }
            Some(b's') => self.target.step().reply(),
            Some(b'Z') | Some(b'z') => {
                let set = pkt[0] == b'Z';
                let parts: Vec<&str> = s[1..].split(',').collect();
                match (parts.first(), parts.get(1).and_then(|a| u32::from_str_radix(a, 16).ok())) {
                    (Some(&"0"), Some(a)) | (Some(&"1"), Some(a)) => {
                        self.target.set_breakpoint(a, set);
                        "OK".into()
                    }
                    _ => String::new(), // watchpoints unsupported
                }
            }
            Some(b'H') => "OK".into(),
            Some(b'T') => "OK".into(),
            Some(b'k') => return Ok(false),
            Some(b'D') => {
                self.send("OK")?;
                return Ok(false);
            }
            Some(b'q') | Some(b'Q') | Some(b'v') => match self.query(&s)? {
                Some(r) => r,
                None => return Ok(true),
            },
            _ => String::new(),
        };
        self.send(&reply)?;
        Ok(true)
    }

    /// Answer q/Q/v packets. `None` means the reply was already sent.
    fn query(&mut self, s: &str) -> io::Result<Option<String>> {
        Ok(Some(if s.starts_with("qSupported") {
            "PacketSize=4000;qXfer:features:read+;vContSupported+;swbreak+;hwbreak+;QStartNoAckMode+".into()
        } else if s == "QStartNoAckMode" {
            self.send("OK")?;
            self.no_ack = true;
            return Ok(None);
        } else if let Some(rest) = s.strip_prefix("qXfer:features:read:target.xml:") {
            let (off, len) = rest.split_once(',').unwrap_or(("0", "0"));
            let off = usize::from_str_radix(off, 16).unwrap_or(0);
            let len = usize::from_str_radix(len, 16).unwrap_or(0);
            let xml = TARGET_XML.as_bytes();
            if off >= xml.len() {
                "l".into()
            } else {
                let end = (off + len).min(xml.len());
                let marker = if end == xml.len() { "l" } else { "m" };
                format!("{marker}{}", String::from_utf8_lossy(&xml[off..end]))
            }
        } else if s == "qAttached" {
            "1".into()
        } else if s == "qC" {
            "QC1".into()
        } else if s == "qfThreadInfo" {
            "m1".into()
        } else if s == "qsThreadInfo" {
            "l".into()
        } else if s.starts_with("qSymbol") {
            "OK".into()
        } else if let Some(hex) = s.strip_prefix("qRcmd,") {
            let cmd = from_hex(hex).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
            let out = self.target.monitor(cmd.trim());
            if !out.is_empty() {
                self.send(&format!("O{}", to_hex(out.as_bytes())))?;
            }
            "OK".into()
        } else if s == "vCont?" {
            "vCont;c;C;s;S".into()
        } else if let Some(actions) = s.strip_prefix("vCont;") {
            let first = actions.split(';').next().unwrap_or("");
            if first.starts_with('s') || first.starts_with('S') { self.target.step().reply() } else { self.run_until_stop()?.reply() }
        } else if s.starts_with("vKill") {
            "OK".into()
        } else {
            String::new()
        }))
    }
}

impl PacketReader {
    /// Consume a pending interrupt byte if one is buffered.
    pub fn buf_has_interrupt(&mut self) -> bool {
        while let Some(item) = self.poll() {
            if item == Incoming::Interrupt {
                return true;
            }
        }
        false
    }
}

/// Serve one GDB client until it detaches or disconnects.
pub fn serve<T: GdbTarget>(target: &mut T, stream: TcpStream) -> io::Result<()> {
    stream.set_nodelay(true)?;
    target.attached(true);
    let mut s = Session { target, stream, reader: PacketReader::new(), no_ack: false };
    let result = (|| {
        while let Some(pkt) = s.next_packet()? {
            if !s.handle(&pkt)? {
                break;
            }
        }
        Ok(())
    })();
    s.target.attached(false);
    result
}
