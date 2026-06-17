# 0003: Deployment Boundary

## Status

Accepted.

## Context

The current deployable shape is a local paper-mode dashboard backend. It should
look enough like a service to support observability, container startup, and
repeatable smoke tests, while staying explicit that it is not a live trading
deployment.

## Container Image

`apps/server/Dockerfile` builds `polquant-server` in a Rust builder image and
copies only the release binary plus synthetic sample data into a Debian slim
runtime image.

Runtime defaults:

- `POLQUANT_SERVER_HOST=0.0.0.0`
- `POLQUANT_SERVER_PORT=8080`
- `POLQUANT_SAMPLE_DATA_DIR=/app/data/sample`
- `RUST_LOG=polquant=info`

JSON logs can be enabled with:

```bash
POLQUANT_LOG_FORMAT=json docker compose up --build server
```

Tracing writes to stderr, so HTTP and CLI JSON responses remain parseable.

## Local Deployment

The supported local deployment command is:

```bash
make docker-up
```

This starts the API server without Postgres, credentials, live market-data
connections, or paid services.

Optional Postgres can be enabled later with:

```bash
cp .env.example .env
docker compose --profile postgres up --build
```

The application does not currently connect to Postgres; the service is reserved
for future persistence experiments. The default Compose value for
`POSTGRES_PASSWORD` is a placeholder for local validation only; real deployments
must inject secrets outside the repository.

## Promotion Criteria

Before any real deployment target is added, the project should have:

- explicit secret management outside the repository;
- durable audit/event storage design;
- health checks and readiness checks suitable for orchestration;
- a real configuration layer instead of ad hoc environment variables;
- documented data licensing and provenance;
- security review for any broker, exchange, or WATS connectivity.

## Non-goals

- Running live trading.
- Routing orders to brokers or exchanges.
- Shipping real GPW/WATS data.
- Committing secrets, tokens, certificates, passwords, or `.env` files.
