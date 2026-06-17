# polquant-backtest

Event-driven and daily-bar backtesting for `polquant-strategy` strategies.
Strategies emit signals and portfolio targets; the backtester translates targets
into bounded paper orders and then lets risk/OMS accept or reject them.

The crate provides:

- `BacktestConfig` for initial cash, annualization, sectors, corporate actions,
  cost assumptions, slippage assumptions, and fill participation limits.
- `BacktestEngine` for daily-bar runs and event replay.
- `FillModel`, `CostModel`, and `SlippageModel` for deterministic paper fills.
- `EquityCurve` and `PerformanceReport` for JSON-serializable results,
  including strategy signals such as watchlist-only volume events.

Daily bar runs use a conservative no-lookahead rule: strategies receive only
completed bars, orders produced from that bar are submitted to the paper OMS, and
the earliest simulated execution is the next available bar open or later replay
event. Same-bar close fills are intentionally not modeled.

The report includes total return, annualized return, max drawdown, volatility,
Sharpe, Sortino, win rate, turnover, average holding period, exposure by sector,
exposure by instrument, and splits for `PreWats`, `WatsRehearsal`, and
`PostWats` data regimes.

## Synthetic Data Limitations

The sample Polish bars in this repository are fabricated schema examples. They
are not GPW, broker, vendor, or WATS data and should not be used for investment
research conclusions. Synthetic OHLCV bars do not contain real order-book depth,
auction mechanics, halts, fees, borrow constraints, queue priority, taxes,
calendar edge cases, or corporate-action adjustment history.

Backtest results from these samples are useful only for verifying plumbing:
strategy integration, no-lookahead execution order, cost/slippage wiring,
participation caps, report serialization, and regime splitting. Real research
needs licensed or otherwise validated market data plus independently checked
corporate actions, calendars, liquidity assumptions, and fee schedules.
