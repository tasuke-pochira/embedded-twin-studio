// Top bar: run controls, speed, firmware upload, reports, theme and live status.

import { command, uploadFirmware } from "../api";
import { CoreState, RunState } from "../proto";
import { store } from "../store";
import { fmtHz, fmtTime, h } from "../util";

const ICON = {
  play: '<svg viewBox="0 0 16 16" fill="currentColor"><path d="M4 2.5v11l9-5.5z"/></svg>',
  pause: '<svg viewBox="0 0 16 16" fill="currentColor"><path d="M4 2.5h3v11H4zM9 2.5h3v11H9z"/></svg>',
  step: '<svg viewBox="0 0 16 16" fill="currentColor"><path d="M3 2.5v11l7-5.5zM11 2.5h2v11h-2z"/></svg>',
  reset: '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.8"><path d="M2.5 8a5.5 5.5 0 1 0 1.7-4M2.5 2v3.2h3.2"/></svg>',
  upload: '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.8"><path d="M8 11V2.5M4.5 6 8 2.5 11.5 6M2.5 13.5h11"/></svg>',
  theme: '<svg viewBox="0 0 16 16" fill="currentColor"><path d="M8 1a7 7 0 1 0 0 14A7 7 0 0 0 8 1zm0 12.5V2.5a5.5 5.5 0 0 1 0 11z"/></svg>',
};

function iconBtn(icon: string, label: string, onclick: () => void, cls = "btn"): HTMLButtonElement {
  const b = h("button", { class: cls, title: label, "aria-label": label, onclick });
  b.innerHTML = icon;
  return b;
}

function chip(label: string): { el: HTMLElement; set: (value: string, tone?: string) => void } {
  const dot = h("span", { class: "dot" });
  const b = h("b", {}, "–");
  const el = h("span", { class: "chip" }, dot, h("span", { class: "muted" }, label), b);
  return {
    el,
    set(value, tone = "") {
      b.textContent = value;
      el.className = `chip ${tone}`;
    },
  };
}

export function header(): HTMLElement {
  const run = iconBtn(ICON.play, "Run (Space)", () => command({ cmd: store.t?.runState === 1 ? "pause" : "run" }), "btn primary icon");
  const step = iconBtn(ICON.step, "Step one instruction (S)", () => command({ cmd: "step", count: 1 }), "btn icon");
  const reset = iconBtn(ICON.reset, "Reset (NRST)", () => command({ cmd: "reset" }), "btn icon");
  const speed = h(
    "select",
    { class: "btn", title: "Simulation speed", "aria-label": "Simulation speed", onchange: (e: Event) => command({ cmd: "set_speed", speed: Number((e.target as HTMLSelectElement).value) }) },
    ...[
      ["0.1", "0.1×"],
      ["0.25", "0.25×"],
      ["1", "1× real time"],
      ["4", "4×"],
      ["20", "20×"],
      ["0", "Max"],
    ].map(([v, l]) => h("option", { value: v, selected: v === "1" }, l)),
  );
  const file = h("input", { type: "file", accept: ".elf,.hex,.ihex,.bin", class: "hidden" }) as HTMLInputElement;
  file.addEventListener("change", async () => {
    const f = file.files?.[0];
    if (!f) return;
    try {
      const info = await uploadFirmware(f);
      store.firmware = info;
      store.emit("firmware", info);
    } catch (e) {
      store.emit("toast", { level: "error", text: String((e as Error).message) });
    }
    file.value = "";
  });
  const upload = iconBtn(ICON.upload, "Load firmware (ELF / HEX / BIN)", () => file.click(), "btn");
  upload.append(" Firmware");
  const reports = h(
    "select",
    {
      class: "btn",
      "aria-label": "Export report",
      onchange: (e: Event) => {
        const sel = e.target as HTMLSelectElement;
        if (sel.value) window.open(sel.value, "_blank", "noopener");
        sel.value = "";
      },
    },
    h("option", { value: "" }, "Export…"),
    h("option", { value: "/api/report/power.html" }, "Power report (HTML)"),
    h("option", { value: "/api/report/power.csv" }, "Power trace (CSV)"),
    h("option", { value: "/api/report/power.json" }, "Power data (JSON)"),
    h("option", { value: "/api/report/board.svg" }, "Board snapshot (SVG)"),
    h("option", { value: "/api/state" }, "Twin snapshot (JSON)"),
  );
  const theme = iconBtn(ICON.theme, "Toggle light/dark theme", () => {
    const root = document.documentElement;
    const dark = root.dataset.theme ? root.dataset.theme === "dark" : !matchMedia("(prefers-color-scheme: light)").matches;
    root.dataset.theme = dark ? "light" : "dark";
    try {
      localStorage.setItem("twin.theme", root.dataset.theme);
    } catch {
      /* storage unavailable */
    }
    store.emit("telemetry", store.t!);
  }, "btn icon");

  const conn = chip("link");
  const state = chip("state");
  const core = chip("core");
  const time = chip("t");
  const rt = chip("speed");
  const clock = chip("HCLK");
  const current = chip("I");
  const fw = h("span", { class: "chip mono", title: "Loaded firmware" }, "no firmware");

  store.on("connection", (c) => conn.set(c === "open" ? "live" : c, c === "open" ? "ok" : c === "closed" ? "err" : "warn"));
  store.on("firmware", (f) => {
    fw.textContent = f.name ? `${f.name} · ${f.flash_bytes} B` : "no firmware";
  });
  store.on("telemetry", (t) => {
    const running = t.runState === 1;
    run.innerHTML = running ? ICON.pause : ICON.play;
    run.title = running ? "Pause (Space)" : "Run (Space)";
    step.disabled = t.runState === 3;
    state.set(RunState[t.runState] ?? "?", running ? "ok" : t.runState === 2 ? "warn" : "");
    const cs = CoreState[t.coreState] ?? "?";
    core.set(t.gdbAttached ? `${cs} · GDB` : cs, t.coreState === 3 || t.coreState === 4 ? "err" : t.coreState === 0 ? "ok" : "info");
    time.set(fmtTime(t.tPs));
    const mips = t.mips >= 10 ? t.mips.toFixed(0) : t.mips >= 1 ? t.mips.toFixed(1) : t.mips.toFixed(2);
    rt.set(running ? `${t.realtime >= 10 ? t.realtime.toFixed(0) : t.realtime.toFixed(2)}× · ${mips} MIPS` : "–");
    clock.set(fmtHz(t.hclk));
    current.set(`${t.power[0].toFixed(2)} mA`);
  });

  document.addEventListener("keydown", (e) => {
    const tag = (e.target as HTMLElement).tagName;
    if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT" || e.metaKey || e.ctrlKey || e.altKey) return;
    if (e.code === "Space") {
      e.preventDefault();
      run.click();
    } else if (e.key === "s" || e.key === "S") {
      step.click();
    }
  });

  return h(
    "header",
    { class: "top" },
    h(
      "div",
      { class: "brand" },
      h("img", { src: "/favicon.svg", alt: "" }),
      h("div", {}, "Embedded Digital Twin Studio", h("small", {}, store.board ? `${store.board.board.name} · ${store.board.board.mcu}` : "")),
    ),
    h("div", { class: "controls" }, run, step, reset, speed, upload, file, reports, theme),
    h("div", { class: "status" }, conn.el, state.el, core.el, time.el, rt.el, clock.el, current.el, fw),
  );
}
