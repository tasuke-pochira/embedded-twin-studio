# Embedded Digital Twin Studio — top-level build, test and run entry points.
SHELL     := /bin/bash
CARGO     ?= cargo
NPM       ?= npm
PORT      ?= 8080
GDB_PORT  ?= 3333
FIRMWARE  ?= firmware/build/demo.elf
IMAGE     ?= embedded-twin-studio:latest
BIN       := target/release/twin-studio

.DEFAULT_GOAL := help

help: ## List targets
	@grep -E '^[a-zA-Z0-9_-]+:.*?## ' $(MAKEFILE_LIST) | awk 'BEGIN {FS = ":.*?## "}; {printf "  \033[36m%-14s\033[0m %s\n", $$1, $$2}'

setup: ## Verify toolchains and install web dependencies
	./scripts/check-deps.sh
	$(NPM) --prefix web ci --no-audit --no-fund

firmware: ## Build the demo and cputest firmware (arm-none-eabi-gcc)
	$(MAKE) -C firmware

web: ## Build the Studio web UI into web/dist
	$(NPM) --prefix web run build

build: firmware web ## Release build of everything
	$(CARGO) build --release -p twin-studio --locked

test: firmware ## Rust unit/integration/e2e-server tests + web unit tests
	$(CARGO) test --workspace --locked
	$(NPM) --prefix web test

test-qemu: firmware ## Lockstep CPU verification against QEMU (fails if QEMU is missing)
	TWIN_REQUIRE_QEMU=1 $(CARGO) test -p twin-gdb --test lockstep -- --nocapture

e2e: build ## Browser end-to-end tests (Playwright, headless Chromium)
	cd web && npx playwright install chromium && $(NPM) run e2e

lint: ## rustfmt, clippy (-D warnings) and TypeScript checks
	$(CARGO) fmt --all --check
	$(CARGO) clippy --workspace --all-targets --locked -- -D warnings
	$(NPM) --prefix web run typecheck

scenarios: build ## Run every scenario (JUnit + reports in out/)
	@mkdir -p out
	$(BIN) scenario scenarios/*.toml --junit out/junit.xml --out out/scenarios

snapshot: build ## Headless 3 s run of $(FIRMWARE): snapshot + power/board reports in out/snapshot
	$(BIN) run --firmware $(FIRMWARE) --duration-ms 3000 --out out/snapshot

studio: build ## Launch the Studio at http://localhost:$(PORT) (GDB on :$(GDB_PORT))
	$(BIN) serve --firmware $(FIRMWARE) --port $(PORT) --gdb-port $(GDB_PORT)

dev: firmware ## Hot-reload UI on :5173 against a debug server on :$(PORT)
	$(CARGO) build -p twin-studio
	trap 'kill 0' EXIT; target/debug/twin-studio serve --firmware $(FIRMWARE) --port $(PORT) --gdb-port $(GDB_PORT) --web-dir /nonexistent & \
	TWIN_BACKEND=http://127.0.0.1:$(PORT) $(NPM) --prefix web run dev

docker: ## Build the runtime container image
	docker build -t $(IMAGE) .

docker-test: ## Run the full test gate inside the container toolchain
	docker build --target test -t $(IMAGE)-test .

docker-run: docker ## Run the container (UI :$(PORT), GDB :$(GDB_PORT))
	docker run --rm -p $(PORT):8080 -p $(GDB_PORT):3333 $(IMAGE)

all: lint test build ## Full local CI gate

clean: ## Remove build outputs
	$(CARGO) clean
	$(MAKE) -C firmware clean
	rm -rf web/dist out

.PHONY: help setup firmware web build test test-qemu e2e lint scenarios snapshot studio dev docker docker-test docker-run all clean
