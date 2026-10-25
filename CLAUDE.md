# CLAUDE.md — Embedded Digital Twin Studio

Read `PROGRESS.md` first: it is the hand-off log (newest entry on top) and
says where to resume. Update it when you finish a unit of work.

## Commands

```bash
make build        # firmware + web + release server
make test         # cargo test --workspace + web unit tests (needs firmware; builds it)
make lint         # fmt --check, clippy -D warnings, tsc
make test-qemu    # QEMU lockstep (mandatory in CI via TWIN_REQUIRE_QEMU=1)
make e2e          # Playwright against the release server
make studio       # serve on :8080 (GDB :3333)
```

The repository lives on a root-owned mount. Use
`git -c safe.directory=$PWD ...` rather than changing the global git config.
`sed -i` cannot preserve permissions here; edit files with Python or the
editor tools.

## Conventions

- Rust edition 2024, MSRV 1.88, rustfmt width 140 (`rustfmt.toml`); clippy
  must be clean with `-D warnings`.
- twin-core has no I/O and no threads, and it is deterministic: every random
  effect draws from a seeded `rng::Rng`.
- Wire-format changes: bump `twin_proto::VERSION`, update `web/src/proto.ts`,
  regenerate the fixtures (`UPDATE_FIXTURES=1 cargo test -p twin-proto`).
- New scenario files must be listed in `crates/twin-engine/tests/scenarios.rs`
  (a test enforces this).
- Firmware is built with `-mfloat-abi=soft`; the FPU is not emulated (NOCP
  fault, as on silicon with CP10/11 disabled).
- Commit messages follow `feat(core|engine|comm|ui)`, `docs`, `ci`, `style`,
  `chore`.

## Where things are

See README.md ("Repository layout") and docs/architecture.md.
