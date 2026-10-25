//! The twin's GDB stub, exercised by the crate's RSP client and by a real
//! gdb-multiarch in batch mode.

mod common;

use common::*;
use std::net::TcpListener;
use std::time::Duration;
use twin_core::{BoardConfig, FirmwareImage, Machine};
use twin_gdb::RspClient;
use twin_gdb::machine_target::MachineTarget;

fn spawn_stub(name: &str) -> (u16, std::thread::JoinHandle<Machine>) {
    let elf = firmware(name);
    let img = FirmwareImage::parse(&std::fs::read(&elf).unwrap(), 0x0800_0000).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let h = std::thread::spawn(move || {
        let mut m = Machine::new(&BoardConfig::default_board(), 1);
        m.load(img).unwrap();
        let (stream, _) = listener.accept().unwrap();
        twin_gdb::serve(&mut MachineTarget::new(&mut m), stream).unwrap();
        m
    });
    (port, h)
}

#[test]
fn client_drives_twin_stub() {
    let (port, h) = spawn_stub("demo");
    let mut c = RspClient::connect(&format!("127.0.0.1:{port}"), Duration::from_secs(5)).unwrap();
    assert!(c.target_xml().unwrap().contains("org.gnu.gdb.arm.m-profile"));
    let regs = c.read_registers().unwrap();
    assert_eq!(regs.len(), 23);
    assert_eq!(regs[13], 0x2002_0000, "initial MSP from vector table");
    // Vector table word 1 is the reset handler address (Thumb bit set).
    let reset = c.read_u32(0x0800_0004).unwrap();
    assert_eq!(regs[15], reset & !1);
    // Break at main and continue.
    let elf = std::fs::read(firmware("demo")).unwrap();
    let main = FirmwareImage::parse(&elf, 0).unwrap().symbol("main").unwrap().addr;
    c.set_breakpoint(main, true).unwrap();
    c.cont().unwrap();
    let stop = c.wait_stop(Duration::from_secs(10)).unwrap().expect("stop reply");
    assert!(stop.starts_with("T05"), "{stop}");
    assert_eq!(c.read_register(15).unwrap(), main);
    // Step a few instructions and poke memory.
    for _ in 0..3 {
        assert!(c.step().unwrap().starts_with("T05"));
    }
    c.write_memory(0x2000_1000, &[1, 2, 3, 4]).unwrap();
    assert_eq!(c.read_memory(0x2000_1000, 4).unwrap(), vec![1, 2, 3, 4]);
    assert!(c.monitor("info").unwrap().contains("pc=0x"));
    // Run free, then interrupt.
    c.set_breakpoint(main, false).unwrap();
    c.cont().unwrap();
    std::thread::sleep(Duration::from_millis(200));
    assert!(c.interrupt().unwrap().starts_with("T02"));
    c.detach().unwrap();
    let m = h.join().unwrap();
    assert!(m.time_ps() > 0);
}

#[test]
fn real_gdb_batch_session() {
    if !which("gdb-multiarch") {
        eprintln!("SKIPPED: gdb-multiarch not installed");
        return;
    }
    let (port, h) = spawn_stub("demo");
    let elf = firmware("demo");
    let out = std::process::Command::new("gdb-multiarch")
        .args(["-nx", "-batch", "-ex", "set pagination off"])
        .args(["-ex", &format!("target remote 127.0.0.1:{port}")])
        .args([
            "-ex",
            "break clock_init",
            "-ex",
            "continue",
            "-ex",
            "bt",
            "-ex",
            "info registers pc sp",
            "-ex",
            "x/2wx 0x08000000",
            "-ex",
            "detach",
        ])
        .arg(&elf)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    h.join().unwrap();
    assert!(text.contains("Breakpoint 1, clock_init"), "{text}");
    assert!(text.contains("main ()"), "backtrace through main expected:\n{text}");
    assert!(text.contains("0x20020000"), "{text}");
}
