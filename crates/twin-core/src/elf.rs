//! Firmware image loading: ELF32 (ARM, little-endian), Intel HEX and raw binary.

use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
pub struct Segment {
    pub addr: u32,
    pub data: Vec<u8>,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct Symbol {
    pub name: String,
    pub addr: u32,
    pub size: u32,
    pub is_func: bool,
}

#[derive(Clone, Debug, Serialize, Default, PartialEq, Eq)]
pub struct MemoryUsage {
    /// Bytes occupying flash (.text, .rodata, .data load image, vectors, ...).
    pub flash: u32,
    /// Static RAM (.data + .bss + other NOBITS/alloc sections in RAM).
    pub ram: u32,
    pub sections: Vec<(String, u32, u32)>,
}

#[derive(Clone, Debug, Serialize)]
pub struct FirmwareImage {
    pub format: &'static str,
    pub entry: u32,
    pub segments: Vec<Segment>,
    pub symbols: Vec<Symbol>,
    pub usage: MemoryUsage,
}

#[derive(Debug, PartialEq, Eq)]
pub struct LoadError(pub String);

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for LoadError {}

fn err<T>(msg: impl Into<String>) -> Result<T, LoadError> {
    Err(LoadError(msg.into()))
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn u16(&self, off: usize) -> Result<u16, LoadError> {
        self.0.get(off..off + 2).map(|b| u16::from_le_bytes([b[0], b[1]])).ok_or_else(|| LoadError("truncated ELF".into()))
    }
    fn u32(&self, off: usize) -> Result<u32, LoadError> {
        self.0
            .get(off..off + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .ok_or_else(|| LoadError("truncated ELF".into()))
    }
    fn bytes(&self, off: usize, len: usize) -> Result<&[u8], LoadError> {
        self.0.get(off..off + len).ok_or_else(|| LoadError("ELF segment out of bounds".into()))
    }
}

fn cstr(data: &[u8], off: usize) -> String {
    let end = data[off.min(data.len())..].iter().position(|&b| b == 0).map(|p| off + p).unwrap_or(data.len());
    String::from_utf8_lossy(&data[off.min(data.len())..end]).into_owned()
}

impl FirmwareImage {
    /// Detect the format from content and parse.
    pub fn parse(data: &[u8], base_for_bin: u32) -> Result<FirmwareImage, LoadError> {
        if data.starts_with(b"\x7fELF") {
            Self::parse_elf(data)
        } else if data.first() == Some(&b':') {
            Self::parse_ihex(data)
        } else {
            Ok(Self::from_bin(data, base_for_bin))
        }
    }

    pub fn from_bin(data: &[u8], base: u32) -> FirmwareImage {
        let entry = if data.len() >= 8 { u32::from_le_bytes([data[4], data[5], data[6], data[7]]) } else { base };
        FirmwareImage {
            format: "bin",
            entry,
            segments: vec![Segment { addr: base, data: data.to_vec() }],
            symbols: vec![],
            usage: MemoryUsage { flash: data.len() as u32, ram: 0, sections: vec![] },
        }
    }

    pub fn parse_elf(data: &[u8]) -> Result<FirmwareImage, LoadError> {
        let r = Reader(data);
        if data.len() < 52 || data[4] != 1 {
            return err("only 32-bit ELF files are supported");
        }
        if data[5] != 1 {
            return err("only little-endian ELF files are supported");
        }
        if r.u16(18)? != 40 {
            return err(format!("ELF machine {} is not ARM (40)", r.u16(18)?));
        }
        let entry = r.u32(24)?;
        let phoff = r.u32(28)? as usize;
        let shoff = r.u32(32)? as usize;
        let phentsize = r.u16(42)? as usize;
        let phnum = r.u16(44)? as usize;
        let shentsize = r.u16(46)? as usize;
        let shnum = r.u16(48)? as usize;
        let shstrndx = r.u16(50)? as usize;

        let mut segments = Vec::new();
        for i in 0..phnum {
            let ph = phoff + i * phentsize;
            let p_type = r.u32(ph)?;
            if p_type != 1 {
                continue; // PT_LOAD only
            }
            let offset = r.u32(ph + 4)? as usize;
            let paddr = r.u32(ph + 12)?;
            let filesz = r.u32(ph + 16)? as usize;
            if filesz == 0 {
                continue;
            }
            segments.push(Segment { addr: paddr, data: r.bytes(offset, filesz)?.to_vec() });
        }
        if segments.is_empty() {
            return err("ELF has no loadable segments");
        }

        let mut symbols = Vec::new();
        let mut usage = MemoryUsage::default();
        if shoff != 0 && shnum > 0 {
            let sh = |i: usize| shoff + i * shentsize;
            let shstr_off = if shstrndx < shnum { r.u32(sh(shstrndx) + 16)? as usize } else { 0 };
            for i in 0..shnum {
                let base = sh(i);
                let name = cstr(data, shstr_off + r.u32(base)? as usize);
                let sh_type = r.u32(base + 4)?;
                let flags = r.u32(base + 8)?;
                let addr = r.u32(base + 12)?;
                let size = r.u32(base + 20)?;
                const SHF_ALLOC: u32 = 2;
                if flags & SHF_ALLOC != 0 && size > 0 {
                    usage.sections.push((name.clone(), addr, size));
                    let in_ram = (0x1000_0000..0x1001_0000).contains(&addr) || (0x2000_0000..0x2002_0000).contains(&addr);
                    if in_ram {
                        usage.ram += size;
                        if sh_type != 8 {
                            usage.flash += size; // .data has a load image in flash
                        }
                    } else {
                        usage.flash += size;
                    }
                }
                if sh_type == 2 {
                    // SHT_SYMTAB
                    let off = r.u32(base + 16)? as usize;
                    let link = r.u32(base + 24)? as usize;
                    let entsize = r.u32(base + 36)?.max(16) as usize;
                    let str_off = r.u32(sh(link) + 16)? as usize;
                    for s in 0..(size as usize / entsize) {
                        let e = off + s * entsize;
                        let st_name = r.u32(e)? as usize;
                        let value = r.u32(e + 4)?;
                        let st_size = r.u32(e + 8)?;
                        let info = data.get(e + 12).copied().unwrap_or(0);
                        let ty = info & 0xF;
                        if (ty == 1 || ty == 2) && st_name != 0 {
                            let name = cstr(data, str_off + st_name);
                            if name.starts_with('$') {
                                continue;
                            }
                            symbols.push(Symbol { name, addr: value & !1, size: st_size, is_func: ty == 2 });
                        }
                    }
                }
            }
        }
        symbols.sort_by_key(|s| (s.addr, s.name.clone()));
        symbols.dedup_by(|a, b| a.addr == b.addr && a.name == b.name);
        Ok(FirmwareImage { format: "elf", entry, segments, symbols, usage })
    }

    pub fn parse_ihex(data: &[u8]) -> Result<FirmwareImage, LoadError> {
        let text = std::str::from_utf8(data).map_err(|_| LoadError("Intel HEX is not valid ASCII".into()))?;
        let mut upper: u32 = 0;
        let mut entry = 0;
        let mut segments: Vec<Segment> = Vec::new();
        for (lineno, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let hex = line.strip_prefix(':').ok_or_else(|| LoadError(format!("line {}: missing ':'", lineno + 1)))?;
            let bytes: Vec<u8> = (0..hex.len() / 2)
                .map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16))
                .collect::<Result<_, _>>()
                .map_err(|_| LoadError(format!("line {}: bad hex digit", lineno + 1)))?;
            if bytes.len() < 5 || bytes.len() != bytes[0] as usize + 5 {
                return err(format!("line {}: bad record length", lineno + 1));
            }
            if bytes.iter().fold(0u8, |a, b| a.wrapping_add(*b)) != 0 {
                return err(format!("line {}: checksum mismatch", lineno + 1));
            }
            let len = bytes[0] as usize;
            let off = u16::from_be_bytes([bytes[1], bytes[2]]) as u32;
            let payload = &bytes[4..4 + len];
            match bytes[3] {
                0 => {
                    let addr = upper + off;
                    match segments.last_mut() {
                        Some(s) if s.addr + s.data.len() as u32 == addr => s.data.extend_from_slice(payload),
                        _ => segments.push(Segment { addr, data: payload.to_vec() }),
                    }
                }
                1 => break,
                2 => upper = (u16::from_be_bytes([payload[0], payload[1]]) as u32) << 4,
                4 => upper = (u16::from_be_bytes([payload[0], payload[1]]) as u32) << 16,
                3 | 5 => entry = u32::from_be_bytes([payload[0], payload[1], payload[2], payload[3]]),
                t => return err(format!("line {}: unsupported record type {t}", lineno + 1)),
            }
        }
        let flash = segments.iter().map(|s| s.data.len() as u32).sum();
        Ok(FirmwareImage { format: "ihex", entry, segments, symbols: vec![], usage: MemoryUsage { flash, ram: 0, sections: vec![] } })
    }

    /// Symbol containing `addr`, returned as (name, offset).
    pub fn symbolize(&self, addr: u32) -> Option<(&str, u32)> {
        let idx = self.symbols.partition_point(|s| s.addr <= addr);
        self.symbols[..idx]
            .iter()
            .rev()
            .find(|s| s.is_func && (addr < s.addr + s.size.max(1)))
            .map(|s| (s.name.as_str(), addr - s.addr))
    }

    pub fn symbol(&self, name: &str) -> Option<&Symbol> {
        self.symbols.iter().find(|s| s.name == name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ihex_roundtrip() {
        let hex = ":020000040800F2\n:0400000000100020CC\n:04000400B50100083A\n:00000001FF\n";
        let img = FirmwareImage::parse(hex.as_bytes(), 0).unwrap();
        assert_eq!(img.segments.len(), 1);
        assert_eq!(img.segments[0].addr, 0x0800_0000);
        assert_eq!(img.segments[0].data, vec![0x00, 0x10, 0x00, 0x20, 0xB5, 0x01, 0x00, 0x08]);
    }

    #[test]
    fn rejects_non_arm_elf() {
        let mut elf = vec![0u8; 64];
        elf[..4].copy_from_slice(b"\x7fELF");
        elf[4] = 1;
        elf[5] = 1;
        elf[18] = 62; // x86-64
        assert!(FirmwareImage::parse(&elf, 0).is_err());
    }
}
