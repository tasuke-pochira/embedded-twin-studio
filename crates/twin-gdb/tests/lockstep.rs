//! Differential lockstep verification of the twin's Cortex-M4 core against
//! QEMU: both execute firmware/cputest one instruction at a time and every
//! core register plus the NZCVQ flags must agree after every step.

mod common;

use common::*;
use twin_core::cpu::Cpu;
use twin_core::cpu::instr::Instr;
use twin_core::{BoardConfig, FirmwareImage, Machine};
use twin_gdb::qemu::{QemuInstance, QemuOptions};

const FLAG_MASK: u32 = 0xF800_0000; // N Z C V Q

#[test]
fn cputest_lockstep_against_qemu() {
    if !qemu_or_skip() {
        return;
    }
    let elf = firmware("cputest");
    let qemu = QemuInstance::launch(&elf, &QemuOptions::default()).unwrap();
    let mut q = qemu.connect().unwrap();

    let img = FirmwareImage::parse(&std::fs::read(&elf).unwrap(), 0x0800_0000).unwrap();
    let mut m = Machine::new(&BoardConfig::default_board(), 1);
    m.load(img).unwrap();

    let first = q.read_registers().unwrap();
    assert_eq!(first.len(), 17, "QEMU g-packet layout changed");
    // Reset flags are architecturally UNKNOWN: adopt QEMU's.
    m.cpu.set_apsr_nzcvq(first[16]);

    let mut steps = 0u64;
    loop {
        let qr = q.read_registers().unwrap();
        let tr = m.cpu.regs();
        let mismatch = (0..16)
            .find(|&i| qr[i] != tr.r[i])
            .map(|i| format!("r{i}"))
            .or_else(|| ((qr[16] & FLAG_MASK) != (tr.xpsr & FLAG_MASK)).then(|| "flags".to_string()));
        if let Some(what) = mismatch {
            let pc = tr.r[15];
            let text = Cpu::peek_instr(&mut m.soc, pc).map(|(i, _)| i.disasm(pc)).unwrap_or_default();
            panic!(
                "divergence in {what} after {steps} steps\n  twin pc=0x{pc:08x} next: {text}\n  qemu: {qr:08x?}\n  twin: {:08x?} xpsr={:08x}",
                tr.r, tr.xpsr
            );
        }
        // Stop at the first semihosting call: results are reported after this.
        if let Some((Instr::Bkpt(0xAB), _)) = Cpu::peek_instr(&mut m.soc, tr.r[15]) {
            break;
        }
        q.step().unwrap();
        m.step();
        steps += 1;
        assert!(steps < 3_000_000, "runaway");
    }
    eprintln!("lockstep: {steps} instructions identical");
    assert!(steps > 50_000, "cputest too short: {steps}");
}
