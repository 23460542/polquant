SHELL := /bin/sh

CARGO ?= cargo
COMPOSE ?= docker compose
NPM ?= npm
TRUNK ?= trunk
API_URL ?= http://127.0.0.1:8080
STOOQ_SYMBOLS ?= PKO,KGH
STOOQ_FROM ?= 2024-01-01
STOOQ_TO ?= 2024-01-31

.PHONY: fmt lint test dashboard-check dashboard-build test-e2e run docker-up docker-down ingest-sample ingest-stooq backtest-sample replay-wats-mock

fmt:
	$(CARGO) fmt --all

lint:
	$(CARGO) clippy --workspace --all-targets -- -D warnings

test:
	$(CARGO) test --workspace

dashboard-check:
	$(CARGO) check -p polquant-dashboard-ui --target wasm32-unknown-unknown

dashboard-build:
	cd apps/dashboard-ui && NO_COLOR=false $(TRUNK) build --release

test-e2e: dashboard-build
	$(NPM) run test:e2e

run: dashboard-build
	$(CARGO) run -p polquant-server

docker-up: dashboard-build
	$(COMPOSE) up --build server

docker-down:
	$(COMPOSE) down --remove-orphans

ingest-sample:
	$(CARGO) run -p polquant-cli -- ingest sample

ingest-stooq:
	$(CARGO) run -p polquant-cli -- ingest stooq --symbols "$(STOOQ_SYMBOLS)" --from "$(STOOQ_FROM)" --to "$(STOOQ_TO)"

backtest-sample:
	curl -fsS -X POST "$(API_URL)/backtests/run" \
		-H 'content-type: application/json' \
		-d '{"strategy":"Wig20Momentum"}'

replay-wats-mock:
	$(CARGO) run -p polquant-cli -- replay all --fixture session_restart
