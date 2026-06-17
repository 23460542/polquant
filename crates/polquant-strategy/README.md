# polquant-strategy

Strategy interfaces and sample strategies for backtests and paper trading only.
Strategies emit research signals and portfolio targets, never direct exchange or
broker orders. The risk and OMS crates remain responsible for deciding whether a
target can become a paper order.

The framework provides:

- `Strategy` for completed-bar strategy evaluation.
- `StrategyContext` for one timestamp of completed bars.
- `StrategyState` for deterministic prior-bar history and emitted output.
- `StrategySignal` for rankings, selections, and watchlist events.
- `PortfolioTarget` for desired long-only target weights.
- `RebalanceSchedule` for daily, monthly, or disabled rebalancing.

## Sample Strategies

### WIG20-style momentum

`Wig20MomentumStrategy` ranks the current universe by a blended 3-month and
12-month momentum score, rebalances monthly by default, emits long-only targets,
and caps weight per name. In Polish-market terms this is a WIG20-like large-cap
cash-equity model: it assumes a liquid equity universe, uses completed daily
bars, and leaves WIG20 membership, liquidity filters, and trading eligibility to
upstream data and downstream risk controls.

### Sector-neutral relative strength

`SectorNeutralRelativeStrengthStrategy` uses `sector_map.csv`-style mappings to
rank names within each sector, select a limited number per sector, and apply
per-name and per-sector caps. This matches the way Polish equity portfolios often
need to avoid accidental concentration in banks, insurers, energy, gaming,
retail, or single large issuers when a benchmark or investable universe is small.

### Event-volume breakout

`EventVolumeBreakoutStrategy` compares completed-bar volume with a prior rolling
average and emits a `Watchlist` signal when volume is abnormal. It intentionally
does not emit a portfolio target: GPW volume spikes can be driven by auctions,
corporate actions, index events, disclosures, or one-off liquidity, so this
sample treats the result as a review queue rather than an automatic trade.

## Config From TOML

Each sample config has `from_toml_str` and `from_toml_path` helpers.

```toml
lookback_3m_bars = 63
lookback_12m_bars = 252
target_names = 10
max_weight_per_name = "0.10"
rebalance_schedule = "Monthly"
```

Sector-neutral configs can load the synthetic sample sector file via
`SectorNeutralRelativeStrengthConfig::load_sector_map_csv("data/sample/sector_map.csv")`.

## No-lookahead Rule

Sample strategies compute signals from `StrategyState` history before appending
the current `StrategyContext`. That means a completed bar can trigger a signal,
but it cannot be used as prior history for its own ranking calculation. Backtests
then translate targets to bounded paper orders that can fill only on later market
data.
