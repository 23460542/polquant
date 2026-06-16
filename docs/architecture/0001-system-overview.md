# 0001: System Overview

## Status

Accepted.

## Context

`polquant` is intended to become a Polish-markets quant terminal with clear
boundaries between research, market data, strategy execution, paper trading,
risk, APIs, and future exchange connectivity.

The first milestone must be safe to publish publicly. That means no live trading
code, no real broker or exchange credentials, and no proprietary market data.

## Architecture

The workspace is split by responsibility:

- `polquant-core` owns domain types such as instruments, prices, bars, orders,
  and executions.
- `polquant-data` defines provider-neutral historical data access and mock data.
- `polquant-md` distributes normalized market-data events inside the process.
- `polquant-strategy` defines strategy interfaces.
- `polquant-risk` applies pre-trade limits before the paper OMS accepts orders.
- `polquant-oms` stores paper orders and receipts without broker routing.
- `polquant-backtest` wires historical data, strategy decisions, risk, and OMS.
- `polquant-wats` captures readiness assumptions for future GPW WATS work.
- `polquant-api`, `polquant-cli`, and `apps/server` are user-facing boundaries.

## Decisions

- Keep WATS integration behind a dedicated crate and document assumptions before
  implementing protocol logic.
- Use `rust_decimal` for money and price quantities.
- Use `chrono` for timestamps.
- Use typed errors in libraries and reserve `anyhow` for binaries.
- Start with mock data and paper trading only.

## Non-goals

- Live exchange connectivity.
- Broker integration.
- Credential handling.
- Proprietary data ingestion.
- Database, DuckDB, SQLx, or Parquet dependencies before they are needed.
