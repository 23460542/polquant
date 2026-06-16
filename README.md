# polquant

`polquant` is a Rust-first quant trading terminal workspace focused on Polish
markets, starting with the Warsaw Stock Exchange ecosystem. The project is
designed as a modular research and paper-trading platform rather than a
monolithic trading bot.

The initial workspace intentionally uses mock market data and paper order
management only. There is no live exchange connectivity, no broker integration,
no credentials, and no proprietary market data in this repository.

## Product Vision

`polquant` aims to become a professional terminal for research, backtesting,
monitoring, and eventual WSE/GPW market connectivity. The architecture keeps
domain models, data access, market data distribution, strategy evaluation, risk
checks, order management, WATS readiness, APIs, and user-facing applications in
separate crates so each layer can evolve independently.

Future GPW WATS integration is treated as a capability boundary, not as a
hard-coded data provider. Current code defines placeholders and assumptions only.

## Workspace Layout

- `crates/polquant-core`: shared Polish-market domain types.
- `crates/polquant-data`: provider-neutral data traits and mock fixtures.
- `crates/polquant-md`: market-data event model and in-memory bus.
- `crates/polquant-backtest`: simple backtest loop wiring strategies to paper OMS.
- `crates/polquant-strategy`: strategy traits and sample paper-only strategy.
- `crates/polquant-risk`: pre-trade paper risk checks.
- `crates/polquant-oms`: paper order-management system.
- `crates/polquant-wats`: WATS readiness stubs and assumptions.
- `crates/polquant-api`: API DTOs shared by applications.
- `crates/polquant-cli`: terminal entry point.
- `apps/server`: server placeholder using the shared API layer.
- `docs/architecture`: architecture decision records and overviews.
- `docs/wats-readiness`: WATS assumptions and readiness notes.
- `data/sample` and `data/fixtures`: fabricated sample data only.

## Development

```bash
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Run the CLI demo:

```bash
cargo run -p polquant-cli -- sample-bars
```

Run the server placeholder:

```bash
cargo run -p polquant-server
```

## Guardrails

- Rust 2021 workspace with no unsafe code.
- `anyhow` is reserved for binaries.
- Library crates use typed errors via `thiserror`.
- Money and prices use `rust_decimal`.
- Time uses `chrono`.
- No live trading, broker routing, real credentials, or proprietary feeds.
