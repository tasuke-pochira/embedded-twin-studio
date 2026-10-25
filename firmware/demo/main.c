/*
 * TwinBoard-F407 demo firmware.
 *
 *  - 168 MHz from the 8 MHz HSE via the PLL, flash at 5 wait states
 *  - SysTick 1 kHz time base, WFI between events
 *  - TIM4 CH1..4 1 kHz PWM on the four LEDs (PD12..PD15)
 *  - USART2 115200 8N1, interrupt-driven RX/TX ring buffers, command shell
 *  - LIS3DSH accelerometer on SPI1 (CS = PE3), TMP102 on I2C1 (0x48)
 *  - ADC1: potentiometer (IN1), die temperature (IN16), VREFINT (IN17 → VDD)
 *  - Button B1 on PA0 via EXTI0 cycles the LED mode
 *  - CRC-protected configuration block in RAM, checked every second
 *  - Independent watchdog (~512 ms)
 *
 * Shell commands: m (next mode), s (status), h (hang → watchdog reset),
 *                 f (fault → HardFault report + reset), ? (help)
 */
#include "stm32f407.h"

#define FW_VERSION "1.0.0"

/* ------------------------------------------------------------------ time */

static volatile uint32_t g_ms;

void SysTick_Handler(void) { g_ms++; }

static void delay_ms(uint32_t ms) {
    uint32_t start = g_ms;
    while (g_ms - start < ms) {
        __WFI();
    }
}

/* ------------------------------------------------------------------ clocks */

static void clock_init(void) {
    RCC->CR |= 1u << 16; /* HSEON */
    for (uint32_t i = 0; !(RCC->CR & (1u << 17)); i++) {
        if (i > 100000) {
            return; /* no crystal: stay on HSI */
        }
    }
    RCC->APB1ENR |= RCC_APB1ENR_PWREN;
    /* PLL: HSE/8 * 336 / 2 = 168 MHz, Q = 7 (48 MHz USB) */
    RCC->PLLCFGR = 8u | (336u << 6) | (0u << 16) | (1u << 22) | (7u << 24);
    RCC->CR |= 1u << 24;
    while (!(RCC->CR & (1u << 25))) {}
    /* 5 wait states + prefetch + caches before raising the clock */
    FLASH->ACR = 5u | (1u << 8) | (1u << 9) | (1u << 10);
    /* AHB /1, APB1 /4 (42 MHz), APB2 /2 (84 MHz) */
    RCC->CFGR = (RCC->CFGR & ~0xFCF3u) | (0x5u << 10) | (0x4u << 13) | 2u;
    while ((RCC->CFGR & 0xCu) != 0x8u) {}
}

#define HCLK 168000000u
#define PCLK1 42000000u

/* ------------------------------------------------------------------ uart */

#define RB_SIZE 256
typedef struct {
    volatile uint8_t buf[RB_SIZE];
    volatile uint16_t head, tail;
} ring_t;

static ring_t g_tx, g_rx;

static int rb_put(ring_t *r, uint8_t c) {
    uint16_t next = (uint16_t)((r->head + 1) % RB_SIZE);
    if (next == r->tail) {
        return 0;
    }
    r->buf[r->head] = c;
    r->head = next;
    return 1;
}

static int rb_get(ring_t *r, uint8_t *c) {
    if (r->head == r->tail) {
        return 0;
    }
    *c = r->buf[r->tail];
    r->tail = (uint16_t)((r->tail + 1) % RB_SIZE);
    return 1;
}

void USART2_IRQHandler(void) {
    uint32_t sr = USART2->SR;
    if (sr & (1u << 5)) { /* RXNE */
        rb_put(&g_rx, (uint8_t)USART2->DR);
    } else if (sr & (1u << 3)) { /* ORE without RXNE: clear */
        (void)USART2->DR;
    }
    if ((sr & (1u << 7)) && (USART2->CR1 & (1u << 7))) { /* TXE && TXEIE */
        uint8_t c;
        if (rb_get(&g_tx, &c)) {
            USART2->DR = c;
        } else {
            USART2->CR1 &= ~(1u << 7);
        }
    }
}

static void uart_init(void) {
    RCC->AHB1ENR |= RCC_AHB1ENR_GPIOAEN;
    RCC->APB1ENR |= RCC_APB1ENR_USART2EN;
    /* PA2 = TX, PA3 = RX, AF7 */
    GPIOA->MODER = (GPIOA->MODER & ~(0xFu << 4)) | (0xAu << 4);
    GPIOA->AFR[0] = (GPIOA->AFR[0] & ~(0xFFu << 8)) | (0x77u << 8);
    USART2->BRR = (PCLK1 + 115200 / 2) / 115200;
    USART2->CR1 = (1u << 13) | (1u << 3) | (1u << 2) | (1u << 5); /* UE TE RE RXNEIE */
    NVIC_SetPriority(USART2_IRQn, 2);
    NVIC_EnableIRQ(USART2_IRQn);
}

static void uart_putc(char c) {
    while (!rb_put(&g_tx, (uint8_t)c)) {
        __WFI(); /* buffer full: wait for the TX interrupt to drain it */
    }
    USART2->CR1 |= 1u << 7; /* TXEIE */
}

static void uart_puts(const char *s) {
    while (*s) {
        if (*s == '\n') {
            uart_putc('\r');
        }
        uart_putc(*s++);
    }
}

/* Blocking output for fault context (interrupts may be unusable). */
static void uart_puts_polled(const char *s) {
    while (*s) {
        while (!(USART2->SR & (1u << 7))) {}
        USART2->DR = (uint8_t)*s++;
    }
    while (!(USART2->SR & (1u << 6))) {}
}

static char *fmt_u32(char *p, uint32_t v) {
    char tmp[11];
    int n = 0;
    do {
        tmp[n++] = (char)('0' + v % 10);
        v /= 10;
    } while (v);
    while (n) {
        *p++ = tmp[--n];
    }
    return p;
}

static char *fmt_i32(char *p, int32_t v) {
    if (v < 0) {
        *p++ = '-';
        v = -v;
    }
    return fmt_u32(p, (uint32_t)v);
}

static char *fmt_hex(char *p, uint32_t v) {
    *p++ = '0';
    *p++ = 'x';
    for (int i = 28; i >= 0; i -= 4) {
        *p++ = "0123456789ABCDEF"[(v >> i) & 0xF];
    }
    return p;
}

/* Fixed-point value in hundredths, e.g. 2512 → "25.12" */
static char *fmt_centi(char *p, int32_t v) {
    if (v < 0) {
        *p++ = '-';
        v = -v;
    }
    p = fmt_u32(p, (uint32_t)v / 100);
    *p++ = '.';
    *p++ = (char)('0' + (v / 10) % 10);
    *p++ = (char)('0' + v % 10);
    return p;
}

static char *str(char *p, const char *s) {
    while (*s) {
        *p++ = *s++;
    }
    return p;
}

/* ------------------------------------------------------------------ PWM LEDs */

static void pwm_init(void) {
    RCC->AHB1ENR |= RCC_AHB1ENR_GPIODEN;
    RCC->APB1ENR |= RCC_APB1ENR_TIM4EN;
    /* PD12..PD15 AF2 (TIM4 CH1..CH4) */
    GPIOD->MODER = (GPIOD->MODER & ~(0xFFu << 24)) | (0xAAu << 24);
    GPIOD->AFR[1] = (GPIOD->AFR[1] & ~(0xFFFFu << 16)) | (0x2222u << 16);
    TIM4->PSC = 84 - 1; /* 84 MHz timer clock → 1 MHz */
    TIM4->ARR = 1000 - 1; /* 1 kHz PWM */
    TIM4->CCMR1 = (6u << 4) | (1u << 3) | (6u << 12) | (1u << 11); /* PWM1 + preload CH1, CH2 */
    TIM4->CCMR2 = (6u << 4) | (1u << 3) | (6u << 12) | (1u << 11); /* CH3, CH4 */
    TIM4->CCER = (1u << 0) | (1u << 4) | (1u << 8) | (1u << 12);
    TIM4->CR1 = 1u << 7; /* ARPE */
    TIM4->EGR = 1; /* load shadow registers */
    TIM4->CR1 |= 1;
}

static void led_set(int idx, uint32_t permille) {
    if (permille > 1000) {
        permille = 1000;
    }
    switch (idx) {
    case 0: TIM4->CCR1 = permille; break;
    case 1: TIM4->CCR2 = permille; break;
    case 2: TIM4->CCR3 = permille; break;
    default: TIM4->CCR4 = permille; break;
    }
}

/* ------------------------------------------------------------------ SPI1 / LIS3DSH */

#define CS_LOW() (GPIOE->BSRR = 1u << (3 + 16))
#define CS_HIGH() (GPIOE->BSRR = 1u << 3)

static uint8_t spi_xfer(uint8_t b) {
    while (!(SPI1->SR & (1u << 1))) {}
    *(volatile uint8_t *)&SPI1->DR = b;
    while (!(SPI1->SR & (1u << 0))) {}
    return (uint8_t)SPI1->DR;
}

static uint8_t lis_read(uint8_t reg) {
    CS_LOW();
    spi_xfer(0x80 | reg);
    uint8_t v = spi_xfer(0);
    CS_HIGH();
    return v;
}

static void lis_write(uint8_t reg, uint8_t v) {
    CS_LOW();
    spi_xfer(reg);
    spi_xfer(v);
    CS_HIGH();
}

static int g_lis_ok;

static void lis_init(void) {
    RCC->AHB1ENR |= RCC_AHB1ENR_GPIOAEN | RCC_AHB1ENR_GPIOEEN;
    RCC->APB2ENR |= RCC_APB2ENR_SPI1EN;
    /* PE3 output high (CS), PA5/6/7 AF5 */
    CS_HIGH();
    GPIOE->MODER = (GPIOE->MODER & ~(3u << 6)) | (1u << 6);
    GPIOA->MODER = (GPIOA->MODER & ~(0x3Fu << 10)) | (0x2Au << 10);
    GPIOA->AFR[0] = (GPIOA->AFR[0] & ~(0xFFFu << 20)) | (0x555u << 20);
    /* Master, /16 (5.25 MHz), CPOL=1 CPHA=1, software NSS */
    SPI1->CR1 = (1u << 2) | (3u << 3) | (1u << 1) | (1u << 0) | (1u << 9) | (1u << 8);
    SPI1->CR1 |= 1u << 6;
    g_lis_ok = lis_read(0x0F) == 0x3F;
    if (g_lis_ok) {
        lis_write(0x20, 0x67); /* 100 Hz, XYZ enabled */
    }
}

static void lis_read_xyz(int16_t out[3]) {
    CS_LOW();
    spi_xfer(0x80 | 0x28);
    for (int i = 0; i < 3; i++) {
        uint8_t lo = spi_xfer(0);
        uint8_t hi = spi_xfer(0);
        out[i] = (int16_t)((hi << 8) | lo);
    }
    CS_HIGH();
}

/* ------------------------------------------------------------------ I2C1 / TMP102 */

#define I2C_TIMEOUT 20000u

static int i2c_wait(uint32_t mask) {
    for (uint32_t i = 0; i < I2C_TIMEOUT; i++) {
        uint32_t sr1 = I2C1->SR1;
        if (sr1 & (1u << 10)) { /* AF: NACK */
            I2C1->SR1 = ~(1u << 10);
            I2C1->CR1 |= 1u << 9; /* STOP */
            return -1;
        }
        if (sr1 & mask) {
            return 0;
        }
    }
    I2C1->CR1 |= 1u << 9;
    return -2;
}

static void i2c_init(void) {
    RCC->AHB1ENR |= RCC_AHB1ENR_GPIOBEN;
    RCC->APB1ENR |= RCC_APB1ENR_I2C1EN;
    /* PB6 = SCL, PB9 = SDA: AF4 open-drain */
    GPIOB->MODER = (GPIOB->MODER & ~((3u << 12) | (3u << 18))) | (2u << 12) | (2u << 18);
    GPIOB->OTYPER |= (1u << 6) | (1u << 9);
    GPIOB->AFR[0] = (GPIOB->AFR[0] & ~(0xFu << 24)) | (4u << 24);
    GPIOB->AFR[1] = (GPIOB->AFR[1] & ~(0xFu << 4)) | (4u << 4);
    I2C1->CR2 = 42;   /* PCLK1 MHz */
    I2C1->CCR = 210;  /* 100 kHz standard mode */
    I2C1->TRISE = 43;
    I2C1->CR1 = 1;    /* PE */
}

/* Read the TMP102 temperature register; returns hundredths of °C. */
static int tmp102_read(int32_t *centi) {
    I2C1->CR1 |= 1u << 10 | 1u << 8; /* ACK, START */
    if (i2c_wait(1u << 0)) return -1;
    I2C1->DR = 0x48 << 1;
    if (i2c_wait(1u << 1)) return -2;
    (void)I2C1->SR2;
    I2C1->DR = 0x00; /* pointer = temperature */
    if (i2c_wait(1u << 2)) return -3;
    I2C1->CR1 |= 1u << 8; /* repeated START */
    if (i2c_wait(1u << 0)) return -4;
    I2C1->DR = (0x48 << 1) | 1;
    if (i2c_wait(1u << 1)) return -5;
    (void)I2C1->SR2;
    if (i2c_wait(1u << 6)) return -6;
    I2C1->CR1 &= ~(1u << 10); /* NACK the second byte */
    I2C1->CR1 |= 1u << 9;     /* STOP after it */
    uint8_t msb = (uint8_t)I2C1->DR;
    if (i2c_wait(1u << 6)) return -7;
    uint8_t lsb = (uint8_t)I2C1->DR;
    int16_t raw = (int16_t)((msb << 8) | lsb) >> 4;
    *centi = (int32_t)raw * 625 / 100; /* 0.0625 °C/LSB */
    return 0;
}

/* ------------------------------------------------------------------ ADC */

static void adc_init(void) {
    RCC->APB2ENR |= RCC_APB2ENR_ADC1EN;
    GPIOA->MODER |= 3u << 2;            /* PA1 analog */
    ADC_COMMON->CCR = (1u << 16) | (1u << 23); /* /4 prescaler, TSVREFE */
    ADC1->SMPR1 = (7u << 18) | (7u << 21);   /* ch16/17: 480 cycles */
    ADC1->SMPR2 = 7u << 3;                   /* ch1: 480 cycles */
    ADC1->CR2 = 1;                           /* ADON */
}

static uint16_t adc_read(int ch) {
    ADC1->SQR3 = (uint32_t)ch;
    ADC1->CR2 |= 1u << 30;
    while (!(ADC1->SR & (1u << 1))) {}
    return (uint16_t)ADC1->DR;
}

/* ------------------------------------------------------------------ button */

static volatile uint32_t g_button_events;

void EXTI0_IRQHandler(void) {
    EXTI->PR = 1;
    g_button_events++;
}

static void button_init(void) {
    RCC->APB2ENR |= RCC_APB2ENR_SYSCFGEN;
    GPIOA->MODER &= ~3u;                 /* PA0 input */
    SYSCFG->EXTICR[0] &= ~0xFu;          /* EXTI0 ← PA0 */
    EXTI->RTSR |= 1;
    EXTI->IMR |= 1;
    NVIC_SetPriority(EXTI0_IRQn, 3);
    NVIC_EnableIRQ(EXTI0_IRQn);
}

/* ------------------------------------------------------------------ config block */

typedef struct {
    uint32_t magic;
    uint32_t mode;
    uint32_t telemetry_ms;
    uint32_t crc;
} config_t;

static config_t g_cfg;

static uint32_t crc_words(const uint32_t *p, int n) {
    CRC->CR = 1;
    while (n--) {
        CRC->DR = *p++;
    }
    return CRC->DR;
}

static void cfg_seal(void) { g_cfg.crc = crc_words((const uint32_t *)&g_cfg, 3); }

static void cfg_defaults(void) {
    g_cfg.magic = 0x7713C0DE;
    g_cfg.mode = 0;
    g_cfg.telemetry_ms = 500;
    cfg_seal();
}

static int cfg_ok(void) { return g_cfg.magic == 0x7713C0DE && crc_words((const uint32_t *)&g_cfg, 3) == g_cfg.crc; }

/* ------------------------------------------------------------------ watchdog */

static void iwdg_init(void) {
    IWDG->KR = 0x5555;
    IWDG->PR = 2;      /* /16 → 2 kHz */
    IWDG->RLR = 1023;  /* ~512 ms */
    IWDG->KR = 0xAAAA;
    IWDG->KR = 0xCCCC;
}

static inline void iwdg_kick(void) { IWDG->KR = 0xAAAA; }

/* ------------------------------------------------------------------ faults */

void HardFault_Handler(void) {
    uint32_t *sp;
    __asm volatile("tst lr, #4\n ite eq\n mrseq %0, msp\n mrsne %0, psp" : "=r"(sp));
    char buf[96];
    char *p = str(buf, "\r\n!! HARDFAULT pc=");
    p = fmt_hex(p, sp[6]);
    p = str(p, " cfsr=");
    p = fmt_hex(p, SCB->CFSR);
    p = str(p, " - resetting\r\n");
    *p = 0;
    uart_puts_polled(buf);
    NVIC_SystemReset();
}

/* ------------------------------------------------------------------ app */

static const char *reset_cause(uint32_t csr) {
    if (csr & (1u << 29)) return "iwdg";
    if (csr & (1u << 28)) return "software";
    if (csr & (1u << 27)) return "power-on";
    if (csr & (1u << 25)) return "brownout";
    if (csr & (1u << 26)) return "pin";
    return "unknown";
}

static const char *const MODE_NAMES[] = {"breathe", "tilt", "dimmer", "chase"};
#define NUM_MODES 4

static int32_t g_tmp102_centi;
static int g_tmp102_err;
static int16_t g_acc[3];
static uint32_t g_pot_mv, g_vdd_mv;
static int32_t g_die_centi;

static void sample_sensors(void) {
    uint16_t vref = adc_read(17);
    g_vdd_mv = vref ? (1210u * 4095u) / vref : 0;
    g_pot_mv = (uint32_t)adc_read(1) * g_vdd_mv / 4095u;
    uint32_t vsense_mv = (uint32_t)adc_read(16) * g_vdd_mv / 4095u;
    g_die_centi = ((int32_t)vsense_mv - 760) * 100 * 10 / 25 + 2500;
    g_tmp102_err = tmp102_read(&g_tmp102_centi);
    if (g_lis_ok) {
        lis_read_xyz(g_acc);
    }
}

static void print_telemetry(void) {
    char buf[160];
    char *p = str(buf, "T=");
    p = fmt_u32(p, g_ms);
    p = str(p, " mode=");
    p = str(p, MODE_NAMES[g_cfg.mode % NUM_MODES]);
    p = str(p, " tmp102=");
    if (g_tmp102_err) {
        p = str(p, "ERR");
        p = fmt_i32(p, g_tmp102_err);
    } else {
        p = fmt_centi(p, g_tmp102_centi);
        p = str(p, "C");
    }
    p = str(p, " die=");
    p = fmt_centi(p, g_die_centi);
    p = str(p, "C pot=");
    p = fmt_u32(p, g_pot_mv);
    p = str(p, "mV vdd=");
    p = fmt_u32(p, g_vdd_mv);
    p = str(p, "mV acc=");
    for (int i = 0; i < 3; i++) {
        p = fmt_i32(p, (int32_t)g_acc[i] * 6 / 100); /* mg at ±2 g */
        if (i < 2) *p++ = ',';
    }
    p = str(p, "\n");
    *p = 0;
    uart_puts(buf);
}

static uint32_t tri(uint32_t phase, uint32_t period) {
    uint32_t x = phase % period;
    uint32_t half = period / 2;
    return (x < half ? x : period - x) * 1000u / half;
}

static void update_leds(void) {
    uint32_t t = g_ms;
    switch (g_cfg.mode % NUM_MODES) {
    case 0: /* breathe, LEDs phase-shifted */
        for (int i = 0; i < 4; i++) {
            uint32_t b = tri(t + (uint32_t)i * 500u, 2000u);
            led_set(i, b * b / 1000u);
        }
        break;
    case 1: { /* tilt: X → green/red, Y → orange/blue */
        int32_t x = (int32_t)g_acc[0] * 6 / 100, y = (int32_t)g_acc[1] * 6 / 100;
        led_set(0, x < 0 ? (uint32_t)(-x) : 0);
        led_set(2, x > 0 ? (uint32_t)x : 0);
        led_set(1, y > 0 ? (uint32_t)y : 0);
        led_set(3, y < 0 ? (uint32_t)(-y) : 0);
        break;
    }
    case 2: /* dimmer from the potentiometer */
        for (int i = 0; i < 4; i++) {
            led_set(i, g_vdd_mv ? g_pot_mv * 1000u / g_vdd_mv : 0);
        }
        break;
    default: { /* chase */
        int active = (int)((t / 150u) % 4u);
        for (int i = 0; i < 4; i++) {
            led_set(i, i == active ? 1000u : 30u);
        }
        break;
    }
    }
}

static void handle_command(uint8_t c) {
    switch (c) {
    case 'm':
        g_cfg.mode = (g_cfg.mode + 1) % NUM_MODES;
        cfg_seal();
        uart_puts("mode -> ");
        uart_puts(MODE_NAMES[g_cfg.mode]);
        uart_puts("\n");
        break;
    case 's': {
        char buf[96];
        char *p = str(buf, "status: lis3dsh=");
        p = str(p, g_lis_ok ? "ok" : "missing");
        p = str(p, " cfg=");
        p = str(p, cfg_ok() ? "ok" : "corrupt");
        p = str(p, " uptime_ms=");
        p = fmt_u32(p, g_ms);
        p = str(p, "\n");
        *p = 0;
        uart_puts(buf);
        break;
    }
    case 'h':
        uart_puts("hanging with interrupts off; watchdog will reset\n");
        delay_ms(5);
        __disable_irq();
        for (;;) {}
    case 'f':
        uart_puts("dereferencing an invalid address\n");
        delay_ms(5);
        *(volatile uint32_t *)0x60000000u = 1;
        break;
    case '?':
        uart_puts("commands: m=mode s=status h=hang f=fault ?=help\n");
        break;
    default:
        break;
    }
}

int main(void) {
    uint32_t csr = RCC->CSR;
    RCC->CSR |= 1u << 24; /* RMVF: clear reset flags */
    clock_init();
    SysTick->LOAD = HCLK / 1000u - 1u;
    SysTick->VAL = 0;
    SysTick->CTRL = 7; /* HCLK, TICKINT, ENABLE */
    RCC->AHB1ENR |= RCC_AHB1ENR_CRCEN;
    uart_init();
    __enable_irq();

    uart_puts("\nTwinBoard-F407 demo v" FW_VERSION " reset=");
    uart_puts(reset_cause(csr));
    uart_puts("\n");

    pwm_init();
    lis_init();
    i2c_init();
    adc_init();
    button_init();
    cfg_defaults();
    iwdg_init();

    uart_puts(g_lis_ok ? "lis3dsh: ok\n" : "lis3dsh: not responding\n");
    uart_puts("ready. type ? for help\n");

    uint32_t last_tel = 0, last_led = 0, last_cfg = 0, seen_button = 0;
    for (;;) {
        iwdg_kick();
        uint8_t c;
        while (rb_get(&g_rx, &c)) {
            handle_command(c);
        }
        if (g_button_events != seen_button) {
            seen_button = g_button_events;
            handle_command('m');
        }
        if (g_ms - last_led >= 20) {
            last_led = g_ms;
            update_leds();
        }
        if (g_ms - last_tel >= g_cfg.telemetry_ms) {
            last_tel = g_ms;
            sample_sensors();
            print_telemetry();
        }
        if (g_ms - last_cfg >= 1000) {
            last_cfg = g_ms;
            if (!cfg_ok()) {
                uart_puts("!! config CRC mismatch (RAM corruption) - restoring defaults\n");
                cfg_defaults();
            }
        }
        __WFI();
    }
}
