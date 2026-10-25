//! Register map descriptions ("mini-SVD") for the register viewer, snapshots
//! and diffs. Field syntax: `NAME:lsb` (1 bit) or `NAME:lsb:width`.

use serde::Serialize;
use std::sync::OnceLock;

#[derive(Clone, Debug, Serialize)]
pub struct FieldDesc {
    pub name: String,
    pub lsb: u8,
    pub width: u8,
}

#[derive(Clone, Debug, Serialize)]
pub struct RegisterDesc {
    pub name: String,
    pub addr: u32,
    pub fields: Vec<FieldDesc>,
}

#[derive(Clone, Debug, Serialize)]
pub struct PeripheralDesc {
    pub name: String,
    pub base: u32,
    pub group: String,
    pub description: String,
    pub registers: Vec<RegisterDesc>,
}

const DSL: &str = r#"
@RCC 0x40023800 clock "Reset and clock control"
CR 0x00 HSION:0 HSIRDY:1 HSITRIM:3:5 HSEON:16 HSERDY:17 HSEBYP:18 CSSON:19 PLLON:24 PLLRDY:25
PLLCFGR 0x04 PLLM:0:6 PLLN:6:9 PLLP:16:2 PLLSRC:22 PLLQ:24:4
CFGR 0x08 SW:0:2 SWS:2:2 HPRE:4:4 PPRE1:10:3 PPRE2:13:3
AHB1ENR 0x30 GPIOAEN:0 GPIOBEN:1 GPIOCEN:2 GPIODEN:3 GPIOEEN:4 CRCEN:12 BKPSRAMEN:18 CCMDATARAMEN:20 DMA1EN:21 DMA2EN:22
APB1ENR 0x40 TIM2EN:0 TIM3EN:1 TIM4EN:2 TIM5EN:3 TIM6EN:4 TIM7EN:5 WWDGEN:11 SPI2EN:14 SPI3EN:15 USART2EN:17 USART3EN:18 I2C1EN:21 I2C2EN:22 I2C3EN:23 PWREN:28
APB2ENR 0x44 TIM1EN:0 USART1EN:4 USART6EN:5 ADC1EN:8 SPI1EN:12 SYSCFGEN:14
CSR 0x74 LSION:0 LSIRDY:1 RMVF:24 BORRSTF:25 PINRSTF:26 PORRSTF:27 SFTRSTF:28 IWDGRSTF:29 WWDGRSTF:30 LPWRRSTF:31
@FLASH 0x40023C00 system "Flash interface"
ACR 0x00 LATENCY:0:3 PRFTEN:8 ICEN:9 DCEN:10
SR 0x0C EOP:0 OPERR:1 WRPERR:4 PGAERR:5 PGPERR:6 PGSERR:7 BSY:16
CR 0x10 PG:0 SER:1 MER:2 SNB:3:4 PSIZE:8:2 STRT:16 EOPIE:24 LOCK:31
@PWR 0x40007000 system "Power control"
CR 0x00 LPDS:0 PDDS:1 PVDE:4 PLS:5:3 DBP:8 FPDS:9 VOS:14
CSR 0x04 WUF:0 SBF:1 PVDO:2 BRR:3 EWUP:8 BRE:9 VOSRDY:14
@GPIOA 0x40020000 gpio "General-purpose I/O port A"
!GPIO
@GPIOB 0x40020400 gpio "General-purpose I/O port B"
!GPIO
@GPIOC 0x40020800 gpio "General-purpose I/O port C"
!GPIO
@GPIOD 0x40020C00 gpio "General-purpose I/O port D"
!GPIO
@GPIOE 0x40021000 gpio "General-purpose I/O port E"
!GPIO
@EXTI 0x40013C00 system "External interrupt controller"
IMR 0x00 MR0:0 MR1:1 MR2:2 MR3:3 MR4:4
RTSR 0x08 TR0:0 TR1:1 TR2:2 TR3:3 TR4:4
FTSR 0x0C TR0:0 TR1:1 TR2:2 TR3:3 TR4:4
PR 0x14 PR0:0 PR1:1 PR2:2 PR3:3 PR4:4
@SYSCFG 0x40013800 system "System configuration controller"
EXTICR1 0x08 EXTI0:0:4 EXTI1:4:4 EXTI2:8:4 EXTI3:12:4
EXTICR2 0x0C EXTI4:0:4 EXTI5:4:4 EXTI6:8:4 EXTI7:12:4
@TIM1 0x40010000 timer "Advanced-control timer 1"
!TIM
BDTR 0x44 DTG:0:8 LOCK:8:2 OSSI:10 OSSR:11 BKE:12 BKP:13 AOE:14 MOE:15
@TIM2 0x40000000 timer "General-purpose timer 2 (32-bit)"
!TIM
@TIM3 0x40000400 timer "General-purpose timer 3"
!TIM
@TIM4 0x40000800 timer "General-purpose timer 4"
!TIM
@TIM5 0x40000C00 timer "General-purpose timer 5 (32-bit)"
!TIM
@TIM6 0x40001000 timer "Basic timer 6"
CR1 0x00 CEN:0 UDIS:1 URS:2 OPM:3 ARPE:7
DIER 0x0C UIE:0
SR 0x10 UIF:0
CNT 0x24 CNT:0:16
PSC 0x28 PSC:0:16
ARR 0x2C ARR:0:16
@TIM7 0x40001400 timer "Basic timer 7"
CR1 0x00 CEN:0 UDIS:1 URS:2 OPM:3 ARPE:7
DIER 0x0C UIE:0
SR 0x10 UIF:0
CNT 0x24 CNT:0:16
PSC 0x28 PSC:0:16
ARR 0x2C ARR:0:16
@USART1 0x40011000 serial "USART 1"
!USART
@USART2 0x40004400 serial "USART 2"
!USART
@USART3 0x40004800 serial "USART 3"
!USART
@USART6 0x40011400 serial "USART 6"
!USART
@SPI1 0x40013000 serial "Serial peripheral interface 1"
!SPI
@SPI2 0x40003800 serial "Serial peripheral interface 2"
!SPI
@SPI3 0x40003C00 serial "Serial peripheral interface 3"
!SPI
@I2C1 0x40005400 serial "Inter-integrated circuit 1"
!I2C
@I2C2 0x40005800 serial "Inter-integrated circuit 2"
!I2C
@I2C3 0x40005C00 serial "Inter-integrated circuit 3"
!I2C
@ADC1 0x40012000 analog "Analog-to-digital converter 1"
SR 0x00 AWD:0 EOC:1 JEOC:2 JSTRT:3 STRT:4 OVR:5
CR1 0x04 AWDCH:0:5 EOCIE:5 AWDIE:6 SCAN:8 AWDSGL:9 AWDEN:23 RES:24:2 OVRIE:26
CR2 0x08 ADON:0 CONT:1 DMA:8 EOCS:10 ALIGN:11 SWSTART:30
SMPR1 0x0C SMP10:0:3 SMP11:3:3 SMP16:18:3 SMP17:21:3 SMP18:24:3
SMPR2 0x10 SMP0:0:3 SMP1:3:3 SMP2:6:3 SMP3:9:3
SQR1 0x2C L:20:4
SQR3 0x34 SQ1:0:5 SQ2:5:5 SQ3:10:5 SQ4:15:5
DR 0x4C DATA:0:16
@ADC_Common 0x40012300 analog "ADC common registers"
CCR 0x04 ADCPRE:16:2 VBATE:22 TSVREFE:23
@IWDG 0x40003000 system "Independent watchdog"
PR 0x04 PR:0:3
RLR 0x08 RL:0:12
@CRC 0x40023000 system "CRC calculation unit"
DR 0x00 DR:0:32
@SysTick 0xE000E010 core "System timer"
CTRL 0x00 ENABLE:0 TICKINT:1 CLKSOURCE:2 COUNTFLAG:16
LOAD 0x04 RELOAD:0:24
VAL 0x08 CURRENT:0:24
@NVIC 0xE000E100 core "Nested vectored interrupt controller"
ISER0 0x000 SETENA:0:32
ISER1 0x004 SETENA:0:32
ISER2 0x008 SETENA:0:18
ISPR0 0x100 SETPEND:0:32
ISPR1 0x104 SETPEND:0:32
ISPR2 0x108 SETPEND:0:18
IABR0 0x200 ACTIVE:0:32
IABR1 0x204 ACTIVE:0:32
IABR2 0x208 ACTIVE:0:18
@SCB 0xE000ED00 core "System control block"
ICSR 0x04 VECTACTIVE:0:9 RETTOBASE:11 VECTPENDING:12:9 ISRPENDING:22 PENDSTSET:26 PENDSVSET:28 NMIPENDSET:31
VTOR 0x08 TBLOFF:7:25
AIRCR 0x0C SYSRESETREQ:2 PRIGROUP:8:3 VECTKEY:16:16
SCR 0x10 SLEEPONEXIT:1 SLEEPDEEP:2 SEVONPEND:4
CCR 0x14 NONBASETHRDENA:0 USERSETMPEND:1 UNALIGN_TRP:3 DIV_0_TRP:4 BFHFNMIGN:8 STKALIGN:9
SHCSR 0x24 MEMFAULTACT:0 BUSFAULTACT:1 USGFAULTACT:3 SVCALLACT:7 PENDSVACT:10 SYSTICKACT:11 MEMFAULTENA:16 BUSFAULTENA:17 USGFAULTENA:18
CFSR 0x28 IACCVIOL:0 DACCVIOL:1 MUNSTKERR:3 MSTKERR:4 MMARVALID:7 IBUSERR:8 PRECISERR:9 IMPRECISERR:10 UNSTKERR:11 STKERR:12 BFARVALID:15 UNDEFINSTR:16 INVSTATE:17 INVPC:18 NOCP:19 UNALIGNED:24 DIVBYZERO:25
HFSR 0x2C VECTTBL:1 FORCED:30 DEBUGEVT:31
MMFAR 0x34 ADDRESS:0:32
BFAR 0x38 ADDRESS:0:32
"#;

const TIM_REGS: &str = "CR1 0x00 CEN:0 UDIS:1 URS:2 OPM:3 DIR:4 CMS:5:2 ARPE:7 CKD:8:2
DIER 0x0C UIE:0 CC1IE:1 CC2IE:2 CC3IE:3 CC4IE:4 TIE:6
SR 0x10 UIF:0 CC1IF:1 CC2IF:2 CC3IF:3 CC4IF:4 TIF:6
CCMR1 0x18 CC1S:0:2 OC1PE:3 OC1M:4:3 CC2S:8:2 OC2PE:11 OC2M:12:3
CCMR2 0x1C CC3S:0:2 OC3PE:3 OC3M:4:3 CC4S:8:2 OC4PE:11 OC4M:12:3
CCER 0x20 CC1E:0 CC1P:1 CC2E:4 CC2P:5 CC3E:8 CC3P:9 CC4E:12 CC4P:13
CNT 0x24 CNT:0:32
PSC 0x28 PSC:0:16
ARR 0x2C ARR:0:32
CCR1 0x34 CCR1:0:32
CCR2 0x38 CCR2:0:32
CCR3 0x3C CCR3:0:32
CCR4 0x40 CCR4:0:32";

const USART_REGS: &str = "SR 0x00 PE:0 FE:1 NF:2 ORE:3 IDLE:4 RXNE:5 TC:6 TXE:7
DR 0x04 DR:0:9
BRR 0x08 DIV_Fraction:0:4 DIV_Mantissa:4:12
CR1 0x0C RE:2 TE:3 IDLEIE:4 RXNEIE:5 TCIE:6 TXEIE:7 PEIE:8 PS:9 PCE:10 M:12 UE:13 OVER8:15
CR2 0x10 STOP:12:2
CR3 0x14 EIE:0 DMAR:6 DMAT:7 RTSE:8 CTSE:9";

const SPI_REGS: &str = "CR1 0x00 CPHA:0 CPOL:1 MSTR:2 BR:3:3 SPE:6 LSBFIRST:7 SSI:8 SSM:9 RXONLY:10 DFF:11
CR2 0x04 RXDMAEN:0 TXDMAEN:1 SSOE:2 ERRIE:5 RXNEIE:6 TXEIE:7
SR 0x08 RXNE:0 TXE:1 MODF:5 OVR:6 BSY:7
DR 0x0C DR:0:16";

const I2C_REGS: &str = "CR1 0x00 PE:0 START:8 STOP:9 ACK:10 POS:11 SWRST:15
CR2 0x04 FREQ:0:6 ITERREN:8 ITEVTEN:9 ITBUFEN:10 DMAEN:11 LAST:12
SR1 0x14 SB:0 ADDR:1 BTF:2 STOPF:4 RXNE:6 TXE:7 BERR:8 ARLO:9 AF:10 OVR:11
SR2 0x18 MSL:0 BUSY:1 TRA:2
DR 0x10 DR:0:8
CCR 0x1C CCR:0:12 DUTY:14 FS:15
TRISE 0x20 TRISE:0:6";

fn gpio_regs() -> String {
    let per_pin = |name: &str, width: u8| -> String {
        (0..16).map(|i| format!("{name}{i}:{}:{width}", i * width as u32)).collect::<Vec<_>>().join(" ")
    };
    let afr = |base: u32| -> String { (0..8).map(|i| format!("AFR{}:{}:4", base + i, i * 4)).collect::<Vec<_>>().join(" ") };
    format!(
        "MODER 0x00 {}\nOTYPER 0x04 {}\nOSPEEDR 0x08 {}\nPUPDR 0x0C {}\nIDR 0x10 {}\nODR 0x14 {}\nAFRL 0x20 {}\nAFRH 0x24 {}",
        per_pin("MODER", 2),
        per_pin("OT", 1),
        per_pin("OSPEEDR", 2),
        per_pin("PUPDR", 2),
        per_pin("IDR", 1),
        per_pin("ODR", 1),
        afr(0),
        afr(8)
    )
}

fn parse_reg(line: &str, base: u32) -> Option<RegisterDesc> {
    let mut parts = line.split_whitespace();
    let name = parts.next()?.to_string();
    let off = u32::from_str_radix(parts.next()?.trim_start_matches("0x"), 16).ok()?;
    let fields = parts
        .map(|f| {
            let mut it = f.split(':');
            let name = it.next().unwrap_or("?").to_string();
            let lsb: u8 = it.next().and_then(|s| s.parse().ok()).unwrap_or(0);
            let width: u8 = it.next().and_then(|s| s.parse().ok()).unwrap_or(1);
            FieldDesc { name, lsb, width }
        })
        .collect();
    Some(RegisterDesc { name, addr: base + off, fields })
}

fn parse() -> Vec<PeripheralDesc> {
    let gpio = gpio_regs();
    let mut out: Vec<PeripheralDesc> = Vec::new();
    for line in DSL.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Some(rest) = line.strip_prefix('@') {
            let (head, desc) = rest.split_once('"').unwrap_or((rest, ""));
            let mut it = head.split_whitespace();
            let name = it.next().unwrap_or("?").to_string();
            let base = u32::from_str_radix(it.next().unwrap_or("0").trim_start_matches("0x"), 16).unwrap_or(0);
            let group = it.next().unwrap_or("other").to_string();
            out.push(PeripheralDesc { name, base, group, description: desc.trim_end_matches('"').to_string(), registers: vec![] });
            continue;
        }
        let Some(p) = out.last_mut() else { continue };
        let block = match line {
            "!GPIO" => gpio.as_str(),
            "!TIM" => TIM_REGS,
            "!USART" => USART_REGS,
            "!SPI" => SPI_REGS,
            "!I2C" => I2C_REGS,
            _ => {
                if let Some(r) = parse_reg(line, p.base) {
                    p.registers.push(r);
                }
                continue;
            }
        };
        for l in block.lines() {
            if let Some(r) = parse_reg(l, p.base) {
                p.registers.push(r);
            }
        }
    }
    out
}

/// All peripheral descriptions, in display order.
pub fn peripherals() -> &'static [PeripheralDesc] {
    static MAP: OnceLock<Vec<PeripheralDesc>> = OnceLock::new();
    MAP.get_or_init(parse)
}

/// Flat list of (peripheral, register) for streaming register values.
pub fn register_list() -> &'static [(String, String, u32)] {
    static LIST: OnceLock<Vec<(String, String, u32)>> = OnceLock::new();
    LIST.get_or_init(|| {
        peripherals()
            .iter()
            .flat_map(|p| p.registers.iter().map(move |r| (p.name.clone(), r.name.clone(), r.addr)))
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn map_parses() {
        let p = peripherals();
        let rcc = p.iter().find(|p| p.name == "RCC").unwrap();
        let cr = &rcc.registers[0];
        assert_eq!(cr.addr, 0x4002_3800);
        assert_eq!(cr.fields[2].name, "HSITRIM");
        assert_eq!((cr.fields[2].lsb, cr.fields[2].width), (3, 5));
        let gpiod = p.iter().find(|p| p.name == "GPIOD").unwrap();
        assert_eq!(gpiod.registers.len(), 8);
        assert_eq!(gpiod.registers[0].fields.len(), 16);
        let tim1 = p.iter().find(|p| p.name == "TIM1").unwrap();
        assert!(tim1.registers.iter().any(|r| r.name == "BDTR"));
        assert!(register_list().len() > 150);
        // Every listed register lies in a decodable region.
        for (_, _, addr) in register_list() {
            assert!(*addr >= 0x4000_0000, "{addr:08x}");
        }
    }
}
