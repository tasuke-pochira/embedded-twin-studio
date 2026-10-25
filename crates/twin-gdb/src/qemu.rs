//! Launch QEMU (STM32F405 `netduinoplus2` machine) halted with its gdbstub
//! enabled: the "QEMU + GDB stub" backend and the reference for lockstep
//! verification of the twin's CPU core.

use crate::client::RspClient;
use std::io::{self, Read};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone, Debug)]
pub struct QemuOptions {
    pub binary: PathBuf,
    pub machine: String,
    pub semihosting: bool,
    /// Index of the USART routed to stdout (0 = USART1, 1 = USART2, ...).
    pub console_usart: usize,
}

impl Default for QemuOptions {
    fn default() -> Self {
        QemuOptions { binary: "qemu-system-arm".into(), machine: "netduinoplus2".into(), semihosting: true, console_usart: 1 }
    }
}

pub struct QemuInstance {
    child: Child,
    pub port: u16,
    /// QEMU's stdout: routed USART output and semihosting text.
    pub output: Arc<Mutex<Vec<u8>>>,
}

/// Whether a QEMU binary is runnable on this host.
pub fn available(binary: &Path) -> bool {
    Command::new(binary).arg("--version").stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false)
}

fn free_port() -> io::Result<u16> {
    Ok(TcpListener::bind("127.0.0.1:0")?.local_addr()?.port())
}

impl QemuInstance {
    pub fn launch(elf: &Path, opts: &QemuOptions) -> io::Result<QemuInstance> {
        let port = free_port()?;
        let mut cmd = Command::new(&opts.binary);
        cmd.arg("-M").arg(&opts.machine).arg("-kernel").arg(elf);
        cmd.args(["-nographic", "-monitor", "none", "-S"]);
        cmd.arg("-gdb").arg(format!("tcp:127.0.0.1:{port}"));
        for i in 0..=opts.console_usart {
            cmd.arg("-serial").arg(if i == opts.console_usart { "stdio" } else { "null" });
        }
        if opts.semihosting {
            cmd.args(["-semihosting-config", "enable=on,target=native"]);
        }
        cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
        let mut child = cmd.spawn().map_err(|e| io::Error::new(e.kind(), format!("starting {}: {e}", opts.binary.display())))?;
        let output = Arc::new(Mutex::new(Vec::new()));
        if let Some(mut out) = child.stdout.take() {
            let sink = output.clone();
            std::thread::spawn(move || {
                let mut buf = [0u8; 4096];
                while let Ok(n) = out.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    sink.lock().unwrap().extend_from_slice(&buf[..n]);
                }
            });
        }
        Ok(QemuInstance { child, port, output })
    }

    pub fn connect(&self) -> io::Result<RspClient> {
        RspClient::connect(&format!("127.0.0.1:{}", self.port), Duration::from_secs(10))
    }

    pub fn output_text(&self) -> String {
        String::from_utf8_lossy(&self.output.lock().unwrap()).into_owned()
    }
}

impl Drop for QemuInstance {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
