//! Headless subcommands: CI runs, scenarios, snapshot diffs, disassembly,
//! standalone GDB server, QEMU inspection and board info.

use anyhow::{Context, Result, bail};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;
use twin_core::{BoardConfig, FirmwareImage, Machine};
use twin_engine::report;
use twin_engine::{PS_PER_MS, Scenario, ScenarioReport, Twin, TwinOptions, TwinSnapshot};

pub fn load_board(path: Option<&Path>) -> Result<BoardConfig> {
    match path {
        Some(p) => {
            let text = std::fs::read_to_string(p).with_context(|| format!("reading board file {}", p.display()))?;
            Ok(BoardConfig::from_toml(&text)?)
        }
        None => Ok(BoardConfig::default_board()),
    }
}

fn write_artifacts(out: &Path, twin: &mut Twin) -> Result<TwinSnapshot> {
    std::fs::create_dir_all(out).with_context(|| format!("creating {}", out.display()))?;
    let snap = TwinSnapshot::capture(twin);
    std::fs::write(out.join("snapshot.json"), serde_json::to_string_pretty(&snap)?)?;
    std::fs::write(out.join("power.csv"), report::power_csv(twin))?;
    std::fs::write(out.join("power.json"), serde_json::to_string_pretty(&report::power_json(twin))?)?;
    std::fs::write(out.join("power.html"), report::power_html(twin))?;
    std::fs::write(out.join("board.svg"), report::board_svg(twin))?;
    std::fs::write(out.join("console.log"), twin.recorder.console_text())?;
    Ok(snap)
}

fn print_summary(snap: &TwinSnapshot) {
    println!("board        {}", snap.board);
    println!("firmware     {} ({})", snap.firmware.as_deref().unwrap_or("-"), snap.firmware_hash.as_deref().unwrap_or("-"));
    println!("simulated    {:.1} ms, {} cycles, {} instructions", snap.sim_time_ms, snap.cycles, snap.cpu.instructions);
    println!("cpu          {} at 0x{:08x} {}", snap.cpu.state, snap.cpu.pc, snap.cpu.pc_symbol.as_deref().unwrap_or(""));
    println!(
        "power        avg {:.3} mA, peak {:.3} mA, {:.2} mJ, CPU active {:.1}%",
        snap.power.avg_ma, snap.power.peak_ma, snap.power.energy_mj, snap.power.cpu_active_pct
    );
    if let Some(h) = snap.power.battery_hours {
        println!("battery      {:.1} h on {:.0} mAh", h, snap.power.battery_mah);
    }
    println!("thermal      junction {:.2} °C, board {:.2} °C", snap.junction_c, snap.board_c);
    println!("memory       flash {} B, static RAM {} B", snap.flash_bytes, snap.ram_bytes);
    println!("resets       {}", snap.resets.iter().map(|(t, c)| format!("{c}@{t:.1}ms")).collect::<Vec<_>>().join(", "));
    let errs = snap.diagnostics.iter().filter(|d| d.severity == "error").count();
    let warns = snap.diagnostics.iter().filter(|d| d.severity == "warning").count();
    println!("diagnostics  {errs} error(s), {warns} warning(s)");
    for d in snap.diagnostics.iter().filter(|d| d.severity != "info") {
        println!("  [{}] {}: {}", d.severity, d.source, d.message);
    }
}

pub struct RunOpts {
    pub firmware: Option<PathBuf>,
    pub board: Option<PathBuf>,
    pub duration_ms: f64,
    pub seed: u64,
    pub scenario: Option<PathBuf>,
    pub out: PathBuf,
}

pub fn run(o: RunOpts) -> Result<i32> {
    if let Some(sc) = &o.scenario {
        let (mut s, dir) = Scenario::from_file(sc).map_err(anyhow::Error::msg)?;
        if let Some(fw) = &o.firmware {
            s.firmware = std::fs::canonicalize(fw)?;
        }
        let mut twin = s.build_twin(&dir).map_err(anyhow::Error::msg)?;
        let start = std::time::Instant::now();
        twin.advance((s.duration_ms * PS_PER_MS as f64) as u64);
        let report = s.report(&mut twin, start.elapsed().as_secs_f64());
        let snap = write_artifacts(&o.out, &mut twin)?;
        std::fs::write(o.out.join("scenario.json"), serde_json::to_string_pretty(&report)?)?;
        print_summary(&snap);
        print_scenario(&report);
        return Ok(if report.passed { 0 } else { 1 });
    }
    let fw = o.firmware.context("--firmware or --scenario is required")?;
    let bytes = std::fs::read(&fw).with_context(|| format!("reading {}", fw.display()))?;
    let mut twin = Twin::new(load_board(o.board.as_deref())?, TwinOptions { seed: o.seed, ..Default::default() });
    let name = fw.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    twin.load_firmware(&name, &bytes).map_err(anyhow::Error::msg)?;
    let start = std::time::Instant::now();
    let stop = twin.advance((o.duration_ms * PS_PER_MS as f64) as u64);
    let wall = start.elapsed().as_secs_f64();
    let snap = write_artifacts(&o.out, &mut twin)?;
    print_summary(&snap);
    println!("stop         {stop:?}");
    println!("speed        {:.1}x real time ({:.0} ms wall)", (snap.sim_time_ms / 1000.0) / wall.max(1e-9), wall * 1000.0);
    println!("artifacts    {}", o.out.display());
    Ok(0)
}

fn print_scenario(r: &ScenarioReport) {
    println!("\nscenario     {} — {}", r.name, if r.passed { "PASS" } else { "FAIL" });
    for a in &r.assertions {
        println!("  {} {:?}: {}", if a.passed { "✓" } else { "✗" }, a.expectation, a.detail);
    }
}

pub fn scenarios(files: &[PathBuf], out: Option<&Path>, junit: Option<&Path>, firmware: Option<&Path>) -> Result<i32> {
    if files.is_empty() {
        bail!("no scenario files given");
    }
    let mut results = Vec::new();
    for f in files {
        let (mut s, dir) = Scenario::from_file(f).map_err(anyhow::Error::msg)?;
        if let Some(fw) = firmware {
            s.firmware = std::fs::canonicalize(fw)?;
        }
        let r = s.run(&dir).map_err(anyhow::Error::msg)?;
        println!(
            "{:<4} {:<22} {:>7.0} ms sim {:>7.0} ms wall {:>6.1}x  {}",
            if r.passed { "PASS" } else { "FAIL" },
            r.name,
            r.snapshot.sim_time_ms,
            r.wall_ms,
            r.realtime_factor,
            r.assertions.iter().filter(|a| !a.passed).map(|a| format!("{:?}: {}", a.expectation, a.detail)).collect::<Vec<_>>().join("; ")
        );
        if let Some(dir) = out {
            std::fs::create_dir_all(dir)?;
            std::fs::write(dir.join(format!("{}.json", r.name)), serde_json::to_string_pretty(&r)?)?;
        }
        results.push(r);
    }
    if let Some(path) = junit {
        std::fs::write(path, junit_xml(&results))?;
    }
    let failed = results.iter().filter(|r| !r.passed).count();
    println!("\n{} scenario(s), {} failed", results.len(), failed);
    Ok(if failed == 0 { 0 } else { 1 })
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

pub fn junit_xml(results: &[ScenarioReport]) -> String {
    let failures = results.iter().filter(|r| !r.passed).count();
    let total_s: f64 = results.iter().map(|r| r.wall_ms / 1000.0).sum();
    let mut x = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<testsuite name=\"twin-scenarios\" tests=\"{}\" failures=\"{failures}\" time=\"{total_s:.3}\">\n",
        results.len()
    );
    for r in results {
        x.push_str(&format!("  <testcase classname=\"scenario\" name=\"{}\" time=\"{:.3}\">\n", xml_escape(&r.name), r.wall_ms / 1000.0));
        for a in r.assertions.iter().filter(|a| !a.passed) {
            x.push_str(&format!(
                "    <failure message=\"{}\">{}</failure>\n",
                xml_escape(&format!("{:?}", a.expectation)),
                xml_escape(&a.detail)
            ));
        }
        x.push_str("  </testcase>\n");
    }
    x.push_str("</testsuite>\n");
    x
}

pub fn diff(base: &Path, head: &Path, markdown: Option<&Path>, fail_on_regression: bool) -> Result<i32> {
    let read = |p: &Path| -> Result<TwinSnapshot> {
        let text = std::fs::read_to_string(p).with_context(|| format!("reading {}", p.display()))?;
        serde_json::from_str(&text).with_context(|| format!("parsing snapshot {}", p.display()))
    };
    let (a, b) = (read(base)?, read(head)?);
    let d = twin_engine::diff(&a, &b);
    let md = d.to_markdown(&a, &b);
    match markdown {
        Some(p) => std::fs::write(p, &md)?,
        None => print!("{md}"),
    }
    Ok(if fail_on_regression && d.regressions > 0 { 1 } else { 0 })
}

pub fn disasm(fw: &Path, symbol: Option<&str>, addr: Option<u32>, count: usize) -> Result<i32> {
    let bytes = std::fs::read(fw)?;
    let img = FirmwareImage::parse(&bytes, 0x0800_0000)?;
    let start = match (symbol, addr) {
        (_, Some(a)) => a,
        (Some(s), None) => img.symbol(s).with_context(|| format!("symbol '{s}' not found"))?.addr,
        (None, None) => img.symbol("main").map(|s| s.addr).unwrap_or(0x0800_0000),
    };
    let mut m = Machine::new(&BoardConfig::default_board(), 1);
    m.load(img).map_err(anyhow::Error::msg)?;
    let mut out = std::io::stdout().lock();
    for l in m.disassemble(start, count) {
        if let Some(s) = &l.symbol {
            writeln!(out, "\n{s}:")?;
        }
        writeln!(out, "  {:08x}:  {}", l.addr, l.text)?;
    }
    Ok(0)
}

pub fn gdb(fw: &Path, board: Option<&Path>, port: u16) -> Result<i32> {
    let bytes = std::fs::read(fw)?;
    let img = FirmwareImage::parse(&bytes, 0x0800_0000)?;
    let mut m = Machine::new(&load_board(board)?, 1);
    m.load(img).map_err(anyhow::Error::msg)?;
    let listener = std::net::TcpListener::bind(("127.0.0.1", port))?;
    println!("GDB server listening on 127.0.0.1:{} — connect with:", listener.local_addr()?.port());
    println!("  gdb-multiarch {} -ex 'target remote :{}'", fw.display(), listener.local_addr()?.port());
    let (stream, peer) = listener.accept()?;
    println!("client {peer} attached");
    twin_gdb::serve(&mut twin_gdb::machine_target::MachineTarget::new(&mut m), stream)?;
    println!("client detached at t = {:.3} ms", m.time_ps() as f64 / 1e9);
    Ok(0)
}

/// Register viewer over QEMU's GDB stub, in the terminal.
pub fn qemu_inspect(fw: &Path, samples: usize, interval_ms: u64, peripherals: &[String], binary: &Path) -> Result<i32> {
    use twin_gdb::qemu::{QemuInstance, QemuOptions, available};
    if !available(binary) {
        bail!("{} not found; install QEMU (qemu-system-arm)", binary.display());
    }
    let q = QemuInstance::launch(fw, &QemuOptions { binary: binary.into(), ..Default::default() })?;
    let mut c = q.connect()?;
    let img = FirmwareImage::parse(&std::fs::read(fw)?, 0x0800_0000)?;
    let wanted: Vec<&twin_core::regmap::PeripheralDesc> = twin_core::regmap::peripherals()
        .iter()
        .filter(|p| peripherals.is_empty() || peripherals.iter().any(|w| w.eq_ignore_ascii_case(&p.name)))
        .collect();
    for i in 0..samples {
        c.cont()?;
        if let Some(stop) = c.wait_stop(Duration::from_millis(interval_ms))? {
            println!("target stopped: {stop}");
        } else {
            c.interrupt()?;
        }
        let r = c.read_registers()?;
        let pc = r.get(15).copied().unwrap_or(0);
        let sym = img.symbolize(pc).map(|(n, o)| format!("{n}+0x{o:x}")).unwrap_or_default();
        println!(
            "── sample {} ─ pc=0x{pc:08x} {sym}  sp=0x{:08x}  xpsr=0x{:08x}",
            i + 1,
            r.get(13).copied().unwrap_or(0),
            r.get(16).copied().unwrap_or(0)
        );
        for (n, chunk) in r.iter().take(13).collect::<Vec<_>>().chunks(7).enumerate() {
            let line: Vec<String> = chunk.iter().enumerate().map(|(k, v)| format!("r{:<2}={:08x}", n * 7 + k, v)).collect();
            println!("   {}", line.join(" "));
        }
        for p in &wanted {
            let mut parts = Vec::new();
            for reg in &p.registers {
                let v = c.read_u32(reg.addr).unwrap_or(0);
                if v != 0 {
                    parts.push(format!("{}={v:08x}", reg.name));
                }
            }
            if !parts.is_empty() {
                println!("   {:<10} {}", p.name, parts.join(" "));
            }
        }
    }
    let out = q.output_text();
    if !out.is_empty() {
        println!("── console (USART via QEMU) ──\n{out}");
    }
    Ok(0)
}

pub fn info(board: Option<&Path>) -> Result<i32> {
    let b = load_board(board)?;
    println!("{} — {}", b.board.name, b.board.mcu);
    println!("{}", b.board.description);
    println!("HSE {} Hz, VDD {} V, BOR {} V, LSI {} Hz", b.board.hse_hz, b.board.vdd, b.board.bor_threshold_v, b.board.lsi_hz);
    for l in &b.leds {
        println!("  LED      {:<6} {:<4} {} ({} Ω, Vf {} V)", l.id, l.pin, l.label, l.resistor_ohm, l.vf);
    }
    for x in &b.buttons {
        println!("  button   {:<6} {:<4} pull-{}", x.id, x.pin, x.pull);
    }
    for x in &b.pots {
        println!("  pot      {:<6} {:<4} {} V", x.id, x.pin, x.initial_volts);
    }
    for x in &b.consoles {
        println!("  console  {:<6} USART{} {} baud (TX {}, RX {})", x.id, x.usart, x.baud, x.tx, x.rx);
    }
    for x in &b.spi_devices {
        println!("  SPI{}     {:<6} {} (CS {})", x.spi, x.id, x.kind, x.cs);
    }
    for x in &b.i2c_devices {
        println!("  I2C{}     {:<6} {} @0x{:02x}", x.i2c, x.id, x.kind, x.address);
    }
    let regs = twin_core::regmap::register_list().len();
    let periphs: Vec<&str> = twin_core::regmap::peripherals().iter().map(|p| p.name.as_str()).collect();
    println!("register map: {} registers in {} peripherals: {}", regs, periphs.len(), periphs.join(" "));
    Ok(0)
}
