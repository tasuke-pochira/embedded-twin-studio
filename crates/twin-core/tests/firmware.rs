//! End-to-end tests running the real firmware images on the twin.

mod common;

use common::*;
use twin_core::StopReason;
use twin_core::periph::rcc::ResetCause;

/// Reference output produced by QEMU 10.2 (netduinoplus2, -semihosting) for
/// firmware/cputest; regenerate with `make qemu-reference`.
const QEMU_REFERENCE: &str = "crc32=7aa94ad0
sieve=012b3a3a
sort=5926b0f1
div64=d5d9ec43
div32=ad87da36
bitfield=4a065a8c
dsp=0af86fc4
switch=5f219981
calls=da601d19
memory=481606fa
svc=00003333
cputest: done
";

#[test]
fn cputest_matches_qemu_reference() {
    let mut m = machine_with("cputest", 1);
    let r = m.run_for_ps(2000 * MS);
    assert_eq!(r, StopReason::Exit { code: 0 }, "diagnostics: {:#?}", m.soc.trace.all_diagnostics);
    let out = String::from_utf8_lossy(&m.soc.trace.semihost_out).into_owned();
    assert_eq!(out, QEMU_REFERENCE);
}

#[test]
fn demo_boots_and_reports_telemetry() {
    let mut m = machine_with("demo", 7);
    m.run_for_ps(1200 * MS);
    let text = console_text(&mut m);
    assert!(text.contains("TwinBoard-F407 demo v1.0.0 reset=power-on"), "console:\n{text}");
    assert!(text.contains("lis3dsh: ok"), "console:\n{text}");
    assert!(text.contains("ready."), "console:\n{text}");
    let telemetry: Vec<&str> = text.lines().filter(|l| l.starts_with("T=")).collect();
    assert!(telemetry.len() >= 2, "expected telemetry lines, got:\n{text}");
    let last = telemetry.last().unwrap();
    assert!(last.contains("tmp102=25.00C"), "{last}");
    assert!(last.contains("vdd=3"), "{last}");
    assert!(last.contains("acc=0,0,1000"), "{last}");
    // Clock tree reached 168 MHz and the core spent most time asleep in WFI.
    assert_eq!(m.soc.clocks.hclk, 168_000_000);
    assert!(m.soc.stats.sleep_cycles > m.cycles() / 2, "sleep {} of {}", m.soc.stats.sleep_cycles, m.cycles());
    let errors: Vec<_> = m.soc.trace.all_diagnostics.iter().filter(|d| d.severity == twin_core::trace::Severity::Error).collect();
    assert!(errors.is_empty(), "{errors:#?}");
}

#[test]
fn demo_led_pwm_is_visible_on_pins() {
    let mut m = machine_with("demo", 7);
    m.run_for_ps(300 * MS);
    m.soc.trace.edges.clear();
    m.run_for_ps(20 * MS);
    // PD12..PD15 toggle at the 1 kHz PWM rate.
    let pd12 = m.soc.trace.edges.iter().filter(|e| e.port == 3 && e.pin == 12).count();
    assert!(pd12 >= 20, "PD12 edges in 20 ms: {pd12}");
    let leds = m.soc.devices.leds.clone();
    let duties: Vec<f64> = leds.iter().map(|l| m.soc.led_duty(l)).collect();
    assert!(duties.iter().all(|d| (0.0..=1.0).contains(d)));
}

#[test]
fn demo_shell_commands_and_button() {
    let mut m = machine_with("demo", 7);
    m.run_for_ps(400 * MS);
    console_text(&mut m);
    assert!(m.soc.console_send("VCP", b"m"));
    m.run_for_ps(50 * MS);
    assert!(console_text(&mut m).contains("mode -> tilt"));
    m.soc.set_button("B1", true);
    m.run_for_ps(30 * MS);
    m.soc.set_button("B1", false);
    m.run_for_ps(30 * MS);
    assert!(console_text(&mut m).contains("mode -> dimmer"));
}

#[test]
fn watchdog_resets_hung_firmware() {
    let mut m = machine_with("demo", 7);
    m.run_for_ps(400 * MS);
    m.soc.console_send("VCP", b"h");
    m.run_for_ps(900 * MS);
    let text = console_text(&mut m);
    assert!(text.contains("hanging"), "{text}");
    assert!(text.contains("reset=iwdg"), "{text}");
    assert!(m.resets.iter().any(|r| r.cause == ResetCause::IndependentWatchdog));
}

#[test]
fn hardfault_is_reported_and_recovers() {
    let mut m = machine_with("demo", 7);
    m.run_for_ps(400 * MS);
    m.soc.console_send("VCP", b"f");
    m.run_for_ps(400 * MS);
    let text = console_text(&mut m);
    assert!(text.contains("!! HARDFAULT pc=0x"), "{text}");
    assert!(text.contains("reset=software"), "{text}");
}

#[test]
fn ram_bitflip_is_detected_by_firmware_crc() {
    let mut m = machine_with("demo", 7);
    m.run_for_ps(400 * MS);
    let cfg = m.image.as_ref().unwrap().symbol("g_cfg").unwrap().addr;
    m.flip_bit(cfg + 4, 3).unwrap();
    m.run_for_ps(1100 * MS);
    assert!(console_text(&mut m).contains("config CRC mismatch"));
}

#[test]
fn brownout_holds_reset_then_reboots() {
    let mut m = machine_with("demo", 7);
    m.run_for_ps(300 * MS);
    m.set_vdd(1.8);
    m.run_for_ps(50 * MS);
    assert!(!m.powered);
    m.set_vdd(3.3);
    m.run_for_ps(200 * MS);
    let text = console_text(&mut m);
    assert!(text.contains("reset=brownout"), "{text}");
}

#[test]
fn runs_are_deterministic() {
    let run = || {
        let mut m = machine_with("demo", 99);
        m.soc.adc_noise_lsb = 2.0;
        m.run_for_ps(700 * MS);
        (m.cycles(), m.cpu.instr_count, console_text(&mut m))
    };
    assert_eq!(run(), run());
}
