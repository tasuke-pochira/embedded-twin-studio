//! twin-studio: the Embedded Digital Twin Studio server and CLI.

mod cli;
mod frames;
mod gdb_bridge;
mod qemu_backend;
mod server;
mod sim;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use twin_engine::{Twin, TwinOptions};

#[derive(Parser)]
#[command(name = "twin-studio", version, about = "Embedded Digital Twin Studio — STM32F407 digital twin server and CLI")]
struct Cli {
    /// Log filter (tracing EnvFilter syntax).
    #[arg(long, global = true, env = "TWIN_LOG", default_value = "info")]
    log: String,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Copy, Clone, Debug, ValueEnum)]
enum Backend {
    /// Built-in cycle-approximate twin (full physics, power, faults).
    Native,
    /// QEMU netduinoplus2 observed through its GDB stub.
    Qemu,
}

#[derive(Subcommand)]
enum Cmd {
    /// Serve the Studio web UI, REST API, WebSocket telemetry and GDB stub.
    Serve {
        #[arg(long, env = "TWIN_BOARD")]
        board: Option<PathBuf>,
        /// Firmware loaded at start (ELF, Intel HEX or raw .bin at 0x08000000).
        #[arg(long, env = "TWIN_FIRMWARE")]
        firmware: Option<PathBuf>,
        #[arg(long, env = "TWIN_HOST", default_value = "127.0.0.1")]
        host: String,
        #[arg(long, env = "TWIN_PORT", default_value_t = 8080)]
        port: u16,
        /// GDB remote port (0 disables).
        #[arg(long, env = "TWIN_GDB_PORT", default_value_t = 3333)]
        gdb_port: u16,
        #[arg(long, env = "TWIN_WEB_DIR", default_value = "web/dist")]
        web_dir: PathBuf,
        #[arg(long, env = "TWIN_SCENARIO_DIR", default_value = "scenarios")]
        scenario_dir: PathBuf,
        /// Simulated seconds per wall second (0 = unthrottled).
        #[arg(long, default_value_t = 1.0)]
        speed: f64,
        #[arg(long, default_value_t = 1)]
        seed: u64,
        #[arg(long, value_enum, default_value_t = Backend::Native)]
        backend: Backend,
        #[arg(long, default_value = "qemu-system-arm")]
        qemu: PathBuf,
        /// Start paused instead of running.
        #[arg(long)]
        paused: bool,
    },
    /// Run firmware headless and write snapshot + reports (CI).
    Run {
        #[arg(long)]
        firmware: Option<PathBuf>,
        #[arg(long)]
        board: Option<PathBuf>,
        #[arg(long, default_value_t = 2000.0)]
        duration_ms: f64,
        #[arg(long, default_value_t = 1)]
        seed: u64,
        /// Run a scenario file instead (firmware/duration come from it).
        #[arg(long)]
        scenario: Option<PathBuf>,
        #[arg(long, default_value = "out")]
        out: PathBuf,
    },
    /// Run scenario files and report pass/fail (optionally JUnit XML).
    Scenario {
        files: Vec<PathBuf>,
        #[arg(long)]
        out: Option<PathBuf>,
        #[arg(long)]
        junit: Option<PathBuf>,
        /// Override the firmware image of every scenario.
        #[arg(long)]
        firmware: Option<PathBuf>,
    },
    /// Compare two snapshots and print a Markdown report.
    Diff {
        base: PathBuf,
        head: PathBuf,
        #[arg(long)]
        markdown: Option<PathBuf>,
        #[arg(long)]
        fail_on_regression: bool,
    },
    /// Disassemble firmware with the twin's decoder.
    Disasm {
        firmware: PathBuf,
        #[arg(long)]
        symbol: Option<String>,
        #[arg(long, value_parser = parse_u32)]
        addr: Option<u32>,
        #[arg(long, default_value_t = 40)]
        count: usize,
    },
    /// Standalone GDB server on a twin (no UI).
    Gdb {
        firmware: PathBuf,
        #[arg(long)]
        board: Option<PathBuf>,
        #[arg(long, default_value_t = 3333)]
        port: u16,
    },
    /// Sample CPU and peripheral registers of firmware running in QEMU.
    QemuInspect {
        firmware: PathBuf,
        #[arg(long, default_value_t = 5)]
        samples: usize,
        #[arg(long, default_value_t = 200)]
        interval_ms: u64,
        /// Peripherals to show (default: all non-zero).
        #[arg(long, value_delimiter = ',')]
        peripheral: Vec<String>,
        #[arg(long, default_value = "qemu-system-arm")]
        qemu: PathBuf,
    },
    /// Describe the board and the modelled register map.
    Info {
        #[arg(long)]
        board: Option<PathBuf>,
    },
}

fn parse_u32(s: &str) -> Result<u32, String> {
    let s = s.trim();
    match s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        Some(h) => u32::from_str_radix(h, 16),
        None => s.parse(),
    }
    .map_err(|e| e.to_string())
}

fn main() {
    let args = Cli::parse();
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_new(&args.log).unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")))
        .with_target(false)
        .init();
    let code = match dispatch(args.cmd) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("error: {e:#}");
            2
        }
    };
    std::process::exit(code);
}

fn dispatch(cmd: Cmd) -> Result<i32> {
    match cmd {
        Cmd::Serve { board, firmware, host, port, gdb_port, web_dir, scenario_dir, speed, seed, backend, qemu, paused } => {
            let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
            rt.block_on(serve(ServeOpts {
                board,
                firmware,
                host,
                port,
                gdb_port,
                web_dir,
                scenario_dir,
                speed,
                seed,
                backend,
                qemu,
                paused,
            }))?;
            Ok(0)
        }
        Cmd::Run { firmware, board, duration_ms, seed, scenario, out } => {
            cli::run(cli::RunOpts { firmware, board, duration_ms, seed, scenario, out })
        }
        Cmd::Scenario { files, out, junit, firmware } => cli::scenarios(&files, out.as_deref(), junit.as_deref(), firmware.as_deref()),
        Cmd::Diff { base, head, markdown, fail_on_regression } => cli::diff(&base, &head, markdown.as_deref(), fail_on_regression),
        Cmd::Disasm { firmware, symbol, addr, count } => cli::disasm(&firmware, symbol.as_deref(), addr, count),
        Cmd::Gdb { firmware, board, port } => cli::gdb(&firmware, board.as_deref(), port),
        Cmd::QemuInspect { firmware, samples, interval_ms, peripheral, qemu } => {
            cli::qemu_inspect(&firmware, samples, interval_ms, &peripheral, &qemu)
        }
        Cmd::Info { board } => cli::info(board.as_deref()),
    }
}

struct ServeOpts {
    board: Option<PathBuf>,
    firmware: Option<PathBuf>,
    host: String,
    port: u16,
    gdb_port: u16,
    web_dir: PathBuf,
    scenario_dir: PathBuf,
    speed: f64,
    seed: u64,
    backend: Backend,
    qemu: PathBuf,
    paused: bool,
}

async fn serve(o: ServeOpts) -> Result<()> {
    let board = cli::load_board(o.board.as_deref())?;
    let firmware = match &o.firmware {
        Some(p) => {
            let bytes = std::fs::read(p).with_context(|| format!("reading firmware {}", p.display()))?;
            Some((p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "firmware".into()), bytes))
        }
        None => None,
    };
    let (sim, backend_name, gdb_port) = match o.backend {
        Backend::Native => {
            let mut twin = Twin::new(board.clone(), TwinOptions { seed: o.seed, ..Default::default() });
            if let Some((name, bytes)) = &firmware {
                twin.load_firmware(name, bytes).map_err(anyhow::Error::msg)?;
                tracing::info!(firmware = %name, "firmware loaded");
            }
            let sim = sim::spawn(twin, o.speed, !o.paused);
            let gdb = if o.gdb_port != 0 {
                let addr = format!("{}:{}", o.host, o.gdb_port);
                let port = gdb_bridge::spawn(addr.clone(), sim.clone()).with_context(|| format!("binding GDB port {addr}"))?;
                tracing::info!("GDB stub on {}:{port}", o.host);
                Some(port)
            } else {
                None
            };
            (sim, "native", gdb)
        }
        Backend::Qemu => {
            if !twin_gdb::qemu::available(&o.qemu) {
                anyhow::bail!("{} not found; install QEMU or use --backend native", o.qemu.display());
            }
            (qemu_backend::spawn(&board, firmware, o.qemu.clone(), !o.paused), "qemu", None)
        }
    };
    let web_dir = o.web_dir.exists().then_some(o.web_dir.clone());
    if web_dir.is_none() {
        tracing::warn!(dir = %o.web_dir.display(), "web UI not found; serving API only (run `make web`)");
    }
    let state = Arc::new(server::AppState { sim, board, scenario_dir: o.scenario_dir, backend: backend_name, gdb_port });
    let app = server::router(state, web_dir);
    let addr: SocketAddr = format!("{}:{}", o.host, o.port).parse().context("invalid --host/--port")?;
    let listener = tokio::net::TcpListener::bind(addr).await.with_context(|| format!("binding {addr}"))?;
    tracing::info!("Studio on http://{}", listener.local_addr()?);
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
            tracing::info!("shutting down");
        })
        .await?;
    Ok(())
}
