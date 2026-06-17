# 0002: Local Development Workflow

## Status

Accepted.

## Context

`polquant` should be easy to run on Linux, macOS, and WSL2 without introducing
live trading dependencies or secrets. The default local workflow must exercise
the API server, synthetic sample data, replay fixtures, and tests with one-line
commands.

## Local Commands

The root `Makefile` is the supported entry point:

```bash
make fmt
make lint
make test
make run
make docker-up
make docker-down
make ingest-sample
make backtest-sample
make replay-wats-mock
```

`make run` starts the Axum API server locally with Cargo at
`http://127.0.0.1:8080`.

`make docker-up` builds and starts the server container through Docker Compose.
The server listens on `POLQUANT_HOST_PORT`, which defaults to `8080`.

`make test` mirrors CI by running `cargo test --workspace`.

## Docker Compose

The default Compose stack starts only the API server and mounts `data/local` to
`/var/lib/polquant` for future local data experiments.

Postgres is included as an optional service for later persistence work:

```bash
cp .env.example .env
docker compose --profile postgres up --build
```

The Postgres profile is intentionally not required by tests, sample ingest,
backtests, or replay. It should remain optional until a crate needs durable
storage. The checked-in Compose file uses a placeholder local-only Postgres
password so the default server stack can be validated without `.env`; replace it
in `.env` before enabling the Postgres profile for anything beyond throwaway
local testing.

## Local Data

`data/local` is reserved for local-only generated artifacts:

- `data/local/duckdb`: future DuckDB database files
- `data/local/parquet`: future Parquet datasets

Generated files in those directories are ignored. Synthetic sample CSVs remain
in `data/sample` and are copied into the server image.

## WSL2 Notes

The workflow is practical from WSL2 when Docker Desktop integration is enabled
for the distro:

- run `make docker-up` from the WSL checkout, not from a Windows path mounted
  through Docker Desktop file sharing;
- use `http://127.0.0.1:8080` from Windows or WSL for the default server port;
- keep `.env` local and uncommitted;
- if Docker Desktop credentials or networking are unhealthy, fall back to
  `make run` while debugging the container layer.

## Guardrails

- No live trading service is started.
- No broker or exchange credentials are read.
- `.env.example` contains placeholders only; `.env` is ignored.
- The sample data and replay fixtures are synthetic and are not GPW/WATS market
  history.
