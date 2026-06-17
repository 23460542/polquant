# polquant-observability

Structured observability primitives for local paper-mode `polquant` workflows.

This crate records audit events, point-in-time metrics, and replayable event
envelopes. It deliberately does not implement live trading, broker connectivity,
exchange connectivity, or WATS production access.

## Audit Logs

Audit events are emitted through `tracing` with the target `polquant.audit`.
The same structured records can be kept in memory for dashboard display.

- event audit log: replay, server, and backtest lifecycle events
- order audit log: paper OMS order lifecycle transitions
- risk decision log: paper risk approvals and rejections
- market data gap log: sequence gaps and recovery actions found during replay

Use `POLQUANT_LOG_FORMAT=json` for JSON logs:

```bash
POLQUANT_LOG_FORMAT=json cargo run -p polquant-cli -- replay all --fixture session_restart
```

## Replay Store

`ReplayEventStore` is an abstraction for deterministic event capture. The
current implementation is `InMemoryReplayEventStore`, which is suitable for
tests, local CLI replay, and the static dashboard. A durable append-only store
can implement the same trait later.

The replay fixtures are synthetic and are designed to exercise observability
paths, not to represent real GPW or WATS production data.

## Metrics

`MetricsSnapshot` includes:

- events per second
- market data lag
- order round-trip mock latency
- rejected orders by reason
- strategy signal count
- risk limit utilization
- missing sequence count
- recovery count
