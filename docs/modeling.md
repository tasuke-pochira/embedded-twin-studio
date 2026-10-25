# Modelling notes and fidelity

The twin aims to make firmware behave as it would on silicon wherever the
firmware can observe the difference, and to say so clearly where it cannot.

## CPU (ARMv7-M, Cortex-M4)

- **Implemented**: the full integer Thumb/Thumb-2 ISA, plus the DSP
  instructions compilers commonly emit: SMULxy/SMLAxy, SMULWy/SMLAWy,
  SMMUL/SMMLA/SMMLS, QADD/QSUB/QDADD/QDSUB, SSAT/USAT, SXTB16/UXTB16, PKHBT/PKHTB.
- **Exceptions**: priority grouping (PRIGROUP), BASEPRI/PRIMASK/FAULTMASK,
  8-word stacking with STKALIGN, MSP/PSP, tail-chaining, SVCall, PendSV,
  SysTick, fault escalation to HardFault with CFSR/HFSR/BFAR, and lockup.
  Faults are precise; imprecise bus faults are not modelled.
- **Not emulated**: the FPU (VFPv4). FPU instructions raise a NOCP
  UsageFault, exactly as silicon does with CP10/CP11 disabled. Build
  firmware with `-mfloat-abi=soft`. SIMD parallel add/subtract (UADD8 etc.)
  and SEL decode as undefined. The MPU registers are accepted but not
  enforced.
- **Timing** is cycle-approximate. Costs follow the Cortex-M4 TRM: 1 cycle
  for ALU ops, 2 for loads, 1+N for LDM/STM, 3 for a taken branch, 2–12 for
  division depending on the quotient, 12 for exception entry, 10 for return,
  6 for tail-chaining. Flash wait states are treated as hidden by the ART
  accelerator.

## Peripherals (RM0090)

| Peripheral | Modelled | Not modelled |
|---|---|---|
| RCC | HSI/HSE/PLL, prescalers, ready flags, enable/reset registers, reset-cause flags, spec checks (VCO range, bus limits) | PLLI2S output, clock security system, MCO |
| FLASH | ACR (latency diagnostic), unlock, program (bits only clear), sector/mass erase with busy time, PGSERR | option-byte programming, read protection |
| GPIO | modes, push-pull/open-drain, pulls, BSRR (incl. half-word), LCKR, AF routing; pin levels resolved from MCU drive, external drivers and pulls; contention detection | slew rate, drive strength |
| EXTI/SYSCFG | edge detection on any port, IMR, SWIER, PR, EXTICR | event (EMR) wake-up of WFE |
| TIM1–7 | up/down counting, PSC/ARR/CCR preload, UG, OPM, update and compare interrupts, output-compare modes, PWM1/2, polarity, MOE | input capture, encoder, centre-aligned (counts edge-aligned), DMA, master/slave |
| USART1/2/3/6 | TXE/TC/RXNE/ORE/IDLE/FE, frame timing from BRR (OVER8), 8/9 bits, stop bits, interrupts; the far end decodes by bit-level resampling, so baud mismatch produces real framing errors | parity, LIN, smartcard, IrDA, hardware flow control |
| SPI1–3 | master, CPOL/CPHA, BR timing, 8/16-bit, LSB-first, TXE/RXNE/OVR/BSY, interrupts; chip select through GPIO | slave mode, CRC, I2S |
| I2C1–3 | master per RM0090 events: SB, ADDR (SR1→SR2 clear), TXE/BTF, RXNE, ACK/NACK, STOP, repeated start, CCR timing, AF on NACK | slave mode, SMBus/PEC, DMA |
| ADC1 | regular sequences, scan, continuous, resolution, alignment, sample times, ADCCLK prescaler, EOC/OVR/AWD; temperature sensor (0.76 V + 2.5 mV/°C), VREFINT (1.21 V), VBAT/2, ratiometric to VDDA, seeded noise | injected group, multi-ADC, external triggers |
| IWDG | key protocol, prescaler, reload, timeout reset, LSI frequency (configurable / drift fault) | window watchdog (WWDG) |
| CRC | CRC-32/MPEG-2 unit | — |

Every other peripheral region (DMA, RTC, CAN, USB, ETH, DAC, …) is
*unmodelled*: reads return 0 and writes are ignored. Each such region
raises one Info diagnostic and is counted in the snapshot.

A peripheral accessed while its RCC clock is disabled returns 0 and drops
writes, with a warning diagnostic. This catches the classic missing
`RCC->xxxENR` bug.

## Board devices

- **LIS3DSH**: SPI protocol (R/W bit, auto-increment), WHO_AM_I, CTRL_REG4
  ODR/axis enables, full-scale selection, OUT_X/Y/Z, OUT_T, STATUS, offsets.
  The acceleration vector comes from the environment (gravity rotated by
  roll/pitch, plus vibration and noise).
- **TMP102**: pointer register, 12-bit temperature, configuration with
  shutdown and one-shot, TLOW/THIGH with the comparator-mode alert flag.
- **LEDs**: current = (VDD − Vf) / R × duty. Brightness follows the timer
  duty when the pin is in AF mode, otherwise the static pin level.

## Power model

Coefficients approximate the STM32F407 datasheet (DS8626) typical values at
25 °C and 3.3 V:

| Term | Value |
|---|---|
| Run mode | 0.6 mA + 0.27 mA/MHz (≈ 46 mA at 168 MHz, peripherals off) |
| Sleep mode (WFI) | 0.4 mA + 0.075 mA/MHz (≈ 13 mA at 168 MHz) |
| Stop (SLEEPDEEP + WFI) | 0.3 mA floor; peripheral clocks stop |
| Leakage | 0.2 mA × 2^((Tj − 25)/12) |
| Clocked peripherals | per-peripheral µA/MHz of their bus clock (e.g. TIM2 20, USART 3.8, GPIO 2.5) |
| ADC analog | 1.6 mA while ADON |
| Flash program/erase | 10 mA while busy |

The core term is weighted by the fraction of cycles actually spent running
versus sleeping in each interval. Board loads (LEDs, sensors, regulator
quiescent current) are added. **Use the model for relative comparisons**
(firmware A vs B, clock choices, sleep strategy). Absolute numbers need
validation on hardware.

## Thermal model

Junction: `C dT/dt = P_mcu − (T − T_amb)/R_th`, with R_th = 43 °C/W (LQFP100)
and C = 0.15 J/°C (τ ≈ 6.5 s). A slower board node (τ = 20 s) near the
sensor follows a fraction of the junction rise. Both use the exact
exponential solution, so the result is independent of step size.
Scenario environments soak the board at the starting ambient temperature.

## Known simplifications

- SLEEPONEXIT is modelled as unstack-then-sleep (functionally equivalent).
- I2C byte timing is 9 SCL periods. Clock stretching by devices is not
  modelled.
- Serial waveforms (UART, SPI, I2C lines) in the logic analyser are
  synthesised from the transfers at their real bit rates. They are not the
  output of a gate-level pin model.
- Floating inputs read 0 deterministically.
