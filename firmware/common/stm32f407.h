/*
 * Minimal STM32F407 register definitions for the twin demo firmware.
 * Layouts follow RM0090; names follow CMSIS conventions so the code reads
 * like ordinary STM32 firmware. Only the peripherals the demos use are here.
 */
#ifndef STM32F407_H
#define STM32F407_H

#include <stdint.h>

#define __IO volatile

typedef struct {
    __IO uint32_t CR, PLLCFGR, CFGR, CIR, AHB1RSTR, AHB2RSTR, AHB3RSTR, RESERVED0;
    __IO uint32_t APB1RSTR, APB2RSTR, RESERVED1[2], AHB1ENR, AHB2ENR, AHB3ENR, RESERVED2;
    __IO uint32_t APB1ENR, APB2ENR, RESERVED3[2], AHB1LPENR, AHB2LPENR, AHB3LPENR, RESERVED4;
    __IO uint32_t APB1LPENR, APB2LPENR, RESERVED5[2], BDCR, CSR, RESERVED6[2], SSCGR, PLLI2SCFGR;
} RCC_TypeDef;

typedef struct {
    __IO uint32_t ACR, KEYR, OPTKEYR, SR, CR, OPTCR;
} FLASH_TypeDef;

typedef struct {
    __IO uint32_t MODER, OTYPER, OSPEEDR, PUPDR, IDR, ODR, BSRR, LCKR, AFR[2];
} GPIO_TypeDef;

typedef struct {
    __IO uint32_t CR1, CR2, SMCR, DIER, SR, EGR, CCMR1, CCMR2, CCER, CNT, PSC, ARR, RCR;
    __IO uint32_t CCR1, CCR2, CCR3, CCR4, BDTR, DCR, DMAR, OR;
} TIM_TypeDef;

typedef struct {
    __IO uint32_t SR, DR, BRR, CR1, CR2, CR3, GTPR;
} USART_TypeDef;

typedef struct {
    __IO uint32_t CR1, CR2, SR, DR, CRCPR, RXCRCR, TXCRCR, I2SCFGR, I2SPR;
} SPI_TypeDef;

typedef struct {
    __IO uint32_t CR1, CR2, OAR1, OAR2, DR, SR1, SR2, CCR, TRISE, FLTR;
} I2C_TypeDef;

typedef struct {
    __IO uint32_t SR, CR1, CR2, SMPR1, SMPR2, JOFR[4], HTR, LTR, SQR1, SQR2, SQR3, JSQR, JDR[4], DR;
} ADC_TypeDef;

typedef struct {
    __IO uint32_t CSR, CCR, CDR;
} ADC_Common_TypeDef;

typedef struct {
    __IO uint32_t IMR, EMR, RTSR, FTSR, SWIER, PR;
} EXTI_TypeDef;

typedef struct {
    __IO uint32_t MEMRMP, PMC, EXTICR[4], RESERVED[2], CMPCR;
} SYSCFG_TypeDef;

typedef struct {
    __IO uint32_t KR, PR, RLR, SR;
} IWDG_TypeDef;

typedef struct {
    __IO uint32_t DR, IDR, CR;
} CRC_TypeDef;

typedef struct {
    __IO uint32_t CTRL, LOAD, VAL, CALIB;
} SysTick_Type;

typedef struct {
    __IO uint32_t ISER[8], RESERVED0[24], ICER[8], RESERVED1[24], ISPR[8], RESERVED2[24];
    __IO uint32_t ICPR[8], RESERVED3[24], IABR[8], RESERVED4[56];
    __IO uint8_t IP[240];
} NVIC_Type;

typedef struct {
    __IO uint32_t CPUID, ICSR, VTOR, AIRCR, SCR, CCR;
    __IO uint8_t SHP[12];
    __IO uint32_t SHCSR, CFSR, HFSR, DFSR, MMFAR, BFAR, AFSR;
} SCB_Type;

#define PERIPH_BASE 0x40000000UL
#define RCC        ((RCC_TypeDef *)0x40023800UL)
#define FLASH      ((FLASH_TypeDef *)0x40023C00UL)
#define GPIOA      ((GPIO_TypeDef *)0x40020000UL)
#define GPIOB      ((GPIO_TypeDef *)0x40020400UL)
#define GPIOC      ((GPIO_TypeDef *)0x40020800UL)
#define GPIOD      ((GPIO_TypeDef *)0x40020C00UL)
#define GPIOE      ((GPIO_TypeDef *)0x40021000UL)
#define TIM4       ((TIM_TypeDef *)0x40000800UL)
#define USART2     ((USART_TypeDef *)0x40004400UL)
#define SPI1       ((SPI_TypeDef *)0x40013000UL)
#define I2C1       ((I2C_TypeDef *)0x40005400UL)
#define ADC1       ((ADC_TypeDef *)0x40012000UL)
#define ADC_COMMON ((ADC_Common_TypeDef *)0x40012300UL)
#define EXTI       ((EXTI_TypeDef *)0x40013C00UL)
#define SYSCFG     ((SYSCFG_TypeDef *)0x40013800UL)
#define IWDG       ((IWDG_TypeDef *)0x40003000UL)
#define CRC        ((CRC_TypeDef *)0x40023000UL)
#define SysTick    ((SysTick_Type *)0xE000E010UL)
#define NVIC       ((NVIC_Type *)0xE000E100UL)
#define SCB        ((SCB_Type *)0xE000ED00UL)

/* RCC enable bits */
#define RCC_AHB1ENR_GPIOAEN (1u << 0)
#define RCC_AHB1ENR_GPIOBEN (1u << 1)
#define RCC_AHB1ENR_GPIODEN (1u << 3)
#define RCC_AHB1ENR_GPIOEEN (1u << 4)
#define RCC_AHB1ENR_CRCEN   (1u << 12)
#define RCC_APB1ENR_TIM4EN   (1u << 2)
#define RCC_APB1ENR_USART2EN (1u << 17)
#define RCC_APB1ENR_I2C1EN   (1u << 21)
#define RCC_APB1ENR_PWREN    (1u << 28)
#define RCC_APB2ENR_ADC1EN   (1u << 8)
#define RCC_APB2ENR_SPI1EN   (1u << 12)
#define RCC_APB2ENR_SYSCFGEN (1u << 14)

/* IRQ numbers */
#define EXTI0_IRQn  6
#define USART2_IRQn 38

static inline void __enable_irq(void) { __asm volatile("cpsie i" ::: "memory"); }
static inline void __disable_irq(void) { __asm volatile("cpsid i" ::: "memory"); }
static inline void __WFI(void) { __asm volatile("wfi"); }
static inline void __DSB(void) { __asm volatile("dsb 0xF" ::: "memory"); }

static inline void NVIC_EnableIRQ(int irq) { NVIC->ISER[irq >> 5] = 1u << (irq & 31); }
static inline void NVIC_SetPriority(int irq, uint32_t prio) { NVIC->IP[irq] = (uint8_t)(prio << 4); }

static inline void NVIC_SystemReset(void) {
    __DSB();
    SCB->AIRCR = (0x5FAu << 16) | (SCB->AIRCR & (7u << 8)) | (1u << 2);
    __DSB();
    for (;;) {}
}

#endif
