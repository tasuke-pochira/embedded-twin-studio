// Studio bootstrap: load static metadata and backlog, build the layout,
// connect the telemetry stream.

import "./styles.css";
import { getJson, socket } from "./api";
import { store } from "./store";
import type { BoardResponse, Diagnostic, FaultRecord, FirmwareInfo, Health, RegmapResponse } from "./types";
import { h } from "./util";
import { board2d, potListeners, potPositions } from "./ui/board2d";
import { cpu } from "./ui/cpu";
import { busMonitor, consoleView, diagnosticsView } from "./ui/dock";
import { header } from "./ui/header";
import { environment, faults, scenarios } from "./ui/lab";
import { panel, toasts } from "./ui/panel";
import { power } from "./ui/power";
import { registers } from "./ui/registers";
import { waveform } from "./ui/waveform";

try {
  const theme = localStorage.getItem("twin.theme");
  if (theme === "light" || theme === "dark") document.documentElement.dataset.theme = theme;
} catch {
  /* storage unavailable */
}

interface History {
  console: string;
  semihost: string;
  edges: Array<{ t_ps: number; port: number; pin: number; level: boolean }>;
  power: Array<{ t_ps: number; total_ma: number; core_ma: number; peripherals_ma: number; leds_ma: number; devices_ma: number; board_ma: number; cpu_active: number }>;
  diagnostics: Diagnostic[];
  faults: FaultRecord[];
  environment?: { pots?: Record<string, number> };
}

async function boot() {
  const app = document.getElementById("app")!;
  app.replaceChildren(h("div", { class: "empty" }, "Connecting to the twin…"));
  const [health, board, regmap, firmware, history] = await Promise.all([
    getJson<Health>("/api/health"),
    getJson<BoardResponse>("/api/board"),
    getJson<RegmapResponse>("/api/regmap"),
    getJson<FirmwareInfo>("/api/firmware"),
    getJson<History>("/api/history"),
  ]);
  store.health = health;
  store.board = board.config;
  store.exceptions = board.exceptions;
  store.spiDevices = board.spi_devices;
  store.peripherals = regmap.peripherals;
  store.order = regmap.order;
  store.firmware = firmware;

  // Backlog for a late-joining client.
  if (history.console) store.console.push({ channel: board.config.consoles[0]?.usart ?? 2, text: history.console });
  if (history.semihost) store.console.push({ channel: 0xfe, text: history.semihost });
  for (const e of history.edges ?? []) store.pin(e.port, e.pin).push(e.t_ps, e.level ? 1 : 0);
  store.power = (history.power ?? []).map((p) => ({ tPs: p.t_ps, values: new Float32Array([p.total_ma, p.core_ma, p.peripherals_ma, p.leds_ma, p.devices_ma, p.board_ma, p.cpu_active]) }));
  store.diagnostics = history.diagnostics ?? [];
  store.faults = history.faults ?? [];
  for (const [id, pos] of Object.entries(history.environment?.pots ?? {})) potPositions.set(id, pos);

  // Three.js is only needed by the 3D tab: load it on first use.
  let b3: { el: HTMLElement; setVisible: (v: boolean) => void } | null = null;
  let show3d = false;
  const holder3d = h("div", {}, h("div", { class: "board-wrap" }, h("div", { class: "empty" }, "Loading 3D view…")));
  const boardPanel = panel("Board", [
    { id: "pcb", label: "PCB", render: board2d },
    {
      id: "3d",
      label: "3D",
      render: () => {
        import("./ui/board3d")
          .then((m) => {
            b3 = m.board3d();
            holder3d.replaceChildren(b3.el);
            b3.setVisible(show3d);
          })
          .catch((e) => holder3d.replaceChildren(h("div", { class: "empty" }, `3D view unavailable: ${e}`)));
        return holder3d;
      },
      onShow: (v) => {
        show3d = v;
        b3?.setVisible(v);
      },
    },
  ]);
  const wave = waveform();
  const wavePanel = panel("Logic analyzer", [{ id: "wave", label: "Logic analyzer", render: () => wave.el }], { flush: true, actions: wave.toolbar, className: "wave-panel" });

  const dockPanel: { p?: ReturnType<typeof panel> } = {};
  dockPanel.p = panel(
    "Dock",
    [
      { id: "console", label: "Console", render: consoleView },
      { id: "bus", label: "Bus monitor", render: () => busMonitor((n) => dockPanel.p?.setCount("bus", n)) },
      { id: "diag", label: "Diagnostics", render: () => diagnosticsView((n, err) => dockPanel.p?.setCount("diag", n, err)) },
    ],
    { flush: true },
  );
  dockPanel.p.body.style.minHeight = "320px";
  dockPanel.p.body.style.display = "flex";
  dockPanel.p.body.style.flexDirection = "column";
  // Children of the dock fill the available height.
  new MutationObserver(() => {
    for (const c of Array.from(dockPanel.p!.body.children) as HTMLElement[]) c.style.flex = "1";
  }).observe(dockPanel.p.body, { childList: true });
  for (const c of Array.from(dockPanel.p.body.children) as HTMLElement[]) c.style.flex = "1";
  store.on("diag", (d) => d.severity === "error" && dockPanel.p?.setCount("diag", store.diagnostics.length, true));

  const f = faults();
  const sc = scenarios();
  const labPanel = panel("Lab", [
    { id: "env", label: "Environment", render: environment },
    { id: "faults", label: "Fault injection", render: () => f.el, onShow: (v) => f.setVisible(v) },
    { id: "scenarios", label: "Scenarios", render: () => sc.el, onShow: (v) => sc.setVisible(v) },
  ]);

  const pw = power();
  const sidePanel = panel("Inspect", [
    { id: "regs", label: "Registers", render: registers },
    { id: "cpu", label: "CPU", render: cpu },
    { id: "power", label: "Power", render: () => pw.el, onShow: (v) => pw.setVisible(v) },
  ]);
  sidePanel.body.classList.add("scroll");
  sidePanel.root.style.maxHeight = "calc(100vh - 90px)";
  sidePanel.root.style.position = "sticky";
  sidePanel.root.style.top = "72px";

  if (health.backend === "qemu") {
    labPanel.body.prepend(h("div", { class: "banner" }, "QEMU backend: registers, memory, disassembly, breakpoints and the console come from QEMU's GDB stub. Physics, power, waveforms and fault injection need the native twin (--backend native)."));
  }

  const grid = h(
    "main",
    { class: "grid" },
    h("div", { class: "area-board" }, boardPanel.root),
    h("div", { class: "area-wave" }, wavePanel.root),
    h("div", { class: "area-dock", style: "display:flex" }, dockPanel.p.root),
    h("div", { class: "area-lab" }, labPanel.root),
    h("div", { class: "area-side" }, sidePanel.root),
  );
  dockPanel.p.root.style.flex = "1";
  app.replaceChildren(h("div", { class: "app" }, header(), grid), toasts());
  store.emit("firmware", firmware);
  potListeners.forEach((fn) => fn());
  socket.connect();
}

boot().catch((e) => {
  document.getElementById("app")!.replaceChildren(
    h("div", { class: "empty" }, h("h2", {}, "Cannot reach the twin server"), h("p", {}, String(e?.message ?? e)), h("p", { class: "muted" }, "Start it with: twin-studio serve --firmware firmware/build/demo.elf"), h("button", { class: "btn", onclick: () => location.reload() }, "Retry")),
  );
});
