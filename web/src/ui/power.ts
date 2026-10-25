// Power & thermal: KPIs, live stacked-area chart by domain, per-consumer
// breakdown and report exports.

import { getJson } from "../api";
import { store } from "../store";
import { cssVar, fmtSpan, h } from "../util";

const DOMAINS: Array<[string, number, string]> = [
  ["Core", 1, "--accent"],
  ["Peripherals", 2, "--ok"],
  ["LEDs", 3, "--accent-2"],
  ["Devices", 4, "--info"],
  ["Board", 5, "--muted"],
];
const WINDOW_PS = 10e12;

export function power(): { el: HTMLElement; setVisible: (v: boolean) => void } {
  const kpi = (label: string) => {
    const b = h("b", {}, "–");
    return { el: h("div", { class: "kpi" }, h("span", {}, label), b), b };
  };
  const now = kpi("Supply now");
  const avg = kpi("Average");
  const peak = kpi("Peak (10 s)");
  const energy = kpi("Energy");
  const battery = kpi("Battery life");
  const tj = kpi("Junction");
  const tb = kpi("Board");
  const active = kpi("CPU active");
  const canvas = h("canvas", { role: "img", "aria-label": "Supply current by domain, last 10 seconds" });
  const legend = h("div", { class: "legend" }, ...DOMAINS.map(([n, , c]) => h("span", {}, h("i", { style: `background:var(${c})` }), n)));
  const breakdown = h("table", { class: "data" });
  const ctx = canvas.getContext("2d")!;
  let visible = false;
  let dirty = true;

  const draw = () => {
    const dpr = Math.min(devicePixelRatio || 1, 2);
    const r = canvas.getBoundingClientRect();
    if (!r.width) return;
    canvas.width = Math.floor(r.width * dpr);
    canvas.height = Math.floor(r.height * dpr);
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    const W = r.width;
    const H = r.height;
    ctx.clearRect(0, 0, W, H);
    const pts = store.power;
    const tEnd = store.t?.tPs ?? 0;
    const t0 = tEnd - WINDOW_PS;
    let i0 = 0;
    while (i0 < pts.length && pts[i0].tPs < t0) i0++;
    const vis = pts.slice(Math.max(0, i0 - 1));
    const max = Math.max(1, ...vis.map((p) => p.values[0])) * 1.15;
    const pl = 40;
    const pb = 18;
    const x = (t: number) => pl + ((t - t0) / WINDOW_PS) * (W - pl - 4);
    const y = (v: number) => 4 + (1 - v / max) * (H - pb - 4);
    ctx.font = "11px ui-monospace, Menlo, monospace";
    ctx.fillStyle = cssVar("--muted");
    ctx.strokeStyle = cssVar("--line");
    for (let k = 0; k <= 4; k++) {
      const v = (max * k) / 4;
      ctx.beginPath();
      ctx.moveTo(pl, y(v) + 0.5);
      ctx.lineTo(W, y(v) + 0.5);
      ctx.stroke();
      ctx.textAlign = "right";
      ctx.fillText(v.toFixed(v < 10 ? 1 : 0), pl - 6, y(v) + 4);
    }
    ctx.textAlign = "left";
    ctx.fillText(`−${fmtSpan(WINDOW_PS)}`, pl, H - 4);
    ctx.textAlign = "right";
    ctx.fillText("now", W - 4, H - 4);
    if (vis.length < 2) return;
    const base = new Float64Array(vis.length);
    for (const [, idx, color] of DOMAINS) {
      ctx.beginPath();
      vis.forEach((p, j) => {
        const top = base[j] + p.values[idx];
        if (j === 0) ctx.moveTo(x(p.tPs), y(top));
        else ctx.lineTo(x(p.tPs), y(top));
      });
      for (let j = vis.length - 1; j >= 0; j--) ctx.lineTo(x(vis[j].tPs), y(base[j]));
      ctx.closePath();
      ctx.fillStyle = cssVar(color);
      ctx.globalAlpha = 0.75;
      ctx.fill();
      ctx.globalAlpha = 1;
      vis.forEach((p, j) => (base[j] += p.values[idx]));
    }
  };

  store.on("power", () => (dirty = true));
  store.on("telemetry", (t) => {
    if (!visible) return;
    now.b.textContent = `${t.power[0].toFixed(2)} mA`;
    avg.b.textContent = `${t.avgMa.toFixed(2)} mA`;
    const recent = store.power.filter((p) => p.tPs > t.tPs - WINDOW_PS);
    peak.b.textContent = recent.length ? `${Math.max(...recent.map((p) => p.values[0])).toFixed(2)} mA` : "–";
    energy.b.textContent = t.energyMj >= 1000 ? `${(t.energyMj / 1000).toFixed(2)} J` : `${t.energyMj.toFixed(1)} mJ`;
    const cap = store.board?.power.battery_mah ?? 0;
    const hours = t.avgMa > 0 ? cap / t.avgMa : 0;
    battery.b.textContent = hours ? (hours > 48 ? `${(hours / 24).toFixed(1)} d` : `${hours.toFixed(1)} h`) : "–";
    battery.el.title = `${cap} mAh at the average current`;
    tj.b.textContent = `${t.junctionC.toFixed(2)} °C`;
    tb.b.textContent = `${t.boardC.toFixed(2)} °C`;
    active.b.textContent = `${(t.power[6] * 100).toFixed(1)} %`;
    dirty = true;
  });

  const loadBreakdown = async () => {
    if (!visible) return;
    try {
      const d = await getJson<{ peripherals_ma: Record<string, number>; devices_ma: Record<string, number> }>("/api/report/power.json");
      const rows = [...Object.entries(d.peripherals_ma), ...Object.entries(d.devices_ma)].sort((a, b) => b[1] - a[1]);
      breakdown.replaceChildren(h("tr", {}, h("th", {}, "Consumer"), h("th", { class: "num" }, "mA")), ...rows.map(([k, v]) => h("tr", {}, h("td", { class: "mono" }, k), h("td", { class: "num" }, v.toFixed(3)))));
    } catch {
      /* not available (QEMU backend) */
    }
  };
  setInterval(loadBreakdown, 2000);

  const loop = () => {
    requestAnimationFrame(loop);
    if (visible && dirty) {
      dirty = false;
      draw();
    }
  };
  requestAnimationFrame(loop);

  const el = h(
    "div",
    {},
    h("div", { class: "kpis" }, now.el, avg.el, peak.el, energy.el, battery.el, active.el, tj.el, tb.el),
    h("div", { class: "chart" }, canvas),
    legend,
    h(
      "div",
      { class: "links" },
      h("a", { class: "btn small", href: "/api/report/power.html", target: "_blank", rel: "noopener" }, "HTML report"),
      h("a", { class: "btn small", href: "/api/report/power.csv", download: "power.csv" }, "CSV"),
      h("a", { class: "btn small", href: "/api/report/power.json", target: "_blank", rel: "noopener" }, "JSON"),
      h("a", { class: "btn small", href: "/api/report/board.svg", target: "_blank", rel: "noopener" }, "Board SVG"),
    ),
    h("h3", { style: "margin:14px 0 6px;font-size:12px;color:var(--muted);text-transform:uppercase;letter-spacing:.08em" }, "Current by consumer"),
    breakdown,
    h("p", { class: "muted", style: "font-size:12px" }, "Model: DS8626 typical coefficients (run/sleep per-MHz core current weighted by measured sleep time, per-peripheral µA/MHz, ADC analog, leakage vs Tj) plus LED and sensor loads."),
  );
  return {
    el,
    setVisible(v) {
      visible = v;
      dirty = true;
      if (v) loadBreakdown();
    },
  };
}
