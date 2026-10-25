#!/usr/bin/env bash
# One-command bootstrap for the Embedded Digital Twin Studio.
#
#   ./setup.sh                 check toolchains, install web deps, build, test
#   ./setup.sh --run           ... then launch the Studio (http://localhost:8080)
#   ./setup.sh --install-deps  install missing system packages first (Debian/Ubuntu, uses sudo)
#   ./setup.sh --skip-tests    build without running the test suites
#   ./setup.sh --docker        build and run the container instead of a native toolchain
set -euo pipefail
cd "$(dirname "$0")"

RUN=0 INSTALL=0 TESTS=1 DOCKER=0
for arg in "$@"; do
  case "$arg" in
    --run) RUN=1 ;;
    --install-deps) INSTALL=1 ;;
    --skip-tests) TESTS=0 ;;
    --docker) DOCKER=1 ;;
    -h | --help)
      sed -n '2,8p' "$0" | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    *)
      echo "unknown option: $arg (see --help)" >&2
      exit 2
      ;;
  esac
done

step() { printf '\n\033[1;36m==> %s\033[0m\n' "$*"; }

if [ "$DOCKER" -eq 1 ]; then
  step "Building container image"
  docker build -t embedded-twin-studio:latest .
  step "Starting Studio on http://localhost:8080 (GDB on :3333)"
  exec docker run --rm -p 8080:8080 -p 3333:3333 embedded-twin-studio:latest
fi

if [ "$INSTALL" -eq 1 ]; then
  step "Installing system packages"
  if command -v apt-get >/dev/null; then
    sudo apt-get update
    sudo apt-get install -y --no-install-recommends make curl ca-certificates \
      gcc-arm-none-eabi libnewlib-arm-none-eabi qemu-system-arm gdb-multiarch
  else
    echo "Automatic install supports apt-based systems; install the tools listed by scripts/check-deps.sh manually." >&2
  fi
  if ! command -v cargo >/dev/null; then
    echo "Rust is missing: install it from https://rustup.rs (rustup is the supported installer)." >&2
    exit 1
  fi
  if ! command -v node >/dev/null; then
    echo "Node.js ≥ 20.19 is missing: install it from https://nodejs.org or with nvm." >&2
    exit 1
  fi
fi

step "Checking toolchains"
./scripts/check-deps.sh

step "Installing web dependencies"
npm --prefix web ci --no-audit --no-fund

step "Building firmware, web UI and server (release)"
make build

if [ "$TESTS" -eq 1 ]; then
  step "Running test suites"
  make test
  make scenarios
fi

echo
echo "Done. Binary: target/release/twin-studio"
echo "  make studio     launch the Studio (http://localhost:8080, GDB :3333)"
echo "  make snapshot   headless run with power report and snapshot"
echo "  make e2e        browser end-to-end tests"

if [ "$RUN" -eq 1 ]; then
  step "Launching Studio on http://localhost:8080"
  exec make studio
fi
