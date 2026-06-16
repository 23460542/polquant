# 0001: WATS Assumptions

## Status

Draft readiness note.

## Scope

This document records assumptions for eventual GPW WATS integration. The current
repository does not implement WATS sessions, order entry, market data gateways,
certificates, credential storage, or live trading.

## Assumptions To Validate Later

- WATS integration will require a dedicated adapter boundary separate from
  provider-neutral historical data access.
- Session configuration, authentication material, and network endpoints must be
  injected at runtime and must never be committed.
- Protocol-specific sequence handling, replay, throttling, and recovery should
  live outside strategy and risk crates.
- Paper trading should remain usable without any WATS dependency.
- Compliance, certification, and exchange documentation must be reviewed before
  implementing live order-entry behavior.

## Current Guardrail

`polquant-wats` exposes stubs and readiness metadata only. Any future live
session implementation should require an explicit design update and tests that
prove credentials and proprietary data are excluded from the repository.
