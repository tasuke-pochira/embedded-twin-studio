//! Shared helpers for firmware-level integration tests.

use std::path::PathBuf;
use std::process::Command;
use std::sync::Once;
use twin_core::{BoardConfig, FirmwareImage, Machine};

pub fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap()
}

static BUILD: Once = Once::new();

/// Path to a firmware ELF, building the firmware tree once if needed.
pub fn firmware(name: &str) -> PathBuf {
    let root = repo_root();
    BUILD.call_once(|| {
        let status = Command::new("make").arg("-C").arg(root.join("firmware")).arg("-s").status();
        match status {
            Ok(s) if s.success() => {}
            other => panic!(
                "building firmware failed ({other:?}); install arm-none-eabi-gcc or run `make firmware` (see docs/runbook.md)"
            ),
        }
    });
    let p = root.join("firmware/build").join(format!("{name}.elf"));
    assert!(p.exists(), "{} missing after build", p.display());
    p
}

pub fn machine_with(name: &str, seed: u64) -> Machine {
    let elf = std::fs::read(firmware(name)).unwrap();
    let img = FirmwareImage::parse(&elf, 0x0800_0000).unwrap();
    let mut m = Machine::new(&BoardConfig::default_board(), seed);
    m.load(img).unwrap();
    m
}

pub fn console_text(m: &mut Machine) -> String {
    let bytes: Vec<u8> = m.soc.trace.console_out.drain(..).map(|(_, b)| b).collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

pub const MS: u64 = 1_000_000_000;
