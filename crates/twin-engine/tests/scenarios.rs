//! Runs every scenario in /scenarios against the demo firmware: the
//! deterministic end-to-end harness used by CI.

use std::path::PathBuf;
use std::process::Command;
use twin_engine::{Scenario, TwinSnapshot};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap()
}

fn ensure_firmware() {
    let elf = root().join("firmware/build/demo.elf");
    if !elf.exists() {
        let ok = Command::new("make").arg("-C").arg(root().join("firmware")).arg("-s").status().map(|s| s.success()).unwrap_or(false);
        assert!(ok, "firmware build failed; install arm-none-eabi-gcc (see docs/runbook.md)");
    }
}

fn run(name: &str) -> twin_engine::ScenarioReport {
    ensure_firmware();
    let path = root().join("scenarios").join(format!("{name}.toml"));
    let (s, dir) = Scenario::from_file(&path).unwrap();
    s.run(&dir).unwrap()
}

fn check(name: &str) {
    let r = run(name);
    for a in &r.assertions {
        assert!(a.passed, "{name}: {:?} failed: {}\nconsole:\n{}", a.expectation, a.detail, r.snapshot.console_tail);
    }
    assert!(r.passed);
}

#[test]
fn boot_smoke() {
    check("boot-smoke");
}

#[test]
fn brownout_recovery() {
    check("brownout-recovery");
}

#[test]
fn watchdog_hang() {
    check("watchdog-hang");
}

#[test]
fn sensor_disconnect() {
    check("sensor-disconnect");
}

#[test]
fn ram_seu() {
    check("ram-seu");
}

#[test]
fn uart_baud_drift() {
    check("uart-baud-drift");
}

#[test]
fn thermal_stress() {
    check("thermal-stress");
}

#[test]
fn every_scenario_file_is_covered() {
    let mut names: Vec<String> = std::fs::read_dir(root().join("scenarios"))
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "toml"))
        .map(|p| p.file_stem().unwrap().to_string_lossy().into_owned())
        .collect();
    names.sort();
    let src = include_str!("scenarios.rs");
    for n in names {
        assert!(src.contains(&format!("check(\"{n}\")")), "scenario {n} has no test");
    }
}

#[test]
fn snapshot_roundtrip_and_diff() {
    let a = run("boot-smoke").snapshot;
    let json = serde_json::to_string(&a).unwrap();
    let back: TwinSnapshot = serde_json::from_str(&json).unwrap();
    assert_eq!(back, a);
    assert!(a.registers.contains_key("TIM4"));
    assert!(a.power.avg_ma > 5.0, "{}", a.power.avg_ma);
    let b = run("thermal-stress").snapshot;
    let d = twin_engine::diff(&a, &b);
    let md = d.to_markdown(&a, &b);
    assert!(md.contains("| Junction temperature |"), "{md}");
    assert!(d.metrics.iter().any(|m| m.metric == "Junction temperature" && m.verdict == "worse"));
}

#[test]
fn reports_render() {
    ensure_firmware();
    let (s, dir) = Scenario::from_file(&root().join("scenarios/boot-smoke.toml")).unwrap();
    let mut twin = s.build_twin(&dir).unwrap();
    twin.advance(800 * twin_engine::PS_PER_MS);
    let csv = twin_engine::report::power_csv(&twin);
    assert!(csv.lines().count() > 100);
    let html = twin_engine::report::power_html(&twin);
    assert!(html.contains("<svg") && html.contains("Average current"));
    let svg = twin_engine::report::board_svg(&twin);
    assert!(svg.starts_with("<svg") && svg.contains("LD4"));
    let json = twin_engine::report::power_json(&twin);
    assert!(json["avg_ma"].as_f64().unwrap() > 0.0);
    // Thermal model heated the die above ambient.
    assert!(twin.thermal.junction_c > 25.0);
}
