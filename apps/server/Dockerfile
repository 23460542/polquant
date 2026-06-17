# syntax=docker/dockerfile:1

ARG RUST_VERSION=1.96

FROM rust:${RUST_VERSION}-bookworm AS builder
WORKDIR /workspace

COPY Cargo.toml Cargo.lock rustfmt.toml ./
COPY crates ./crates
COPY apps/server ./apps/server
COPY apps/dashboard-ui ./apps/dashboard-ui
COPY data/sample ./data/sample

RUN rustup target add wasm32-unknown-unknown \
    && cargo install trunk --locked

RUN cd apps/dashboard-ui && NO_COLOR=false trunk build --release

RUN cargo build --release -p polquant-server

FROM debian:bookworm-slim AS runtime

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --create-home --uid 10001 --shell /usr/sbin/nologin polquant

WORKDIR /app
COPY --from=builder /workspace/target/release/polquant-server /usr/local/bin/polquant-server
COPY --from=builder /workspace/data/sample ./data/sample

ENV POLQUANT_SERVER_HOST=0.0.0.0 \
    POLQUANT_SERVER_PORT=8080 \
    POLQUANT_SAMPLE_DATA_DIR=/app/data/sample \
    RUST_LOG=polquant=info

EXPOSE 8080
USER polquant

CMD ["polquant-server"]
