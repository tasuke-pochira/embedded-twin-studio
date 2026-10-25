// REST helpers and the reconnecting telemetry WebSocket.

import { decode } from "./proto";
import { store } from "./store";
import type { Command } from "./types";

export async function getJson<T>(path: string): Promise<T> {
  const r = await fetch(path);
  if (!r.ok) throw new Error(`${path}: ${r.status} ${await r.text()}`);
  return (await r.json()) as T;
}

export async function postJson<T>(path: string, body: unknown): Promise<T> {
  const r = await fetch(path, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) });
  const text = await r.text();
  const data = text ? JSON.parse(text) : {};
  if (!r.ok) throw new Error(data.error ?? data.message ?? `${path}: ${r.status}`);
  return data as T;
}

export async function uploadFirmware(file: File) {
  const r = await fetch(`/api/firmware?name=${encodeURIComponent(file.name)}`, {
    method: "POST",
    headers: { "Content-Type": "application/octet-stream" },
    body: await file.arrayBuffer(),
  });
  const data = await r.json();
  if (!r.ok) throw new Error(data.error ?? `upload failed (${r.status})`);
  return data;
}

class Socket {
  private ws: WebSocket | null = null;
  private retry = 500;
  private queue: string[] = [];

  connect() {
    const proto = location.protocol === "https:" ? "wss" : "ws";
    const ws = new WebSocket(`${proto}://${location.host}/ws`);
    ws.binaryType = "arraybuffer";
    this.ws = ws;
    store.connection = "connecting";
    store.emit("connection", "connecting");
    ws.onopen = () => {
      this.retry = 500;
      store.connection = "open";
      store.emit("connection", "open");
      for (const m of this.queue.splice(0)) ws.send(m);
    };
    ws.onmessage = (ev) => {
      if (!(ev.data instanceof ArrayBuffer)) return;
      try {
        const f = decode(ev.data);
        switch (f.kind) {
          case "telemetry":
            store.ingestTelemetry(f.t);
            break;
          case "edges":
            store.ingestEdges(f.edges);
            break;
          case "bus":
            store.ingestBus(f.events);
            break;
          case "console":
            store.ingestConsole(f.data);
            break;
          case "power":
            store.ingestPower(f.records);
            break;
          case "log":
            store.ingestLog(f.json);
            break;
        }
      } catch (e) {
        console.error("frame decode failed", e);
      }
    };
    ws.onclose = () => {
      store.connection = "closed";
      store.emit("connection", "closed");
      setTimeout(() => this.connect(), this.retry);
      this.retry = Math.min(this.retry * 2, 8000);
    };
  }

  send(cmd: Command) {
    const msg = JSON.stringify(cmd);
    if (this.ws?.readyState === WebSocket.OPEN) this.ws.send(msg);
    else this.queue.push(msg);
  }
}

export const socket = new Socket();

export function command(cmd: Command) {
  socket.send(cmd);
}

export function stimulus(s: Record<string, unknown>) {
  socket.send({ cmd: "stimulus", stimulus: s });
}
