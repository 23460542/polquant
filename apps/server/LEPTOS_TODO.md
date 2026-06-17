# Leptos Dashboard Notes

The first Leptos CSR dashboard pass is implemented in `apps/dashboard-ui` and
served by Axum from `/` and `/dashboard`. The current asset bundle is checked in
under `apps/dashboard-ui/dist` so `make run` works without an additional
frontend toolchain.

This file tracks follow-up polish, not the initial migration.

## Goals

- Replace the embedded static HTML dashboard with a maintainable Rust-first UI.
- Keep Axum as the dashboard backend and API/WebSocket host.
- Preserve the existing local-only paper-mode guardrails.
- Reuse `polquant-api` DTOs directly in frontend/backend boundaries where practical.
- Keep the UI simple, fast, and operational: dense market data, clear risk state,
  and predictable navigation rather than a marketing-style site.

## Suggested Architecture

- Add a workspace app or crate for the Leptos UI, for example
  `apps/dashboard-ui` or `apps/server/leptos`.
- Keep `apps/server` responsible for:
  - API routes.
  - WebSocket routes.
  - sample data loading.
  - backtest execution.
  - static asset serving.
- Use Leptos for:
  - typed components.
  - route-level pages.
  - client-side state for selected symbol, selected strategy, active backtest,
    and WebSocket connection status.
  - reusable table/card/chart components.
- Start with client-side rendering served by Axum unless server-side rendering is
  clearly useful. SSR can be added later if the app needs deep links with
  preloaded data.

## Pages To Port

- Market overview:
  - health status.
  - instrument count.
  - latest mock market-data tick.
  - data regime indicator.
- Instrument browser:
  - sortable/filterable instrument table.
  - symbol, name, venue, segment, currency, tick size.
  - click-through to chart and order book pages.
- Chart page:
  - symbol selector.
  - daily bar table.
  - lightweight chart component for OHLC/close and volume.
  - show synthetic-data warning.
- Order book page:
  - bid/ask ladder from `GET /order-book/:symbol`.
  - live last-price indicator from `/ws/market-data`.
  - book timestamp and data regime.
- Strategy lab:
  - sample strategy selector.
  - editable config form for WIG20 momentum, sector-neutral relative strength,
    and event-volume breakout.
  - run button calling `POST /backtests/run`.
  - validation errors surfaced inline.
- Backtest results:
  - total return, drawdown, orders, signals.
  - equity curve.
  - fills/orders table.
  - signal table.
  - regime split.
- Portfolio/risk:
  - portfolio snapshot.
  - paper risk mode.
  - kill-switch status.
  - recent order stream.
- WATS readiness monitor:
  - current data regime.
  - session id.
  - reference data version.
  - market data status.
  - order gateway status.
  - drop copy status.
  - risk gateway status.
  - last snapshot time.
  - last incremental event time.
  - gap/recovery status.
  - kill switch status.
- Settings:
  - local server URL.
  - sample-data source.
  - WebSocket status.
  - synthetic-data limitations.

## API And State Work

- Keep these endpoints stable before wiring the Leptos UI:
  - `GET /health`
  - `GET /instruments`
  - `GET /bars/:symbol`
  - `GET /portfolio`
  - `GET /orders`
  - `GET /signals`
  - `POST /backtests/run`
  - `GET /backtests/:id`
  - `GET /order-book/:symbol`
  - `GET /wats-readiness`
  - `WebSocket /ws/market-data`
  - `WebSocket /ws/signals`
  - `WebSocket /ws/orders`
- Add typed API helpers in the Leptos app instead of ad hoc `fetch` calls in
  every component.
- Decide whether `polquant-api` should expose frontend-friendly DTOs only, or
  whether the UI should consume richer domain models directly.
- Make backtest IDs and stored results durable enough for refresh within the
  same server session.
- Add a small route for dashboard build metadata if useful:
  `GET /dashboard/build-info`.

## Component Checklist

- App shell with sidebar navigation and responsive mobile layout.
- Status badge component for health, WATS services, and WebSocket connection
  state.
- Data table component with stable column sizing and deterministic sorting.
- Symbol selector component.
- Backtest run form component.
- Metric card component.
- Order book ladder component.
- Signal list component.
- Equity curve/chart component.
- WATS readiness grid component.
- Error boundary and loading states.

## Testing And Verification

- Add Rust unit tests for any UI-facing API helpers.
- Add route smoke tests for the Axum server once the dashboard asset serving is
  split from the embedded HTML.
- Add browser-level smoke checks for:
  - dashboard loads.
  - instruments render.
  - bars render for `PKO`.
  - WebSocket market data updates a visible field.
  - sample backtest can be triggered from the Strategy lab.
  - WATS readiness monitor renders every required status field.
- Keep `cargo fmt --all`, `cargo test --workspace`, and
  `cargo clippy --workspace --all-targets -- -D warnings` green.

## Follow-Up Steps

1. Replace the checked-in JavaScript asset with a reproducible WASM build once
   `trunk` or an equivalent frontend build command is standardized.
2. Add browser-level smoke checks for the dashboard after a browser runner is
   selected for the workspace.
3. Keep expanding typed frontend API helpers around `polquant-api` DTOs as pages
   move from the static asset bundle into compiled Leptos components.

## Non-Goals

- No live trading.
- No broker credentials.
- No proprietary market-data adapters.
- No paid external services.
- No complex auth until there is a real deployment target.
- No heavy charting dependency unless the lightweight chart/table approach is
  clearly insufficient.
