# polquant

`polquant` is a Rust-first quant trading terminal workspace focused on Polish
markets, starting with the Warsaw Stock Exchange ecosystem. The project is a
local research and paper-trading dashboard rather than a monolithic trading bot
or live WATS trading system.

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
- `crates/polquant-backtest`: event-driven and daily-bar backtesting with paper fills, costs, slippage, and reports.
- `crates/polquant-strategy`: signal/target strategy framework and sample Polish-market strategies.
- `crates/polquant-observability`: structured audit events, metrics snapshots, and replay event stores.
- `crates/polquant-risk`: pre-trade paper risk checks.
- `crates/polquant-oms`: paper order-management system.
- `crates/polquant-wats`: WATS readiness stubs and assumptions.
- `crates/polquant-api`: API DTOs shared by applications.
- `crates/polquant-cli`: terminal entry point.
- `apps/server`: Axum API, WebSocket, persistence, and dashboard host.
- `apps/dashboard-ui`: Leptos CSR dashboard crate plus built static assets.
- `docs/architecture`: architecture decision records and overviews.
- `docs/wats-readiness`: WATS assumptions and readiness notes.
- `data/sample` and `data/fixtures`: fabricated sample data only.

## Development

Use Rust 1.88 or newer.

```bash
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

The same checks are available through the root `Makefile`:

```bash
make fmt
make lint
make test
```

Run the CLI demo:

```bash
cargo run -p polquant-cli -- ingest sample
cargo run -p polquant-cli -- ingest stooq --symbols PKO,KGH --from 2024-01-01 --to 2024-01-31
cargo run -p polquant-cli -- inspect instruments
cargo run -p polquant-cli -- inspect bars --symbol PKO
cargo run -p polquant-cli -- replay market-data --fixture wats_launch_day
cargo run -p polquant-cli -- replay orders --fixture paper_session
cargo run -p polquant-cli -- replay all --fixture session_restart
```

Enable JSON logs for CLI or server runs with:

```bash
POLQUANT_LOG_FORMAT=json cargo run -p polquant-cli -- replay all --fixture session_restart
```

Run the local dashboard server:

```bash
make run
```

Then open `http://127.0.0.1:8080/`. The dashboard serves the Leptos CSR asset
bundle from Axum, exposes market-data/order WebSockets, and clearly marks data
as synthetic sample data or public Stooq import data.

Run the same API server in Docker:

```bash
make docker-up
```

Stop the Docker stack:

```bash
make docker-down
```

Local runtime configuration can be copied from `.env.example` to `.env`; real
`.env` files are ignored and must not be committed. DuckDB state is stored under
`${POLQUANT_LOCAL_DATA_DIR:-data/local}/duckdb/polquant.duckdb`.

## Guardrails

- Rust 2021 workspace with no unsafe code.
- `anyhow` is reserved for binaries.
- Library crates use typed errors via `thiserror`.
- Money and prices use `rust_decimal`.
- Time uses `chrono`.
- No live trading, broker routing, real credentials, or proprietary feeds.
- Observability is local and paper-mode only. Audit logs, metrics, and replay
  fixtures are structured for production-style inspection, but the events are
  synthetic and must not be interpreted as real GPW/WATS market history.

## Data Ingestion

`polquant-data` exposes provider-neutral traits for reference data, historical
bars, corporate actions, and future news ingestion. The strict sample CSV loader
reads only synthetic files from `data/sample`; rows marked as non-synthetic are
rejected.

A separate Stooq importer can load public historical daily bars for local
research workflows:

```bash
cargo run -p polquant-cli -- ingest stooq --symbols PKO,KGH --from 2024-01-01 --to 2024-01-31
```

The server exposes the same importer through `POST /data/import/stooq` and
tracks imported datasets through `GET /data-sources`. Imported Stooq data is
stored with public-data provenance and is not treated as licensed GPW/WATS data.
Venue symbols default to Stooq `*.pl` provider tickers and can be overridden with
`--map PKO=pko.pl,KGH=kgh.pl` or a JSON `symbol_map`.

Later adapters should implement the same traits:

- GPW licensed data can map official reference files and historical products into
  `ReferenceDataSource`, `HistoricalBarSource`, and `CorporateActionSource`.
- Broker exports can normalize account-specific fills, bars, and corporate
  action adjustments before entering research or paper workflows.
- WATS rehearsal or post-WATS feeds can set `DataRegime::WatsRehearsal` or
  `DataRegime::PostWats` so they do not mix silently with pre-WATS samples.
- DuckDB-backed local persistence stores imported instruments, daily bars,
  data-source provenance, backtest results, runtime snapshots, audit events, and
  metrics snapshots for the dashboard server.
