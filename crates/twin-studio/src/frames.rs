//! Builds TWF1 frames from the twin's state and recorder queues.

use bytes::Bytes;
use serde_json::json;
use twin_core::cpu::CpuState;
use twin_core::cpu::instr::MemSize;
use twin_core::trace::{BusEvent, TimedBusEvent};
use twin_engine::Twin;
use twin_proto::*;

/// Session-level state shown in telemetry.
#[derive(Clone, Copy, Debug, Default)]
pub struct SessionView {
    pub run_state: u8,
    pub gdb_attached: bool,
    pub speed: f32,
    pub realtime: f32,
    pub mips: f32,
}

const MAX_EDGES_PER_FRAME: usize = 20_000;
const MAX_POWER_PER_FRAME: usize = 120;

pub fn telemetry(t: &mut Twin, view: &SessionView) -> Telemetry {
    let m = &mut t.machine;
    let r = m.cpu.regs();
    let mut regs = [0u32; 23];
    regs[..16].copy_from_slice(&r.r);
    regs[16] = r.xpsr;
    regs[17] = r.msp;
    regs[18] = r.psp;
    regs[19] = r.primask;
    regs[20] = r.basepri;
    regs[21] = r.faultmask;
    regs[22] = r.control;
    let mut gpio = [(0u32, 0u32); 9];
    for (i, g) in m.soc.gpio.iter().enumerate() {
        gpio[i] = (g.moder, (g.odr & 0xFFFF) | (g.idr() << 16));
    }
    let registers = twin_core::regmap::register_list().iter().map(|(_, _, addr)| m.soc.peek(*addr, MemSize::Word).unwrap_or(0)).collect();
    let leds = m.soc.devices.leds.clone();
    let led_duty = leds.iter().map(|l| m.soc.led_duty(l) as f32).collect();
    let buttons = m.soc.devices.buttons.iter().map(|b| b.pressed as u8).collect();
    let p = &t.last_power;
    let scs = &m.soc.scs;
    Telemetry {
        t_ps: m.time_ps(),
        cycles: m.cycles(),
        instructions: m.cpu.instr_count,
        run_state: view.run_state,
        core_state: core_state_of(m) as u8,
        gdb_attached: view.gdb_attached as u8,
        flags: 0,
        hclk_hz: m.soc.clocks.hclk as u32,
        regs,
        speed: view.speed,
        realtime: view.realtime,
        mips: view.mips,
        power: [
            p.total_ma as f32,
            p.core_ma as f32,
            p.peripherals_ma as f32,
            p.leds_ma as f32,
            p.devices_ma as f32,
            p.board_ma as f32,
            p.cpu_active as f32,
        ],
        avg_ma: t.power.totals.avg_ma(m.soc.vdd) as f32,
        energy_mj: t.power.totals.total_mj as f32,
        junction_c: t.thermal.junction_c as f32,
        board_c: t.thermal.board_c as f32,
        ambient_c: t.env.ambient_c as f32,
        vdd: m.soc.vdd as f32,
        nvic: [scs.pending, scs.active, scs.enabled],
        gpio,
        led_duty,
        buttons,
        registers,
    }
}

pub fn core_state_of(m: &twin_core::Machine) -> CoreState {
    if !m.powered {
        return CoreState::HeldInReset;
    }
    match m.cpu.state {
        CpuState::Running => CoreState::Running,
        CpuState::Sleeping { deep: true, .. } => CoreState::DeepSleep,
        CpuState::Sleeping { .. } => CoreState::Sleep,
        CpuState::Lockup => CoreState::Lockup,
    }
}

fn bus_record(t: &Twin, e: &TimedBusEvent) -> BusRecord {
    let mut r = BusRecord { t_ps: e.t_ps, kind: 0, bus: 0, b0: 0, b1: 0, flags: 0, device: 0, aux: 0 };
    let spi_index = |id: &str| t.board.spi_devices.iter().position(|d| d.id == id).map(|i| i as u8);
    match &e.event {
        BusEvent::UartTx { usart, byte } => {
            r.kind = bus::UART_TX;
            r.bus = *usart;
            r.b0 = *byte;
        }
        BusEvent::UartRx { usart, byte, framing_error, overrun } => {
            r.kind = bus::UART_RX;
            r.bus = *usart;
            r.b0 = *byte;
            r.flags = (*framing_error as u8) | ((*overrun as u8) << 1);
        }
        BusEvent::SpiSelect { spi, device } | BusEvent::SpiDeselect { spi, device } => {
            r.kind = if matches!(e.event, BusEvent::SpiSelect { .. }) { bus::SPI_SELECT } else { bus::SPI_DESELECT };
            r.bus = *spi;
            r.device = spi_index(device).unwrap_or(0xFF);
        }
        BusEvent::SpiXfer { spi, mosi, miso, device } => {
            r.kind = bus::SPI_XFER;
            r.bus = *spi;
            r.b0 = *mosi;
            r.b1 = *miso;
            r.device = device.as_deref().and_then(spi_index).unwrap_or(0xFF);
        }
        BusEvent::I2cStart { i2c, repeated } => {
            r.kind = bus::I2C_START;
            r.bus = *i2c;
            r.flags = *repeated as u8;
        }
        BusEvent::I2cAddr { i2c, addr, read, ack } => {
            r.kind = bus::I2C_ADDR;
            r.bus = *i2c;
            r.b0 = *addr;
            r.flags = (*read as u8) | ((*ack as u8) << 1);
        }
        BusEvent::I2cData { i2c, byte, write, ack } => {
            r.kind = bus::I2C_DATA;
            r.bus = *i2c;
            r.b0 = *byte;
            r.flags = (*write as u8) | ((*ack as u8) << 1);
        }
        BusEvent::I2cStop { i2c } => {
            r.kind = bus::I2C_STOP;
            r.bus = *i2c;
        }
        BusEvent::Irq { exc } => {
            r.kind = bus::IRQ;
            r.aux = *exc;
        }
        BusEvent::Reset { cause } => {
            r.kind = bus::RESET;
            r.b0 = match cause.as_str() {
                "power-on" => 0,
                "pin" => 1,
                "software" => 2,
                "iwdg" => 3,
                "brownout" => 4,
                _ => 0xFF,
            };
        }
        BusEvent::Fault { .. } => r.kind = bus::FAULT,
    }
    r
}

/// Average power samples into at most `max` records.
fn decimate_power(samples: &[twin_engine::power::PowerSample], max: usize) -> Vec<PowerRecord> {
    if samples.is_empty() {
        return Vec::new();
    }
    let group = samples.len().div_ceil(max);
    samples
        .chunks(group)
        .map(|c| {
            let n = c.len() as f64;
            let avg = |f: fn(&twin_engine::power::PowerSample) -> f64| (c.iter().map(f).sum::<f64>() / n) as f32;
            PowerRecord {
                t_ps: c.last().unwrap().t_ps,
                values: [
                    avg(|s| s.total_ma),
                    avg(|s| s.core_ma),
                    avg(|s| s.peripherals_ma),
                    avg(|s| s.leds_ma),
                    avg(|s| s.devices_ma),
                    avg(|s| s.board_ma),
                    avg(|s| s.cpu_active),
                ],
            }
        })
        .collect()
}

/// Drain the recorder's pending queues into frames. `encode` is false when
/// nobody is listening (queues are still drained so they stay bounded).
pub fn drain(t: &mut Twin, enc: &mut Encoder, sent_faults: &mut usize, encode: bool) -> Vec<Bytes> {
    let mut out = Vec::new();
    let rec = &mut t.recorder;
    let edges: Vec<Edge> = rec.edges_pending.drain(..).map(|e| Edge { t_ps: e.t_ps, port: e.port, pin: e.pin, level: e.level }).collect();
    let bus_events: Vec<TimedBusEvent> = std::mem::take(&mut rec.bus_pending);
    let mut console: Vec<(u8, u8)> = std::mem::take(&mut rec.console_pending);
    console.extend(rec.semihost_pending.drain(..).map(|b| (CHANNEL_SEMIHOST, b)));
    console.extend(rec.itm_pending.drain(..).map(|b| (CHANNEL_ITM, b)));
    let power: Vec<_> = std::mem::take(&mut rec.power_pending);
    let diags: Vec<_> = std::mem::take(&mut rec.diagnostics_pending);
    if !encode {
        *sent_faults = t.faults.history.len();
        return out;
    }
    for chunk in edges.chunks(MAX_EDGES_PER_FRAME) {
        out.push(enc.edges(chunk));
    }
    if !bus_events.is_empty() {
        let recs: Vec<BusRecord> = bus_events.iter().map(|e| bus_record(t, e)).collect();
        for chunk in recs.chunks(20_000) {
            out.push(enc.bus_events(chunk));
        }
    }
    if !console.is_empty() {
        out.push(enc.console(&console));
    }
    if !power.is_empty() {
        out.push(enc.power(&decimate_power(&power, MAX_POWER_PER_FRAME)));
    }
    for d in diags {
        out.push(enc.log(&json!({
            "type": "diag",
            "t_ps": d.t_ps,
            "severity": d.severity,
            "source": d.source,
            "message": d.message,
        })));
    }
    // Fault history: new records and reverts.
    for f in t.faults.history.iter().skip(*sent_faults) {
        out.push(enc.log(&json!({ "type": "fault", "id": f.id, "t_ps": f.t_ps, "label": f.label, "detail": f.detail })));
    }
    *sent_faults = t.faults.history.len();
    out
}
