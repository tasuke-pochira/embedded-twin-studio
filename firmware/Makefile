# Firmware for the Embedded Digital Twin Studio (arm-none-eabi-gcc).
CROSS   ?= arm-none-eabi-
CC      := $(CROSS)gcc
OBJCOPY := $(CROSS)objcopy
OBJDUMP := $(CROSS)objdump
SIZE    := $(CROSS)size

BUILD   := build
ARCH    := -mcpu=cortex-m4 -mthumb -mfloat-abi=soft
CFLAGS  := $(ARCH) -O2 -g3 -std=c11 -Wall -Wextra -Werror -ffreestanding \
           -ffunction-sections -fdata-sections -Icommon
LDFLAGS := $(ARCH) -nostdlib -T common/stm32f407.ld -Wl,--gc-sections -Wl,--no-warn-rwx-segments

APPS    := demo cputest

all: $(foreach a,$(APPS),$(BUILD)/$(a).elf $(BUILD)/$(a).bin $(BUILD)/$(a).hex $(BUILD)/$(a).lst)

$(BUILD)/%.elf: %/main.c common/startup.c common/stm32f407.h common/stm32f407.ld | $(BUILD)
	$(CC) $(CFLAGS) $(LDFLAGS) -o $@ $*/main.c common/startup.c -lgcc
	$(SIZE) $@

$(BUILD)/%.bin: $(BUILD)/%.elf
	$(OBJCOPY) -O binary $< $@

$(BUILD)/%.hex: $(BUILD)/%.elf
	$(OBJCOPY) -O ihex $< $@

$(BUILD)/%.lst: $(BUILD)/%.elf
	$(OBJDUMP) -d -S $< > $@

$(BUILD):
	mkdir -p $@

clean:
	rm -rf $(BUILD)

.PHONY: all clean
.SECONDARY:
