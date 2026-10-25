//! End-to-end: start the real `twin-studio serve` binary and drive it over
//! HTTP, WebSocket and GDB like the Studio UI and a debugger would.

use futures_util::{SinkExt, StreamExt};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_tungstenite::tungstenite::Message;
use twin_proto::{Frame, decode};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap()
}

fn firmware(name: &str) -> PathBuf {
    let p = root().join("firmware/build").join(format!("{name}.elf"));
    if !p.exists() {
        let ok = Command::new("make").arg("-C").arg(root().join("firmware")).arg("-s").status().map(|s| s.success()).unwrap_or(false);
        assert!(ok, "firmware build failed");
    }
    p
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

struct Server {
    child: Child,
    port: u16,
    gdb: u16,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

async fn http(port: u16, method: &str, path: &str, ctype: &str, body: &[u8]) -> (u16, Vec<u8>) {
    let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    s.write_all(head.as_bytes()).await.unwrap();
    s.write_all(body).await.unwrap();
    let mut buf = Vec::new();
    s.read_to_end(&mut buf).await.unwrap();
    let split = buf.windows(4).position(|w| w == b"\r\n\r\n").expect("http response");
    let status: u16 = String::from_utf8_lossy(&buf[9..12]).parse().unwrap();
    let headers = String::from_utf8_lossy(&buf[..split]).to_ascii_lowercase();
    let mut body = buf[split + 4..].to_vec();
    if headers.contains("transfer-encoding: chunked") {
        let mut out = Vec::new();
        let mut rest = &body[..];
        loop {
            let nl = rest.windows(2).position(|w| w == b"\r\n").unwrap();
            let n = usize::from_str_radix(String::from_utf8_lossy(&rest[..nl]).trim(), 16).unwrap();
            if n == 0 {
                break;
            }
            out.extend_from_slice(&rest[nl + 2..nl + 2 + n]);
            rest = &rest[nl + 2 + n + 2..];
        }
        body = out;
    }
    (status, body)
}

async fn get_json(port: u16, path: &str) -> serde_json::Value {
    let (code, body) = http(port, "GET", path, "text/plain", b"").await;
    assert_eq!(code, 200, "{path}: {}", String::from_utf8_lossy(&body));
    serde_json::from_slice(&body).unwrap()
}

async fn start() -> Server {
    let port = free_port();
    let gdb = free_port();
    let child = Command::new(env!("CARGO_BIN_EXE_twin-studio"))
        .args(["serve", "--host", "127.0.0.1", "--port", &port.to_string(), "--gdb-port", &gdb.to_string()])
        .args(["--web-dir", "/nonexistent", "--speed", "4"])
        .arg("--scenario-dir")
        .arg(root().join("scenarios"))
        .arg("--firmware")
        .arg(firmware("demo"))
        .env("TWIN_LOG", "warn")
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();
    let server = Server { child, port, gdb };
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Ok(mut s) = tokio::net::TcpStream::connect(("127.0.0.1", port)).await {
            let _ = s.shutdown().await;
            break;
        }
        assert!(Instant::now() < deadline, "server did not start");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    server
}

#[tokio::test(flavor = "multi_thread")]
async fn studio_end_to_end() {
    let srv = start().await;
    let health = get_json(srv.port, "/api/health").await;
    assert_eq!(health["status"], "ok");
    assert_eq!(health["backend"], "native");

    let regmap = get_json(srv.port, "/api/regmap").await;
    let order_len = regmap["order"].as_array().unwrap().len();
    assert!(order_len > 150);

    // WebSocket: hello, telemetry, then a UART loopback through the firmware shell.
    let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{}/ws", srv.port)).await.unwrap();
    let mut console = String::new();
    let mut telemetry = 0;
    let mut saw_hello = false;
    let mut sent = false;
    let mut result_ok = false;
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline && !(console.contains("status: lis3dsh=ok") && result_ok && telemetry > 3) {
        let msg = tokio::time::timeout(Duration::from_secs(5), ws.next()).await.expect("frame").unwrap().unwrap();
        let Message::Binary(data) = msg else { continue };
        match decode(&data).unwrap().1 {
            Frame::Log(v) if v["type"] == "hello" => saw_hello = true,
            Frame::Log(v) if v["type"] == "result" => result_ok = v["ok"] == true,
            Frame::Telemetry(t) => {
                telemetry += 1;
                assert_eq!(t.registers.len(), order_len, "register block matches regmap order");
                assert_eq!(t.led_duty.len(), 4);
            }
            Frame::Console(bytes) => console.extend(bytes.iter().map(|(_, b)| *b as char)),
            _ => {}
        }
        if !sent && telemetry > 0 {
            let cmd = r#"{"cmd":"stimulus","stimulus":{"type":"uart_send","text":"s"}}"#;
            ws.send(Message::Text(cmd.into())).await.unwrap();
            sent = true;
        }
    }
    assert!(saw_hello);
    // Output produced before this client subscribed is served as backlog.
    let backlog = get_json(srv.port, "/api/history").await;
    assert!(backlog["console"].as_str().unwrap().contains("TwinBoard-F407 demo"), "{backlog}");
    assert!(console.contains("status: lis3dsh=ok"), "loopback reply missing: {console}");
    assert!(result_ok);

    // REST command: inject a fault and see it in history.
    let (code, body) = http(
        srv.port,
        "POST",
        "/api/command",
        "application/json",
        br#"{"cmd":"inject_fault","fault":{"type":"device","device":"U4","fault":{"type":"disconnected"}},"duration_ms":100}"#,
    )
    .await;
    assert_eq!(code, 200, "{}", String::from_utf8_lossy(&body));
    let hist = get_json(srv.port, "/api/history").await;
    assert!(hist["faults"].as_array().unwrap().iter().any(|f| f["label"].as_str().unwrap().contains("U4")));

    let snap = get_json(srv.port, "/api/state").await;
    assert_eq!(snap["board"], "TwinBoard-F407");
    assert!(snap["power"]["avg_ma"].as_f64().unwrap() > 0.0);

    let dis = get_json(srv.port, "/api/disasm?count=8").await;
    assert_eq!(dis["lines"].as_array().unwrap().len(), 8);

    let (code, csv) = http(srv.port, "GET", "/api/report/power.csv", "text/plain", b"").await;
    assert_eq!(code, 200);
    assert!(String::from_utf8_lossy(&csv).starts_with("t_ms,total_ma"));

    let (code, metrics) = http(srv.port, "GET", "/metrics", "text/plain", b"").await;
    assert_eq!(code, 200);
    assert!(String::from_utf8_lossy(&metrics).contains("twin_ws_subscribers 1"));

    // GDB attaches to the same live session.
    let gdb_port = srv.gdb;
    let regs = tokio::task::spawn_blocking(move || {
        let mut c = twin_gdb::RspClient::connect(&format!("127.0.0.1:{gdb_port}"), Duration::from_secs(5)).unwrap();
        let r = c.read_registers().unwrap();
        let step = c.step().unwrap();
        c.detach().unwrap();
        (r, step)
    })
    .await
    .unwrap();
    assert_eq!(regs.0.len(), 23);
    assert!(regs.1.starts_with("T05"));

    // Firmware upload replaces the image.
    let elf = std::fs::read(firmware("cputest")).unwrap();
    let (code, body) = http(srv.port, "POST", "/api/firmware?name=cputest.elf", "application/octet-stream", &elf).await;
    assert_eq!(code, 200, "{}", String::from_utf8_lossy(&body));
    let info: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(info["name"], "cputest.elf");
    assert!(info["symbols"].as_array().unwrap().iter().any(|s| s["name"] == "t_crc32"));

    // Scenario API runs on a private twin.
    let (code, body) = http(srv.port, "POST", "/api/scenarios/run", "application/json", br#"{"file":"boot-smoke"}"#).await;
    assert_eq!(code, 200, "{}", String::from_utf8_lossy(&body));
    let rep: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(rep["passed"], true);
    let (code, _) = http(srv.port, "POST", "/api/scenarios/run", "application/json", br#"{"file":"../etc/passwd"}"#).await;
    assert_eq!(code, 400);
}
