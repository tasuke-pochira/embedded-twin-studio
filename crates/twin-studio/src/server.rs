//! HTTP API, WebSocket telemetry stream and static Studio UI.

use crate::sim::{ReportKind, SimHandle, SimRequest};
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{DefaultBodyLimit, Multipart, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast::error::RecvError;
use tower_http::compression::CompressionLayer;
use tower_http::cors::CorsLayer;
use tower_http::services::{ServeDir, ServeFile};
use twin_core::BoardConfig;
use twin_core::rng::Rng;
use twin_engine::{Command, CommandResult, Scenario};

pub struct AppState {
    pub sim: SimHandle,
    pub board: BoardConfig,
    pub scenario_dir: PathBuf,
    pub backend: &'static str,
    pub gdb_port: Option<u16>,
}

type St = State<Arc<AppState>>;

pub fn router(state: Arc<AppState>, web_dir: Option<PathBuf>) -> Router {
    let api = Router::new()
        .route("/api/health", get(health))
        .route("/api/board", get(board))
        .route("/api/regmap", get(regmap))
        .route("/api/state", get(snapshot))
        .route("/api/firmware", get(firmware_info).post(upload_firmware))
        .route("/api/command", post(command))
        .route("/api/disasm", get(disasm))
        .route("/api/memory", get(memory))
        .route("/api/history", get(history))
        .route("/api/report/power.csv", get(|s: St| report(s, ReportKind::PowerCsv)))
        .route("/api/report/power.json", get(|s: St| report(s, ReportKind::PowerJson)))
        .route("/api/report/power.html", get(|s: St| report(s, ReportKind::PowerHtml)))
        .route("/api/report/board.svg", get(|s: St| report(s, ReportKind::BoardSvg)))
        .route("/api/scenarios", get(list_scenarios))
        .route("/api/scenarios/run", post(run_scenario))
        .route("/metrics", get(metrics))
        .route("/ws", get(ws))
        .layer(DefaultBodyLimit::max(16 * 1024 * 1024))
        .with_state(state);
    let app = match web_dir {
        Some(dir) if dir.join("index.html").exists() => {
            let index = dir.join("index.html");
            api.fallback_service(ServeDir::new(dir).fallback(ServeFile::new(index)))
        }
        _ => api.fallback(get(missing_ui)),
    };
    app.layer(CompressionLayer::new()).layer(CorsLayer::permissive())
}

async fn missing_ui() -> Html<&'static str> {
    Html(
        "<!doctype html><title>Twin Studio</title><body style=\"font-family:system-ui;padding:2rem\">\
         <h1>Embedded Digital Twin Studio</h1><p>The web UI has not been built. Run <code>make web</code> \
         (or <code>npm --prefix web ci &amp;&amp; npm --prefix web run build</code>) and restart, or pass \
         <code>--web-dir</code>.</p><p>The API is live: <a href=\"/api/health\">/api/health</a>, \
         <a href=\"/api/state\">/api/state</a>.</p></body>",
    )
}

fn unavailable() -> Response {
    (StatusCode::SERVICE_UNAVAILABLE, "simulation thread unavailable").into_response()
}

async fn health(State(s): St) -> Json<Value> {
    Json(json!({
        "status": "ok",
        "version": env!("CARGO_PKG_VERSION"),
        "backend": s.backend,
        "gdb_port": s.gdb_port,
        "board": s.board.board.name,
    }))
}

async fn board(State(s): St) -> Json<Value> {
    let b = &s.board;
    Json(json!({
        "config": b,
        "spi_devices": b.spi_devices.iter().map(|d| &d.id).collect::<Vec<_>>(),
        "exceptions": (0..98).map(twin_core::soc::map::exception_name).collect::<Vec<_>>(),
    }))
}

async fn regmap() -> Json<Value> {
    Json(json!({
        "peripherals": twin_core::regmap::peripherals(),
        "order": twin_core::regmap::register_list().iter().map(|(p, r, a)| json!([p, r, a])).collect::<Vec<_>>(),
    }))
}

async fn snapshot(State(s): St) -> Response {
    match s.sim.ask(SimRequest::Snapshot).await {
        Some(snap) => Json(snap).into_response(),
        None => unavailable(),
    }
}

async fn firmware_info(State(s): St) -> Response {
    match s.sim.ask(SimRequest::FirmwareInfo).await {
        Some(info) => Json(info).into_response(),
        None => unavailable(),
    }
}

#[derive(Deserialize)]
struct UploadQuery {
    name: Option<String>,
}

async fn upload_firmware(State(s): St, Query(q): Query<UploadQuery>, headers: HeaderMap, body: axum::body::Bytes) -> Response {
    let ctype = headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("");
    let (name, bytes) = if ctype.starts_with("multipart/form-data") {
        let req = axum::http::Request::builder().header(header::CONTENT_TYPE, ctype).body(axum::body::Body::from(body)).unwrap();
        let mut mp = match <Multipart as axum::extract::FromRequest<()>>::from_request(req, &()).await {
            Ok(mp) => mp,
            Err(e) => return (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
        };
        let mut found = None;
        while let Ok(Some(field)) = mp.next_field().await {
            let fname = field.file_name().map(str::to_string).unwrap_or_else(|| "firmware.elf".into());
            if let Ok(data) = field.bytes().await {
                found = Some((fname, data.to_vec()));
                break;
            }
        }
        match found {
            Some(f) => f,
            None => return (StatusCode::BAD_REQUEST, "multipart body has no file field").into_response(),
        }
    } else {
        (q.name.unwrap_or_else(|| "firmware.elf".into()), body.to_vec())
    };
    if bytes.is_empty() {
        return (StatusCode::BAD_REQUEST, "empty firmware image").into_response();
    }
    match s.sim.ask(|reply| SimRequest::LoadFirmware { name, bytes, reply }).await {
        Some(Ok(info)) => Json(info).into_response(),
        Some(Err(e)) => (StatusCode::UNPROCESSABLE_ENTITY, Json(json!({ "error": e }))).into_response(),
        None => unavailable(),
    }
}

async fn command(State(s): St, Json(cmd): Json<Command>) -> Response {
    match s.sim.ask(|tx| SimRequest::Command(cmd, tx)).await {
        Some(r) => {
            let code = if r.ok { StatusCode::OK } else { StatusCode::BAD_REQUEST };
            (code, Json(r)).into_response()
        }
        None => unavailable(),
    }
}

#[derive(Deserialize)]
struct DisasmQuery {
    addr: Option<String>,
    count: Option<usize>,
}

fn parse_addr(s: &str) -> Option<u32> {
    let s = s.trim();
    match s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        Some(hex) => u32::from_str_radix(hex, 16).ok(),
        None => s.parse().ok(),
    }
}

async fn disasm(State(s): St, Query(q): Query<DisasmQuery>) -> Response {
    let addr = q.addr.as_deref().and_then(parse_addr);
    match s.sim.ask(|reply| SimRequest::Disasm { addr, count: q.count.unwrap_or(48), reply }).await {
        Some(v) => Json(v).into_response(),
        None => unavailable(),
    }
}

#[derive(Deserialize)]
struct MemQuery {
    addr: String,
    len: Option<usize>,
}

async fn memory(State(s): St, Query(q): Query<MemQuery>) -> Response {
    let Some(addr) = parse_addr(&q.addr) else {
        return (StatusCode::BAD_REQUEST, "bad address").into_response();
    };
    let len = q.len.unwrap_or(256).min(64 * 1024);
    match s.sim.ask(|reply| SimRequest::Memory { addr, len, reply }).await {
        Some(Some(bytes)) => Json(json!({ "addr": addr, "bytes": bytes })).into_response(),
        Some(None) => (StatusCode::NOT_FOUND, Json(json!({ "error": format!("0x{addr:08x}+{len} is not readable") }))).into_response(),
        None => unavailable(),
    }
}

async fn history(State(s): St) -> Response {
    match s.sim.ask(SimRequest::History).await {
        Some(v) => Json(v).into_response(),
        None => unavailable(),
    }
}

async fn report(State(s): St, kind: ReportKind) -> Response {
    let ctype = match kind {
        ReportKind::PowerCsv => "text/csv; charset=utf-8",
        ReportKind::PowerJson => "application/json",
        ReportKind::PowerHtml => "text/html; charset=utf-8",
        ReportKind::BoardSvg => "image/svg+xml",
    };
    match s.sim.ask(|tx| SimRequest::Report(kind, tx)).await {
        Some(body) => ([(header::CONTENT_TYPE, ctype)], body).into_response(),
        None => unavailable(),
    }
}

async fn list_scenarios(State(s): St) -> Json<Value> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&s.scenario_dir) {
        let mut paths: Vec<PathBuf> =
            rd.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "toml")).collect();
        paths.sort();
        for p in paths {
            if let Ok((sc, _)) = Scenario::from_file(&p) {
                out.push(json!({
                    "file": p.file_stem().map(|f| f.to_string_lossy().into_owned()),
                    "name": sc.name,
                    "description": sc.description,
                    "duration_ms": sc.duration_ms,
                    "faults": sc.fault.len(),
                    "expectations": sc.expect.len(),
                }));
            }
        }
    }
    Json(Value::Array(out))
}

#[derive(Deserialize)]
struct RunScenario {
    file: String,
}

async fn run_scenario(State(s): St, Json(req): Json<RunScenario>) -> Response {
    if req.file.contains('/') || req.file.contains('\\') || req.file.contains("..") {
        return (StatusCode::BAD_REQUEST, "invalid scenario name").into_response();
    }
    let path = s.scenario_dir.join(format!("{}.toml", req.file));
    // Scenarios run on a private twin in a blocking worker; the live session is untouched.
    let res = tokio::task::spawn_blocking(move || {
        let (sc, dir) = Scenario::from_file(&path)?;
        sc.run(&dir)
    })
    .await;
    match res {
        Ok(Ok(report)) => Json(report).into_response(),
        Ok(Err(e)) => (StatusCode::UNPROCESSABLE_ENTITY, Json(json!({ "error": e }))).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn metrics(State(s): St) -> Response {
    let Some(m) = s.sim.ask(SimRequest::Metrics).await else {
        return unavailable();
    };
    let body = format!(
        "# HELP twin_sim_time_seconds Simulated time.\n# TYPE twin_sim_time_seconds counter\ntwin_sim_time_seconds {}\n\
         # HELP twin_cycles_total Core cycles executed.\n# TYPE twin_cycles_total counter\ntwin_cycles_total {}\n\
         # HELP twin_instructions_total Instructions retired.\n# TYPE twin_instructions_total counter\ntwin_instructions_total {}\n\
         # HELP twin_realtime_ratio Simulated seconds per wall second.\n# TYPE twin_realtime_ratio gauge\ntwin_realtime_ratio {}\n\
         # HELP twin_mips Emulated instructions per second (millions).\n# TYPE twin_mips gauge\ntwin_mips {}\n\
         # HELP twin_running Whether the session is running.\n# TYPE twin_running gauge\ntwin_running {}\n\
         # HELP twin_supply_current_milliamps Modelled supply current.\n# TYPE twin_supply_current_milliamps gauge\ntwin_supply_current_milliamps {}\n\
         # HELP twin_avg_current_milliamps Average supply current since load.\n# TYPE twin_avg_current_milliamps gauge\ntwin_avg_current_milliamps {}\n\
         # HELP twin_junction_celsius Modelled junction temperature.\n# TYPE twin_junction_celsius gauge\ntwin_junction_celsius {}\n\
         # HELP twin_resets_total MCU resets.\n# TYPE twin_resets_total counter\ntwin_resets_total {}\n\
         # HELP twin_ws_subscribers Connected telemetry subscribers.\n# TYPE twin_ws_subscribers gauge\ntwin_ws_subscribers {}\n\
         # HELP twin_dropped_events_total Events dropped by bounded queues.\n# TYPE twin_dropped_events_total counter\ntwin_dropped_events_total {}\n",
        m.sim_time_s,
        m.cycles,
        m.instructions,
        m.realtime_ratio,
        m.mips,
        m.running as u8,
        m.supply_current_ma,
        m.avg_current_ma,
        m.junction_c,
        m.resets,
        m.subscribers,
        m.dropped_events
    );
    ([(header::CONTENT_TYPE, "text/plain; version=0.0.4")], body).into_response()
}

async fn ws(State(s): St, upgrade: WebSocketUpgrade) -> Response {
    upgrade.on_upgrade(move |socket| client(socket, s))
}

/// One Studio client: forwards broadcast frames (through the simulated link
/// impairment, if any) and executes JSON commands.
async fn client(socket: WebSocket, s: Arc<AppState>) {
    let (mut sink, mut stream) = socket.split();
    let mut frames = s.sim.frames.subscribe();
    let mut link = s.sim.link.clone();
    let (reply_tx, mut reply_rx) = tokio::sync::mpsc::channel::<String>(64);
    let hello = json!({ "type": "hello", "version": env!("CARGO_PKG_VERSION"), "backend": s.backend, "gdb_port": s.gdb_port, "proto": twin_proto::VERSION });
    let mut enc = twin_proto::Encoder::new();
    if sink.send(Message::Binary(enc.log(&hello))).await.is_err() {
        return;
    }
    let sim = s.sim.clone();
    let reader = tokio::spawn(async move {
        while let Some(Ok(msg)) = stream.next().await {
            match msg {
                Message::Text(text) => {
                    let result = match serde_json::from_str::<Command>(&text) {
                        Ok(cmd) => {
                            sim.ask(|tx| SimRequest::Command(cmd, tx)).await.unwrap_or_else(|| CommandResult::err("simulation unavailable"))
                        }
                        Err(e) => CommandResult::err(format!("bad command: {e}")),
                    };
                    let v = json!({ "type": "result", "ok": result.ok, "message": result.message, "request": serde_json::from_str::<Value>(&text).ok() });
                    if reply_tx.send(v.to_string()).await.is_err() {
                        break;
                    }
                }
                Message::Close(_) => break,
                _ => {}
            }
        }
    });
    // Simulated link: frames are delivered at their own deadline (pipelined),
    // never reordered; telemetry frames may be dropped.
    let mut rng = Rng::new(0xC0FFEE);
    let mut in_flight: std::collections::VecDeque<(tokio::time::Instant, bytes::Bytes)> = Default::default();
    let mut last_deadline = tokio::time::Instant::now();
    loop {
        let next_due = in_flight.front().map(|(d, _)| *d);
        tokio::select! {
            f = frames.recv() => match f {
                Ok(bytes) => {
                    let l = link.borrow_and_update().clone();
                    let is_telemetry = bytes.get(4) == Some(&(twin_proto::FrameKind::Telemetry as u8));
                    if is_telemetry && rng.chance(l.drop_prob) {
                        continue;
                    }
                    let delay = (l.latency_ms + l.jitter_ms * rng.gauss()).max(0.0);
                    if delay == 0.0 && in_flight.is_empty() {
                        if sink.send(Message::Binary(bytes)).await.is_err() {
                            break;
                        }
                    } else {
                        let due = (tokio::time::Instant::now() + Duration::from_secs_f64(delay / 1000.0)).max(last_deadline);
                        last_deadline = due;
                        in_flight.push_back((due, bytes));
                    }
                }
                Err(RecvError::Lagged(n)) => {
                    let warn = enc.log(&json!({ "type": "lagged", "dropped_frames": n }));
                    if sink.send(Message::Binary(warn)).await.is_err() {
                        break;
                    }
                }
                Err(RecvError::Closed) => break,
            },
            _ = async { tokio::time::sleep_until(next_due.unwrap()).await }, if next_due.is_some() => {
                let now = tokio::time::Instant::now();
                let mut failed = false;
                while in_flight.front().is_some_and(|(d, _)| *d <= now) {
                    let (_, bytes) = in_flight.pop_front().unwrap();
                    if sink.send(Message::Binary(bytes)).await.is_err() {
                        failed = true;
                        break;
                    }
                }
                if failed {
                    break;
                }
            }
            r = reply_rx.recv() => match r {
                Some(text) => {
                    let frame = enc.log(&serde_json::from_str::<Value>(&text).unwrap_or(Value::Null));
                    if sink.send(Message::Binary(frame)).await.is_err() {
                        break;
                    }
                }
                None => break,
            },
        }
    }
    reader.abort();
}
