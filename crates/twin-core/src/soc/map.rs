//! STM32F407 memory map, peripheral clock gates, alternate-function routing
//! and interrupt assignments (RM0090 §2.3, DS8626 table 9).

use crate::periph::rcc::BusId;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum PeriphId {
    Tim(u8),
    Spi(u8),
    Usart(u8),
    I2c(u8),
    Adc,
    AdcCommon,
    Gpio(u8),
    Rcc,
    FlashIf,
    Pwr,
    Crc,
    Iwdg,
    Exti,
    Syscfg,
    Unmodeled(&'static str),
}

impl PeriphId {
    pub fn name(&self) -> String {
        match self {
            PeriphId::Tim(n) => format!("TIM{n}"),
            PeriphId::Spi(n) => format!("SPI{n}"),
            PeriphId::Usart(n) => format!("USART{n}"),
            PeriphId::I2c(n) => format!("I2C{n}"),
            PeriphId::Adc => "ADC1".into(),
            PeriphId::AdcCommon => "ADC_Common".into(),
            PeriphId::Gpio(p) => format!("GPIO{}", (b'A' + p) as char),
            PeriphId::Rcc => "RCC".into(),
            PeriphId::FlashIf => "FLASH".into(),
            PeriphId::Pwr => "PWR".into(),
            PeriphId::Crc => "CRC".into(),
            PeriphId::Iwdg => "IWDG".into(),
            PeriphId::Exti => "EXTI".into(),
            PeriphId::Syscfg => "SYSCFG".into(),
            PeriphId::Unmodeled(n) => (*n).into(),
        }
    }
}

/// (base, size, id)
const PERIPHS: &[(u32, u32, PeriphId)] = &[
    (0x4000_0000, 0x400, PeriphId::Tim(2)),
    (0x4000_0400, 0x400, PeriphId::Tim(3)),
    (0x4000_0800, 0x400, PeriphId::Tim(4)),
    (0x4000_0C00, 0x400, PeriphId::Tim(5)),
    (0x4000_1000, 0x400, PeriphId::Tim(6)),
    (0x4000_1400, 0x400, PeriphId::Tim(7)),
    (0x4000_1800, 0x400, PeriphId::Unmodeled("TIM12")),
    (0x4000_1C00, 0x400, PeriphId::Unmodeled("TIM13")),
    (0x4000_2000, 0x400, PeriphId::Unmodeled("TIM14")),
    (0x4000_2800, 0x400, PeriphId::Unmodeled("RTC/BKP")),
    (0x4000_2C00, 0x400, PeriphId::Unmodeled("WWDG")),
    (0x4000_3000, 0x400, PeriphId::Iwdg),
    (0x4000_3400, 0x400, PeriphId::Unmodeled("I2S2ext")),
    (0x4000_3800, 0x400, PeriphId::Spi(2)),
    (0x4000_3C00, 0x400, PeriphId::Spi(3)),
    (0x4000_4000, 0x400, PeriphId::Unmodeled("I2S3ext")),
    (0x4000_4400, 0x400, PeriphId::Usart(2)),
    (0x4000_4800, 0x400, PeriphId::Usart(3)),
    (0x4000_4C00, 0x400, PeriphId::Unmodeled("UART4")),
    (0x4000_5000, 0x400, PeriphId::Unmodeled("UART5")),
    (0x4000_5400, 0x400, PeriphId::I2c(1)),
    (0x4000_5800, 0x400, PeriphId::I2c(2)),
    (0x4000_5C00, 0x400, PeriphId::I2c(3)),
    (0x4000_6400, 0x400, PeriphId::Unmodeled("CAN1")),
    (0x4000_6800, 0x400, PeriphId::Unmodeled("CAN2")),
    (0x4000_7000, 0x400, PeriphId::Pwr),
    (0x4000_7400, 0x400, PeriphId::Unmodeled("DAC")),
    (0x4001_0000, 0x400, PeriphId::Tim(1)),
    (0x4001_0400, 0x400, PeriphId::Unmodeled("TIM8")),
    (0x4001_1000, 0x400, PeriphId::Usart(1)),
    (0x4001_1400, 0x400, PeriphId::Usart(6)),
    (0x4001_2000, 0x100, PeriphId::Adc),
    (0x4001_2100, 0x200, PeriphId::Unmodeled("ADC2/ADC3")),
    (0x4001_2300, 0x100, PeriphId::AdcCommon),
    (0x4001_2C00, 0x400, PeriphId::Unmodeled("SDIO")),
    (0x4001_3000, 0x400, PeriphId::Spi(1)),
    (0x4001_3800, 0x400, PeriphId::Syscfg),
    (0x4001_3C00, 0x400, PeriphId::Exti),
    (0x4001_4000, 0x400, PeriphId::Unmodeled("TIM9")),
    (0x4001_4400, 0x400, PeriphId::Unmodeled("TIM10")),
    (0x4001_4800, 0x400, PeriphId::Unmodeled("TIM11")),
    (0x4002_0000, 0x400, PeriphId::Gpio(0)),
    (0x4002_0400, 0x400, PeriphId::Gpio(1)),
    (0x4002_0800, 0x400, PeriphId::Gpio(2)),
    (0x4002_0C00, 0x400, PeriphId::Gpio(3)),
    (0x4002_1000, 0x400, PeriphId::Gpio(4)),
    (0x4002_1400, 0x400, PeriphId::Gpio(5)),
    (0x4002_1800, 0x400, PeriphId::Gpio(6)),
    (0x4002_1C00, 0x400, PeriphId::Gpio(7)),
    (0x4002_2000, 0x400, PeriphId::Gpio(8)),
    (0x4002_3000, 0x400, PeriphId::Crc),
    (0x4002_3800, 0x400, PeriphId::Rcc),
    (0x4002_3C00, 0x400, PeriphId::FlashIf),
    (0x4002_6000, 0x400, PeriphId::Unmodeled("DMA1")),
    (0x4002_6400, 0x400, PeriphId::Unmodeled("DMA2")),
    (0x4002_8000, 0x1400, PeriphId::Unmodeled("ETH")),
    (0x4004_0000, 0x4_0000, PeriphId::Unmodeled("USB_OTG_HS")),
    (0x5000_0000, 0x4_0000, PeriphId::Unmodeled("USB_OTG_FS")),
    (0x5005_0000, 0x400, PeriphId::Unmodeled("DCMI")),
    (0x5006_0800, 0x400, PeriphId::Unmodeled("RNG")),
    (0xA000_0000, 0x1000, PeriphId::Unmodeled("FSMC")),
];

pub fn decode_periph(addr: u32) -> Option<(PeriphId, u32)> {
    let idx = PERIPHS.partition_point(|(base, _, _)| *base <= addr);
    if idx == 0 {
        return None;
    }
    let (base, size, id) = PERIPHS[idx - 1];
    (addr < base + size).then_some((id, base))
}

pub fn periph_base(id: PeriphId) -> Option<u32> {
    PERIPHS.iter().find(|(_, _, p)| *p == id).map(|(b, _, _)| *b)
}

/// RCC enable bit gating the peripheral's bus clock.
pub fn clock_gate(id: PeriphId) -> Option<(BusId, u32)> {
    Some(match id {
        PeriphId::Tim(1) => (BusId::Apb2, 0),
        PeriphId::Tim(n) => (BusId::Apb1, n as u32 - 2),
        PeriphId::Spi(1) => (BusId::Apb2, 12),
        PeriphId::Spi(n) => (BusId::Apb1, 12 + n as u32),
        PeriphId::Usart(1) => (BusId::Apb2, 4),
        PeriphId::Usart(6) => (BusId::Apb2, 5),
        PeriphId::Usart(n) => (BusId::Apb1, 15 + n as u32),
        PeriphId::I2c(n) => (BusId::Apb1, 20 + n as u32),
        PeriphId::Adc | PeriphId::AdcCommon => (BusId::Apb2, 8),
        PeriphId::Gpio(p) => (BusId::Ahb1, p as u32),
        PeriphId::Pwr => (BusId::Apb1, 28),
        PeriphId::Crc => (BusId::Ahb1, 12),
        PeriphId::Syscfg => (BusId::Apb2, 14),
        _ => return None,
    })
}

/// The peripheral reset by RCC xxxRSTR bit `bit` on `bus`.
pub fn reset_target(bus: BusId, bit: u32) -> Option<PeriphId> {
    let all = [
        PeriphId::Tim(1),
        PeriphId::Tim(2),
        PeriphId::Tim(3),
        PeriphId::Tim(4),
        PeriphId::Tim(5),
        PeriphId::Tim(6),
        PeriphId::Tim(7),
        PeriphId::Spi(1),
        PeriphId::Spi(2),
        PeriphId::Spi(3),
        PeriphId::Usart(1),
        PeriphId::Usart(2),
        PeriphId::Usart(3),
        PeriphId::Usart(6),
        PeriphId::I2c(1),
        PeriphId::I2c(2),
        PeriphId::I2c(3),
        PeriphId::Adc,
        PeriphId::Gpio(0),
        PeriphId::Gpio(1),
        PeriphId::Gpio(2),
        PeriphId::Gpio(3),
        PeriphId::Gpio(4),
        PeriphId::Gpio(5),
        PeriphId::Gpio(6),
        PeriphId::Gpio(7),
        PeriphId::Gpio(8),
        PeriphId::Crc,
        PeriphId::Syscfg,
        PeriphId::Pwr,
    ];
    all.into_iter().find(|p| clock_gate(*p) == Some((bus, bit)))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AfSignal {
    TimCh(u8, u8),
    UsartTx(u8),
    UsartRx(u8),
    SpiSck(u8),
    SpiMiso(u8),
    SpiMosi(u8),
    I2cScl(u8),
    I2cSda(u8),
}

macro_rules! af {
    ($($port:literal $pin:literal $af:literal $sig:expr;)*) => {
        &[$(($port - b'A', $pin, $af, $sig)),*]
    };
}

use AfSignal::*;
/// (port, pin, AF number, signal) for the modelled peripherals.
pub const AF_TABLE: &[(u8, u8, u8, AfSignal)] = af! {
    b'A' 8 1 TimCh(1, 0); b'E' 9 1 TimCh(1, 0); b'A' 9 1 TimCh(1, 1); b'E' 11 1 TimCh(1, 1);
    b'A' 10 1 TimCh(1, 2); b'E' 13 1 TimCh(1, 2); b'A' 11 1 TimCh(1, 3); b'E' 14 1 TimCh(1, 3);
    b'A' 0 1 TimCh(2, 0); b'A' 5 1 TimCh(2, 0); b'A' 15 1 TimCh(2, 0); b'A' 1 1 TimCh(2, 1); b'B' 3 1 TimCh(2, 1);
    b'A' 2 1 TimCh(2, 2); b'B' 10 1 TimCh(2, 2); b'A' 3 1 TimCh(2, 3); b'B' 11 1 TimCh(2, 3);
    b'A' 6 2 TimCh(3, 0); b'B' 4 2 TimCh(3, 0); b'C' 6 2 TimCh(3, 0); b'A' 7 2 TimCh(3, 1); b'B' 5 2 TimCh(3, 1);
    b'C' 7 2 TimCh(3, 1); b'B' 0 2 TimCh(3, 2); b'C' 8 2 TimCh(3, 2); b'B' 1 2 TimCh(3, 3); b'C' 9 2 TimCh(3, 3);
    b'B' 6 2 TimCh(4, 0); b'D' 12 2 TimCh(4, 0); b'B' 7 2 TimCh(4, 1); b'D' 13 2 TimCh(4, 1);
    b'B' 8 2 TimCh(4, 2); b'D' 14 2 TimCh(4, 2); b'B' 9 2 TimCh(4, 3); b'D' 15 2 TimCh(4, 3);
    b'A' 0 2 TimCh(5, 0); b'A' 1 2 TimCh(5, 1); b'A' 2 2 TimCh(5, 2); b'A' 3 2 TimCh(5, 3);
    b'A' 9 7 UsartTx(1); b'B' 6 7 UsartTx(1); b'A' 10 7 UsartRx(1); b'B' 7 7 UsartRx(1);
    b'A' 2 7 UsartTx(2); b'D' 5 7 UsartTx(2); b'A' 3 7 UsartRx(2); b'D' 6 7 UsartRx(2);
    b'B' 10 7 UsartTx(3); b'C' 10 7 UsartTx(3); b'D' 8 7 UsartTx(3); b'B' 11 7 UsartRx(3); b'C' 11 7 UsartRx(3); b'D' 9 7 UsartRx(3);
    b'C' 6 8 UsartTx(6); b'G' 14 8 UsartTx(6); b'C' 7 8 UsartRx(6); b'G' 9 8 UsartRx(6);
    b'A' 5 5 SpiSck(1); b'B' 3 5 SpiSck(1); b'A' 6 5 SpiMiso(1); b'B' 4 5 SpiMiso(1); b'A' 7 5 SpiMosi(1); b'B' 5 5 SpiMosi(1);
    b'B' 10 5 SpiSck(2); b'B' 13 5 SpiSck(2); b'I' 1 5 SpiSck(2); b'B' 14 5 SpiMiso(2); b'C' 2 5 SpiMiso(2); b'I' 2 5 SpiMiso(2);
    b'B' 15 5 SpiMosi(2); b'C' 3 5 SpiMosi(2); b'I' 3 5 SpiMosi(2);
    b'B' 3 6 SpiSck(3); b'C' 10 6 SpiSck(3); b'B' 4 6 SpiMiso(3); b'C' 11 6 SpiMiso(3); b'B' 5 6 SpiMosi(3); b'C' 12 6 SpiMosi(3);
    b'B' 6 4 I2cScl(1); b'B' 8 4 I2cScl(1); b'B' 7 4 I2cSda(1); b'B' 9 4 I2cSda(1);
    b'B' 10 4 I2cScl(2); b'F' 1 4 I2cScl(2); b'H' 4 4 I2cScl(2); b'B' 11 4 I2cSda(2); b'F' 0 4 I2cSda(2); b'H' 5 4 I2cSda(2);
    b'A' 8 4 I2cScl(3); b'H' 7 4 I2cScl(3); b'C' 9 4 I2cSda(3); b'H' 8 4 I2cSda(3);
};

pub fn af_signal(port: u8, pin: u8, af: u8) -> Option<AfSignal> {
    AF_TABLE.iter().find(|(p, n, a, _)| *p == port && *n == pin && *a == af).map(|e| e.3)
}

/// AF number that maps `signal` onto (port, pin), if that pin can carry it.
pub fn af_for(port: u8, pin: u8, signal: AfSignal) -> Option<u8> {
    AF_TABLE.iter().find(|(p, n, _, s)| *p == port && *n == pin && *s == signal).map(|e| e.2)
}

/// ADC123_INx input pins for channels 0..15.
pub const ADC_PINS: [(u8, u8); 16] =
    [(0, 0), (0, 1), (0, 2), (0, 3), (0, 4), (0, 5), (0, 6), (0, 7), (1, 0), (1, 1), (2, 0), (2, 1), (2, 2), (2, 3), (2, 4), (2, 5)];

pub mod irq {
    pub const FLASH: usize = 4;
    pub const ADC: usize = 18;
    pub const TIM1_UP: usize = 25;
    pub const TIM1_CC: usize = 27;
    pub const TIM2: usize = 28;
    pub const TIM3: usize = 29;
    pub const TIM4: usize = 30;
    pub const I2C1_EV: usize = 31;
    pub const I2C1_ER: usize = 32;
    pub const I2C2_EV: usize = 33;
    pub const I2C2_ER: usize = 34;
    pub const SPI1: usize = 35;
    pub const SPI2: usize = 36;
    pub const USART1: usize = 37;
    pub const USART2: usize = 38;
    pub const USART3: usize = 39;
    pub const TIM5: usize = 50;
    pub const SPI3: usize = 51;
    pub const TIM6: usize = 54;
    pub const TIM7: usize = 55;
    pub const USART6: usize = 71;
    pub const I2C3_EV: usize = 72;
    pub const I2C3_ER: usize = 73;
}

/// Human-readable exception names (system exceptions and STM32F407 IRQs).
pub fn exception_name(exc: usize) -> String {
    const SYS: [&str; 16] = [
        "",
        "Reset",
        "NMI",
        "HardFault",
        "MemManage",
        "BusFault",
        "UsageFault",
        "",
        "",
        "",
        "",
        "SVCall",
        "DebugMon",
        "",
        "PendSV",
        "SysTick",
    ];
    const IRQ: [&str; 82] = [
        "WWDG",
        "PVD",
        "TAMP_STAMP",
        "RTC_WKUP",
        "FLASH",
        "RCC",
        "EXTI0",
        "EXTI1",
        "EXTI2",
        "EXTI3",
        "EXTI4",
        "DMA1_Stream0",
        "DMA1_Stream1",
        "DMA1_Stream2",
        "DMA1_Stream3",
        "DMA1_Stream4",
        "DMA1_Stream5",
        "DMA1_Stream6",
        "ADC",
        "CAN1_TX",
        "CAN1_RX0",
        "CAN1_RX1",
        "CAN1_SCE",
        "EXTI9_5",
        "TIM1_BRK_TIM9",
        "TIM1_UP_TIM10",
        "TIM1_TRG_COM_TIM11",
        "TIM1_CC",
        "TIM2",
        "TIM3",
        "TIM4",
        "I2C1_EV",
        "I2C1_ER",
        "I2C2_EV",
        "I2C2_ER",
        "SPI1",
        "SPI2",
        "USART1",
        "USART2",
        "USART3",
        "EXTI15_10",
        "RTC_Alarm",
        "OTG_FS_WKUP",
        "TIM8_BRK_TIM12",
        "TIM8_UP_TIM13",
        "TIM8_TRG_COM_TIM14",
        "TIM8_CC",
        "DMA1_Stream7",
        "FSMC",
        "SDIO",
        "TIM5",
        "SPI3",
        "UART4",
        "UART5",
        "TIM6_DAC",
        "TIM7",
        "DMA2_Stream0",
        "DMA2_Stream1",
        "DMA2_Stream2",
        "DMA2_Stream3",
        "DMA2_Stream4",
        "ETH",
        "ETH_WKUP",
        "CAN2_TX",
        "CAN2_RX0",
        "CAN2_RX1",
        "CAN2_SCE",
        "OTG_FS",
        "DMA2_Stream5",
        "DMA2_Stream6",
        "DMA2_Stream7",
        "USART6",
        "I2C3_EV",
        "I2C3_ER",
        "OTG_HS_EP1_OUT",
        "OTG_HS_EP1_IN",
        "OTG_HS_WKUP",
        "OTG_HS",
        "DCMI",
        "CRYP",
        "HASH_RNG",
        "FPU",
    ];
    if exc < 16 { SYS[exc].to_string() } else { IRQ.get(exc - 16).map(|s| s.to_string()).unwrap_or_else(|| format!("IRQ{}", exc - 16)) }
}

pub fn usart_index(num: u8) -> Option<usize> {
    match num {
        1 => Some(0),
        2 => Some(1),
        3 => Some(2),
        6 => Some(3),
        _ => None,
    }
}

pub const USART_NUMS: [u8; 4] = [1, 2, 3, 6];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_is_sorted_and_decodes() {
        assert!(PERIPHS.windows(2).all(|w| w[0].0 + w[0].1 <= w[1].0));
        assert_eq!(decode_periph(0x4002_0C14), Some((PeriphId::Gpio(3), 0x4002_0C00)));
        assert_eq!(decode_periph(0x4001_2304), Some((PeriphId::AdcCommon, 0x4001_2300)));
        assert_eq!(decode_periph(0x4000_2400), None);
        assert_eq!(clock_gate(PeriphId::Usart(2)), Some((BusId::Apb1, 17)));
        assert_eq!(clock_gate(PeriphId::Spi(3)), Some((BusId::Apb1, 15)));
        assert_eq!(clock_gate(PeriphId::I2c(1)), Some((BusId::Apb1, 21)));
        assert_eq!(af_signal(3, 12, 2), Some(AfSignal::TimCh(4, 0)));
        assert_eq!(af_for(0, 2, AfSignal::UsartTx(2)), Some(7));
        assert_eq!(exception_name(16 + 38), "USART2");
        assert_eq!(reset_target(BusId::Apb1, 17), Some(PeriphId::Usart(2)));
    }
}
