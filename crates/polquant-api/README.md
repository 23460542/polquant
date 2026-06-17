# polquant-api

Shared DTOs for CLI and server boundaries.

The crate defines paper-mode dashboard payloads for health, instruments, bars,
portfolio/risk, orders, strategy signals, backtest run/results, WATS readiness,
order-book views, observability audit events, metrics snapshots, and WebSocket
stream envelopes.

The optional `research` module defines commentary-only AI/research DTOs and
provider traits. `NullAIProvider` is the default no-network implementation; the
`ollama` and `openai` feature flags expose provider shells without requiring an
API key in the default app path.
