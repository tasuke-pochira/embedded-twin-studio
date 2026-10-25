//! Shared helpers: firmware build and QEMU availability policy.

#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::Command;

pub fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap()
}

pub fn firmware(name: &str) -> PathBuf {
    let p = root().join("firmware/build").join(format!("{name}.elf"));
    if !p.exists() {
        let ok = Command::new("make").arg("-C").arg(root().join("firmware")).arg("-s").status().map(|s| s.success()).unwrap_or(false);
        assert!(ok, "firmware build failed; install arm-none-eabi-gcc");
    }
    p
}

/// QEMU tests are skipped (loudly) when QEMU is missing, unless
/// TWIN_REQUIRE_QEMU=1 (set in CI and the container) makes that a failure.
pub fn qemu_or_skip() -> bool {
    if twin_gdb::qemu::available(Path::new("qemu-system-arm")) {
        return true;
    }
    if std::env::var("TWIN_REQUIRE_QEMU").as_deref() == Ok("1") {
        panic!("qemu-system-arm not found but TWIN_REQUIRE_QEMU=1");
    }
    eprintln!("SKIPPED: qemu-system-arm not installed (set TWIN_REQUIRE_QEMU=1 to make this fatal)");
    false
}

pub fn which(bin: &str) -> bool {
    Command::new(bin).arg("--version").output().map(|o| o.status.success()).unwrap_or(false)
}
