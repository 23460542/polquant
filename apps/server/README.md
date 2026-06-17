# polquant-server

Axum API, WebSocket, DuckDB persistence, and dashboard host for local
paper-mode `polquant` workflows.

Run locally:

```bash
make run
```

The server listens on `http://127.0.0.1:8080` and serves the Leptos CSR
dashboard at `/` and `/dashboard`.

Run through Docker Compose from the workspace root:

```bash
make docker-up
```

Stop the Docker stack with:

```bash
make docker-down
```

The container binds to `0.0.0.0:8080` internally and publishes
`POLQUANT_HOST_PORT` on the host, defaulting to `8080`.

## API

- `GET /health`
- `GET /dashboard/build-info`
- `GET /instruments`
- `GET /bars/:symbol`
- `GET /data-sources`
- `GET /portfolio`
- `GET /orders`
- `GET /signals`
- `GET /audit-events`
- `GET /metrics`
- `POST /data/import/stooq`
- `POST /backtests/run`
- `GET /backtests/:id`
- `GET /order-book/:symbol`
- `GET /wats-readiness`
- `WebSocket /ws/market-data`
- `WebSocket /ws/signals`
- `WebSocket /ws/orders`

The bootstrap dataset is local synthetic/sample data. Dashboard imports can add
public Stooq daily bars with provenance tracking; those imports are local
research data and are not official GPW/WATS licensed production data. Backtest
runs use the sample strategy framework, paper OMS, and paper risk checks. No
external paid services are required.

## Observability

Set `POLQUANT_LOG_FORMAT=json` to emit structured JSON logs through
`tracing_subscriber`. The server keeps a recent in-memory audit buffer for the
dashboard Observability page and exposes it through `/audit-events`; current
local metrics are exposed through `/metrics`.

The audit and metric streams are production-style shapes over synthetic data.
They are not live trading telemetry and do not connect to any broker, exchange,
or paid market-data service.

## Runtime Configuration

- `POLQUANT_SERVER_HOST`: bind address, default `127.0.0.1` for Cargo runs and
  `0.0.0.0` in Docker.
- `POLQUANT_SERVER_PORT`: bind port, default `8080`.
- `POLQUANT_LOCAL_DATA_DIR`: local writable state directory, default
  `data/local`; DuckDB lives under `duckdb/polquant.duckdb`.
- `POLQUANT_SAMPLE_DATA_DIR`: synthetic sample CSV directory, defaulting to the
  workspace `data/sample` path for Cargo runs and `/app/data/sample` in Docker.
- `POLQUANT_LOG_FORMAT=json`: enable JSON tracing logs.
