//! Exportable reports: power profile (CSV / JSON / self-contained HTML) and a
//! static SVG rendering of the board state for CI artefacts.

use crate::power::battery_hours;
use crate::recorder::PowerBin;
use crate::twin::Twin;
use serde_json::json;
use std::fmt::Write;

pub fn power_csv(t: &Twin) -> String {
    let mut s = String::from("t_ms,total_ma,core_ma,peripherals_ma,leds_ma,devices_ma,board_ma,cpu_active,max_ma\n");
    for b in &t.recorder.power_trace.samples {
        let _ = writeln!(
            s,
            "{:.3},{:.4},{:.4},{:.4},{:.4},{:.4},{:.4},{:.4},{:.4}",
            b.t_ps as f64 / 1e9,
            b.total_ma,
            b.core_ma,
            b.peripherals_ma,
            b.leds_ma,
            b.devices_ma,
            b.board_ma,
            b.cpu_active,
            b.max_ma
        );
    }
    s
}

pub fn power_json(t: &Twin) -> serde_json::Value {
    let vdd = t.machine.soc.vdd;
    let avg = t.avg_current_ma();
    json!({
        "board": t.board.board.name,
        "firmware": t.firmware_name,
        "firmware_hash": t.firmware_hash,
        "vdd": vdd,
        "sim_time_s": t.time_ps() as f64 / 1e12,
        "avg_ma": avg,
        "peak_ma": t.power.totals.peak_ma,
        "energy_mj": t.power.totals.total_mj,
        "energy_by_domain_mj": t.power.totals.by_domain_mj,
        "battery_mah": t.board.power.battery_mah,
        "battery_hours": battery_hours(t.board.power.battery_mah, avg),
        "peripherals_ma": t.power.peripheral_breakdown,
        "devices_ma": t.power.device_breakdown,
        "bin_ms": t.recorder.power_trace.bin_ps as f64 / 1e9,
        "samples": t.recorder.power_trace.samples,
    })
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Stacked-area SVG of the power domains over time.
fn power_chart_svg(samples: &[PowerBin], w: f64, h: f64) -> String {
    if samples.len() < 2 {
        return format!(
            "<svg viewBox=\"0 0 {w} {h}\" role=\"img\"><text x=\"16\" y=\"32\" class=\"muted\">Not enough samples</text></svg>"
        );
    }
    let (pl, pr, pt, pb) = (56.0, 12.0, 12.0, 32.0);
    let t0 = samples[0].t_ps as f64;
    let t1 = samples.last().unwrap().t_ps as f64;
    let max = samples.iter().map(|b| b.total_ma as f64).fold(0.0, f64::max).max(1e-3) * 1.1;
    let x = |t: u64| pl + (t as f64 - t0) / (t1 - t0).max(1.0) * (w - pl - pr);
    let y = |ma: f64| pt + (1.0 - ma / max) * (h - pt - pb);
    type Layer = (&'static str, fn(&PowerBin) -> f32);
    let layers: [Layer; 5] = [
        ("core", |b| b.core_ma),
        ("peripherals", |b| b.peripherals_ma),
        ("leds", |b| b.leds_ma),
        ("devices", |b| b.devices_ma),
        ("board", |b| b.board_ma),
    ];
    let mut svg = format!("<svg viewBox=\"0 0 {w} {h}\" role=\"img\" aria-label=\"Supply current over time\">");
    for i in 0..=4 {
        let v = max * i as f64 / 4.0;
        let yy = y(v);
        let _ = write!(
            svg,
            "<line x1=\"{pl}\" x2=\"{}\" y1=\"{yy:.1}\" y2=\"{yy:.1}\" class=\"grid\"/><text x=\"{}\" y=\"{:.1}\" class=\"axis\" text-anchor=\"end\">{v:.1}</text>",
            w - pr,
            pl - 6.0,
            yy + 4.0
        );
    }
    let mut base = vec![0.0f64; samples.len()];
    for (i, (name, f)) in layers.iter().enumerate() {
        let top: Vec<f64> = samples.iter().zip(&base).map(|(b, lo)| lo + f(b) as f64).collect();
        let mut d = String::new();
        for (j, b) in samples.iter().enumerate() {
            let _ = write!(d, "{}{:.1},{:.1}", if j == 0 { "M" } else { "L" }, x(b.t_ps), y(top[j]));
        }
        for (j, b) in samples.iter().enumerate().rev() {
            let _ = write!(d, "L{:.1},{:.1}", x(b.t_ps), y(base[j]));
        }
        let _ = write!(svg, "<path d=\"{d}Z\" class=\"area s{i}\"><title>{name}</title></path>");
        base = top;
    }
    let _ = write!(
        svg,
        "<text x=\"{pl}\" y=\"{}\" class=\"axis\">{:.0} ms</text><text x=\"{}\" y=\"{}\" class=\"axis\" text-anchor=\"end\">{:.0} ms</text><text x=\"12\" y=\"{}\" class=\"axis\" transform=\"rotate(-90 12 {})\">mA</text></svg>",
        h - 10.0,
        t0 / 1e9,
        w - pr,
        h - 10.0,
        t1 / 1e9,
        h / 2.0,
        h / 2.0
    );
    svg
}

pub fn power_html(t: &Twin) -> String {
    let vdd = t.machine.soc.vdd;
    let avg = t.avg_current_ma();
    let tot = &t.power.totals;
    let hours = battery_hours(t.board.power.battery_mah, avg);
    let mut rows = String::new();
    for (k, mj) in &tot.by_domain_mj {
        let pct = if tot.total_mj > 0.0 { mj / tot.total_mj * 100.0 } else { 0.0 };
        let _ = write!(rows, "<tr><td>{}</td><td>{mj:.3}</td><td>{pct:.1}%</td></tr>", esc(k));
    }
    let mut periph = String::new();
    let mut items: Vec<(&String, &f64)> = t.power.peripheral_breakdown.iter().chain(t.power.device_breakdown.iter()).collect();
    items.sort_by(|a, b| b.1.partial_cmp(a.1).unwrap_or(std::cmp::Ordering::Equal));
    for (k, ma) in items {
        let _ = write!(periph, "<tr><td>{}</td><td>{ma:.3}</td></tr>", esc(k));
    }
    let chart = power_chart_svg(&t.recorder.power_trace.samples, 900.0, 300.0);
    format!(
        r#"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>Power Profile — {board}</title>
<style>
:root{{--bg:#ffffff;--fg:#1d2433;--muted:#5b6474;--card:#f5f7fa;--line:#dfe3ea;--s0:#3b6fd8;--s1:#16a085;--s2:#e6a019;--s3:#9b59b6;--s4:#7f8c8d}}
@media (prefers-color-scheme:dark){{:root{{--bg:#11151c;--fg:#e6e9ef;--muted:#98a2b3;--card:#1a202a;--line:#2a3240;--s0:#6d9bf1;--s1:#3ccfa8;--s2:#f2bd4b;--s3:#c28ee0;--s4:#a3adb5}}}}
body{{margin:0;background:var(--bg);color:var(--fg);font:15px/1.5 system-ui,-apple-system,"Segoe UI",sans-serif}}
main{{max-width:960px;margin:0 auto;padding:24px 16px}}
h1{{font-size:1.5rem;margin:0 0 4px}} .muted{{color:var(--muted);fill:var(--muted)}}
.kpis{{display:grid;grid-template-columns:repeat(auto-fit,minmax(160px,1fr));gap:12px;margin:20px 0}}
.kpi{{background:var(--card);border:1px solid var(--line);border-radius:8px;padding:12px}}
.kpi b{{display:block;font-size:1.4rem;font-variant-numeric:tabular-nums}}
table{{border-collapse:collapse;width:100%;margin:8px 0 24px}} td,th{{text-align:left;padding:6px 8px;border-bottom:1px solid var(--line)}}
td:nth-child(n+2),th:nth-child(n+2){{text-align:right;font-variant-numeric:tabular-nums}}
svg{{width:100%;height:auto}} .grid{{stroke:var(--line)}} .axis{{fill:var(--muted);font-size:11px}}
.area{{opacity:.85}} .s0{{fill:var(--s0)}} .s1{{fill:var(--s1)}} .s2{{fill:var(--s2)}} .s3{{fill:var(--s3)}} .s4{{fill:var(--s4)}}
.legend span{{display:inline-flex;align-items:center;gap:6px;margin-right:14px;font-size:13px}} .legend i{{width:12px;height:12px;border-radius:2px;display:inline-block}}
.cols{{display:grid;grid-template-columns:repeat(auto-fit,minmax(280px,1fr));gap:24px}}
</style></head><body><main>
<h1>Power profile</h1>
<div class="muted">{board} · firmware {fw} ({hash}) · {sim:.1} s simulated at VDD {vdd:.2} V</div>
<div class="kpis">
<div class="kpi"><span class="muted">Average current</span><b>{avg:.3} mA</b></div>
<div class="kpi"><span class="muted">Peak current</span><b>{peak:.3} mA</b></div>
<div class="kpi"><span class="muted">Energy</span><b>{energy:.2} mJ</b></div>
<div class="kpi"><span class="muted">Battery ({cap:.0} mAh)</span><b>{battery}</b></div>
</div>
<div class="legend"><span><i class="s0" style="background:var(--s0)"></i>core</span><span><i style="background:var(--s1)"></i>peripherals</span><span><i style="background:var(--s2)"></i>LEDs</span><span><i style="background:var(--s3)"></i>devices</span><span><i style="background:var(--s4)"></i>board</span></div>
{chart}
<div class="cols">
<section><h2>Energy by domain</h2><table><tr><th>Domain</th><th>mJ</th><th>Share</th></tr>{rows}</table></section>
<section><h2>Current at end of run</h2><table><tr><th>Consumer</th><th>mA</th></tr>{periph}</table></section>
</div>
<p class="muted">Model: DS8626 typical coefficients at 25 °C (core per-MHz run/sleep current, per-peripheral µA/MHz, ADC analog, leakage vs junction temperature) plus board loads. Use for relative comparisons; validate absolute numbers on hardware.</p>
</main></body></html>"#,
        board = esc(&t.board.board.name),
        fw = esc(t.firmware_name.as_deref().unwrap_or("none")),
        hash = esc(t.firmware_hash.as_deref().unwrap_or("-")),
        sim = t.time_ps() as f64 / 1e12,
        peak = tot.peak_ma,
        energy = tot.total_mj,
        cap = t.board.power.battery_mah,
        battery = hours.map(|h| if h > 48.0 { format!("{:.1} days", h / 24.0) } else { format!("{h:.1} h") }).unwrap_or_else(|| "–".into()),
    )
}

/// Static SVG of the board with live LED brightness, for snapshots/PR comments.
pub fn board_svg(t: &Twin) -> String {
    let b = &t.board;
    let s = 8.0; // px per mm
    let (w, h) = (b.layout.width_mm * s, b.layout.height_mm * s);
    let (mx, my) = (b.layout.mcu_at[0] * s, b.layout.mcu_at[1] * s);
    let ms = b.layout.mcu_size_mm * s;
    let soc = &t.machine.soc;
    let mut svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {}" font-family="system-ui,sans-serif">
<rect x="0" y="0" width="{w}" height="{h}" rx="18" fill="{}" stroke="#0a3a24" stroke-width="4"/>"##,
        h + 40.0,
        esc(&b.layout.color)
    );
    let trace = |svg: &mut String, x: f64, y: f64| {
        let _ = write!(
            svg,
            r##"<path d="M{mx:.0},{my:.0} L{x:.0},{my:.0} L{x:.0},{y:.0}" fill="none" stroke="#c9a227" stroke-width="2" opacity="0.6"/>"##
        );
    };
    for l in &b.leds {
        trace(&mut svg, l.at[0] * s, l.at[1] * s);
    }
    for c in b.buttons.iter().map(|c| c.at).chain(b.pots.iter().map(|p| p.at)).chain(b.consoles.iter().map(|c| c.at)) {
        trace(&mut svg, c[0] * s, c[1] * s);
    }
    for d in b.spi_devices.iter().map(|d| d.at).chain(b.i2c_devices.iter().map(|d| d.at)) {
        trace(&mut svg, d[0] * s, d[1] * s);
    }
    let _ = write!(
        svg,
        r##"<rect x="{:.0}" y="{:.0}" width="{ms:.0}" height="{ms:.0}" rx="6" fill="#1b1f24" stroke="#555"/><text x="{mx:.0}" y="{:.0}" fill="#ddd" font-size="14" text-anchor="middle">{}</text><text x="{mx:.0}" y="{:.0}" fill="#999" font-size="11" text-anchor="middle">{:.0} MHz</text>"##,
        mx - ms / 2.0,
        my - ms / 2.0,
        my - 4.0,
        esc(&b.board.mcu),
        my + 14.0,
        soc.clocks.hclk as f64 / 1e6
    );
    for (cfg, led) in b.leds.iter().zip(&soc.devices.leds) {
        let duty = soc.led_duty(led);
        let (x, y) = (cfg.at[0] * s, cfg.at[1] * s);
        let _ = write!(
            svg,
            r##"<circle cx="{x:.0}" cy="{y:.0}" r="{:.0}" fill="{}" opacity="{:.2}"/><circle cx="{x:.0}" cy="{y:.0}" r="9" fill="{}" fill-opacity="{:.2}" stroke="#222"/><text x="{x:.0}" y="{:.0}" fill="#fff" font-size="11" text-anchor="middle">{} {:.0}%</text>"##,
            10.0 + 14.0 * duty,
            esc(&cfg.color),
            0.15 + 0.5 * duty,
            esc(&cfg.color),
            0.15 + 0.85 * duty,
            y + 26.0,
            esc(&cfg.id),
            duty * 100.0
        );
    }
    let chip = |svg: &mut String, at: [f64; 2], label: &str, sub: &str| {
        let (x, y) = (at[0] * s, at[1] * s);
        let _ = write!(
            svg,
            r##"<rect x="{:.0}" y="{:.0}" width="72" height="34" rx="4" fill="#23272e" stroke="#666"/><text x="{x:.0}" y="{:.0}" fill="#eee" font-size="12" text-anchor="middle">{}</text><text x="{x:.0}" y="{:.0}" fill="#aaa" font-size="10" text-anchor="middle">{}</text>"##,
            x - 36.0,
            y - 17.0,
            y - 2.0,
            esc(label),
            y + 11.0,
            esc(sub)
        );
    };
    for d in &b.spi_devices {
        chip(&mut svg, d.at, &d.id, &format!("{} SPI{}", d.kind, d.spi));
    }
    for d in &b.i2c_devices {
        chip(&mut svg, d.at, &d.id, &format!("{} I2C{}", d.kind, d.i2c));
    }
    for c in &b.consoles {
        chip(&mut svg, c.at, &c.id, &format!("USART{} {}", c.usart, c.baud));
    }
    for (cfg, btn) in b.buttons.iter().zip(&soc.devices.buttons) {
        let (x, y) = (cfg.at[0] * s, cfg.at[1] * s);
        let _ = write!(
            svg,
            r##"<rect x="{:.0}" y="{:.0}" width="36" height="36" rx="6" fill="#30343b"/><circle cx="{x:.0}" cy="{y:.0}" r="11" fill="{}"/><text x="{x:.0}" y="{:.0}" fill="#eee" font-size="11" text-anchor="middle">{}</text>"##,
            x - 18.0,
            y - 18.0,
            if btn.pressed { "#f59e0b" } else { "#1f6feb" },
            y + 32.0,
            esc(&cfg.id)
        );
    }
    for (cfg, pot) in b.pots.iter().zip(&soc.devices.pots) {
        let (x, y) = (cfg.at[0] * s, cfg.at[1] * s);
        let _ = write!(
            svg,
            r##"<circle cx="{x:.0}" cy="{y:.0}" r="16" fill="#3a3f47" stroke="#888"/><text x="{x:.0}" y="{:.0}" fill="#eee" font-size="11" text-anchor="middle">{} {:.2} V</text>"##,
            y + 32.0,
            esc(&cfg.id),
            pot.volts
        );
    }
    let _ = write!(
        svg,
        r##"<text x="12" y="{:.0}" fill="currentColor" font-size="13">{} · t = {:.1} ms · {:.2} mA · Tj {:.1} °C</text></svg>"##,
        h + 26.0,
        esc(&b.board.name),
        t.time_ps() as f64 / 1e9,
        t.last_power.total_ma,
        t.thermal.junction_c
    );
    svg
}
