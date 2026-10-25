#!/usr/bin/env bash
# Report the toolchains the Studio needs, with minimum versions.
set -uo pipefail

ok=0
need() { # name min_version_hint command...
  local name=$1 hint=$2
  shift 2
  if out=$("$@" 2>/dev/null | head -n1); then
    printf '  \033[32m✓\033[0m %-22s %s\n' "$name" "$out"
  else
    printf '  \033[31m✗\033[0m %-22s missing (%s)\n' "$name" "$hint"
    ok=1
  fi
}
want() { # optional tools
  local name=$1 hint=$2
  shift 2
  if out=$("$@" 2>/dev/null | head -n1); then
    printf '  \033[32m✓\033[0m %-22s %s\n' "$name" "$out"
  else
    printf '  \033[33m-\033[0m %-22s optional: %s\n' "$name" "$hint"
  fi
}

echo "Required:"
need "cargo (Rust ≥ 1.88)" "https://rustup.rs" cargo --version
need "node (≥ 20.19)" "https://nodejs.org or nvm" node --version
need "npm" "ships with node" npm --version
need "arm-none-eabi-gcc" "apt install gcc-arm-none-eabi libnewlib-arm-none-eabi" arm-none-eabi-gcc --version
need "make" "apt install make" make --version
echo "Optional:"
want "qemu-system-arm" "QEMU backend + lockstep verification (apt install qemu-system-arm)" qemu-system-arm --version
want "gdb-multiarch" "debug the twin with GDB (apt install gdb-multiarch)" gdb-multiarch --version
want "docker" "container build" docker --version

if [ "$ok" -ne 0 ]; then
  echo "Install the missing tools (see docs/runbook.md) or run ./setup.sh --install-deps on Debian/Ubuntu."
fi
node -e 'const [a,b]=process.versions.node.split(".").map(Number); process.exit(a>20||(a===20&&b>=19)?0:1)' 2>/dev/null || { echo "node ≥ 20.19 is required by Vite"; ok=1; }
exit $ok
