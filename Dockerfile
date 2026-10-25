# Embedded Digital Twin Studio — reproducible multi-stage build.
#
#   docker build -t embedded-twin-studio .               runtime image
#   docker build --target test .                         full test gate (incl. QEMU lockstep)
#   docker run -p 8080:8080 -p 3333:3333 embedded-twin-studio

ARG RUST_VERSION=1.88
ARG NODE_VERSION=20.19
ARG DEBIAN=bookworm

# ---------------------------------------------------------------- web UI
FROM node:${NODE_VERSION}-${DEBIAN}-slim AS web
WORKDIR /src/web
COPY web/package.json web/package-lock.json ./
RUN npm ci --no-audit --no-fund
COPY web/ ./
COPY crates/twin-proto/tests/fixtures /src/crates/twin-proto/tests/fixtures
RUN npm test && npm run build

# ---------------------------------------------------------------- firmware
FROM debian:${DEBIAN}-slim AS firmware
RUN apt-get update \
 && apt-get install -y --no-install-recommends gcc-arm-none-eabi libnewlib-arm-none-eabi make \
 && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY firmware/ firmware/
RUN make -C firmware

# ---------------------------------------------------------------- server
FROM rust:${RUST_VERSION}-slim-${DEBIAN} AS rust
WORKDIR /src
COPY Cargo.toml Cargo.lock rustfmt.toml ./
COPY crates/ crates/
COPY boards/ boards/
RUN cargo build --release --locked -p twin-studio \
 && cp target/release/twin-studio /usr/local/bin/twin-studio

# ---------------------------------------------------------------- test gate
FROM rust AS test
RUN apt-get update \
 && apt-get install -y --no-install-recommends qemu-system-arm gdb-multiarch gcc-arm-none-eabi libnewlib-arm-none-eabi make \
 && rm -rf /var/lib/apt/lists/*
COPY firmware/ firmware/
COPY scenarios/ scenarios/
COPY --from=firmware /src/firmware/build firmware/build
ENV TWIN_REQUIRE_QEMU=1
RUN cargo test --workspace --locked

# ---------------------------------------------------------------- runtime
FROM debian:${DEBIAN}-slim AS runtime
# QEMU enables `--backend qemu`; build with --build-arg WITH_QEMU=0 for a ~100 MB smaller image.
ARG WITH_QEMU=1
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates curl \
 && if [ "$WITH_QEMU" = "1" ]; then apt-get install -y --no-install-recommends qemu-system-arm; fi \
 && rm -rf /var/lib/apt/lists/* \
 && useradd --system --uid 10001 --create-home --home-dir /home/twin twin
WORKDIR /opt/twin
COPY --from=rust /usr/local/bin/twin-studio /usr/local/bin/twin-studio
COPY --from=web /src/web/dist web/dist
COPY --from=firmware /src/firmware/build firmware/build
COPY boards/ boards/
COPY scenarios/ scenarios/
USER twin
ENV TWIN_HOST=0.0.0.0 \
    TWIN_PORT=8080 \
    TWIN_GDB_PORT=3333 \
    TWIN_WEB_DIR=/opt/twin/web/dist \
    TWIN_SCENARIO_DIR=/opt/twin/scenarios \
    TWIN_FIRMWARE=/opt/twin/firmware/build/demo.elf \
    TWIN_LOG=info
EXPOSE 8080 3333
HEALTHCHECK --interval=15s --timeout=3s --start-period=10s --retries=3 \
  CMD curl -fsS http://127.0.0.1:8080/api/health || exit 1
ENTRYPOINT ["twin-studio"]
CMD ["serve"]
