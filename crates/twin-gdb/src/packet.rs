//! GDB Remote Serial Protocol framing: `$payload#cs`, acks, escaping,
//! run-length decoding and the 0x03 interrupt byte.

use std::io::{self, Read, Write};

pub fn checksum(data: &[u8]) -> u8 {
    data.iter().fold(0u8, |a, b| a.wrapping_add(*b))
}

/// Escape `$ # } *` for transmission (RSP binary escaping).
pub fn escape(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    for &b in data {
        if matches!(b, b'$' | b'#' | b'}' | b'*') {
            out.push(b'}');
            out.push(b ^ 0x20);
        } else {
            out.push(b);
        }
    }
    out
}

/// Undo binary escaping (used by `X` packets).
pub fn unescape(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut it = data.iter();
    while let Some(&b) = it.next() {
        if b == b'}' {
            if let Some(&n) = it.next() {
                out.push(n ^ 0x20);
            }
        } else {
            out.push(b);
        }
    }
    out
}

/// Expand run-length encoding (`X*n` repeats X n-29 more times).
pub fn rle_decode(data: &[u8]) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::with_capacity(data.len());
    let mut i = 0;
    while i < data.len() {
        if data[i] == b'*' && i + 1 < data.len() {
            if let Some(&last) = out.last() {
                let n = data[i + 1].saturating_sub(29) as usize;
                out.extend(std::iter::repeat_n(last, n));
            }
            i += 2;
        } else {
            out.push(data[i]);
            i += 1;
        }
    }
    out
}

pub fn frame(payload: &[u8]) -> Vec<u8> {
    let body = escape(payload);
    let mut out = Vec::with_capacity(body.len() + 4);
    out.push(b'$');
    out.extend_from_slice(&body);
    out.push(b'#');
    out.extend_from_slice(format!("{:02x}", checksum(&body)).as_bytes());
    out
}

pub fn to_hex(data: &[u8]) -> String {
    let mut s = String::with_capacity(data.len() * 2);
    for b in data {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

pub fn from_hex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len() / 2).map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()).collect()
}

/// Little-endian 32-bit register as 8 hex digits.
pub fn hex_u32_le(v: u32) -> String {
    to_hex(&v.to_le_bytes())
}

pub fn parse_hex_u32_le(s: &str) -> Option<u32> {
    let b = from_hex(s)?;
    (b.len() == 4).then(|| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// Something read from the wire.
#[derive(Debug, PartialEq, Eq)]
pub enum Incoming {
    Packet(Vec<u8>),
    Interrupt,
    Ack,
    Nack,
}

/// Buffered packet reader over any byte stream.
pub struct PacketReader {
    buf: Vec<u8>,
}

impl Default for PacketReader {
    fn default() -> Self {
        Self::new()
    }
}

impl PacketReader {
    pub fn new() -> Self {
        PacketReader { buf: Vec::new() }
    }

    /// Try to extract one item from the buffered data.
    pub fn poll(&mut self) -> Option<Incoming> {
        loop {
            let first = *self.buf.first()?;
            match first {
                0x03 => {
                    self.buf.remove(0);
                    return Some(Incoming::Interrupt);
                }
                b'+' => {
                    self.buf.remove(0);
                    return Some(Incoming::Ack);
                }
                b'-' => {
                    self.buf.remove(0);
                    return Some(Incoming::Nack);
                }
                b'$' => {
                    let hash = self.buf.iter().position(|&b| b == b'#')?;
                    if self.buf.len() < hash + 3 {
                        return None;
                    }
                    let body = self.buf[1..hash].to_vec();
                    let cs = std::str::from_utf8(&self.buf[hash + 1..hash + 3]).ok().and_then(|s| u8::from_str_radix(s, 16).ok());
                    self.buf.drain(..hash + 3);
                    if cs != Some(checksum(&body)) {
                        return Some(Incoming::Nack);
                    }
                    return Some(Incoming::Packet(rle_decode(&body)));
                }
                _ => {
                    self.buf.remove(0); // line noise
                }
            }
        }
    }

    /// Read more bytes from `r` into the buffer. Returns 0 on EOF.
    pub fn fill<R: Read>(&mut self, r: &mut R) -> io::Result<usize> {
        let mut tmp = [0u8; 4096];
        let n = r.read(&mut tmp)?;
        self.buf.extend_from_slice(&tmp[..n]);
        Ok(n)
    }
}

pub fn send_packet<W: Write>(w: &mut W, payload: &[u8]) -> io::Result<()> {
    w.write_all(&frame(payload))?;
    w.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn framing_and_parsing() {
        let f = frame(b"OK");
        assert_eq!(f, b"$OK#9a");
        let mut r = PacketReader::new();
        r.buf.extend_from_slice(b"+$m0,4#fd\x03$bad#00");
        assert_eq!(r.poll(), Some(Incoming::Ack));
        assert_eq!(r.poll(), Some(Incoming::Packet(b"m0,4".to_vec())));
        assert_eq!(r.poll(), Some(Incoming::Interrupt));
        assert_eq!(r.poll(), Some(Incoming::Nack));
        assert_eq!(r.poll(), None);
    }

    #[test]
    fn escaping_and_rle() {
        let raw = b"a$b#c}d*e";
        assert_eq!(unescape(&escape(raw)), raw.to_vec());
        // "0* " = '0' repeated 1 + (32-29) = 4 times
        assert_eq!(rle_decode(b"0* "), b"0000".to_vec());
        assert_eq!(hex_u32_le(0x0800_0101), "01010008");
        assert_eq!(parse_hex_u32_le("01010008"), Some(0x0800_0101));
    }
}
