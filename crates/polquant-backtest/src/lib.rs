//! Event-driven and daily-bar backtesting for `polquant` strategies.
//!
//! Daily bars are handled with a conservative next-open execution model:
//! strategies observe only completed bars, generated orders are queued, and
//! fills can begin only from later market data. This keeps the sample strategy
//! path free of same-bar close lookahead.

#![forbid(unsafe_code)]

use chrono::{DateTime, NaiveTime, TimeZone, Utc};
use polquant_core::{
    Bar, ClientOrderId, CoreError, DataRegime, Instrument, InstrumentId, MarketDataEvent, Money,
    Order, OrderBookSnapshot, OrderType, Price, Quantity, Side, Symbol, TimeInForce, Trade,
    TradingDate,
};
use polquant_oms::{OmsError, OrderStatus, PaperFill, PaperOms};
use polquant_strategy::{
    PortfolioTarget, Strategy, StrategyContext, StrategyDecision, StrategyError, StrategySignal,
};
use rust_decimal::prelude::ToPrimitive;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

const BASIS_POINTS_DENOMINATOR: i64 = 10_000;

/// Backtest errors.
#[derive(Debug, thiserror::Error)]
pub enum BacktestError {
    /// Strategy evaluation failed.
    #[error(transparent)]
    Strategy(#[from] StrategyError),
    /// Paper OMS submission or fill handling failed.
    #[error(transparent)]
    Oms(#[from] OmsError),
    /// Core validation failed while constructing simulated fills.
    #[error(transparent)]
    Core(#[from] CoreError),
    /// JSON serialization failed.
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

/// Liquidity bucket used for slippage assumptions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LiquidityBucket {
    /// Very liquid large-cap instrument.
    High,
    /// Medium liquidity instrument.
    Medium,
    /// Low liquidity instrument.
    Low,
    /// Sparse or synthetic liquidity.
    Illiquid,
}

/// One notional threshold for assigning a liquidity bucket.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiquidityBucketRule {
    /// Minimum daily traded notional for this bucket.
    pub min_daily_notional: Money,
    /// Bucket used when the threshold is met.
    pub bucket: LiquidityBucket,
}

/// Transaction cost assumptions applied to every simulated fill.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CostModel {
    /// Commission in basis points of traded notional.
    pub commission_bps: Decimal,
    /// Extra transaction tax or exchange fee in basis points.
    pub fee_bps: Decimal,
    /// Fixed fee per fill.
    pub fixed_fee: Money,
    /// Minimum fee per fill after bps and fixed components.
    pub minimum_fee: Money,
}

impl CostModel {
    /// Zero-cost model useful for isolating strategy behavior in tests.
    #[must_use]
    pub fn zero() -> Self {
        Self {
            commission_bps: Decimal::ZERO,
            fee_bps: Decimal::ZERO,
            fixed_fee: Money::pln(Decimal::ZERO),
            minimum_fee: Money::pln(Decimal::ZERO),
        }
    }

    /// Conservative paper-equity defaults for Polish cash-equity research.
    #[must_use]
    pub fn polish_equity_defaults() -> Self {
        Self {
            commission_bps: Decimal::new(8, 0),
            fee_bps: Decimal::new(1, 0),
            fixed_fee: Money::pln(Decimal::ZERO),
            minimum_fee: Money::pln(Decimal::new(1, 0)),
        }
    }

    /// Estimates total costs for one fill.
    #[must_use]
    pub fn estimate(&self, notional: Money) -> Money {
        let bps = self.commission_bps + self.fee_bps;
        let variable = notional.amount() * bps_rate(bps);
        let mut cost = variable + self.fixed_fee.amount();
        if cost < self.minimum_fee.amount() {
            cost = self.minimum_fee.amount();
        }
        Money::new(cost, notional.currency())
    }
}

impl Default for CostModel {
    fn default() -> Self {
        Self::polish_equity_defaults()
    }
}

/// Slippage assumptions by liquidity bucket.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlippageModel {
    /// Basis points paid in high-liquidity instruments.
    pub high_liquidity_bps: Decimal,
    /// Basis points paid in medium-liquidity instruments.
    pub medium_liquidity_bps: Decimal,
    /// Basis points paid in low-liquidity instruments.
    pub low_liquidity_bps: Decimal,
    /// Basis points paid in illiquid instruments.
    pub illiquid_bps: Decimal,
}

impl SlippageModel {
    /// No-slippage model useful for tests.
    #[must_use]
    pub fn zero() -> Self {
        Self {
            high_liquidity_bps: Decimal::ZERO,
            medium_liquidity_bps: Decimal::ZERO,
            low_liquidity_bps: Decimal::ZERO,
            illiquid_bps: Decimal::ZERO,
        }
    }

    /// Conservative synthetic defaults by liquidity bucket.
    #[must_use]
    pub fn polish_equity_defaults() -> Self {
        Self {
            high_liquidity_bps: Decimal::new(2, 0),
            medium_liquidity_bps: Decimal::new(5, 0),
            low_liquidity_bps: Decimal::new(15, 0),
            illiquid_bps: Decimal::new(35, 0),
        }
    }

    /// Returns the configured basis points for a bucket.
    #[must_use]
    pub fn bps_for(&self, bucket: LiquidityBucket) -> Decimal {
        match bucket {
            LiquidityBucket::High => self.high_liquidity_bps,
            LiquidityBucket::Medium => self.medium_liquidity_bps,
            LiquidityBucket::Low => self.low_liquidity_bps,
            LiquidityBucket::Illiquid => self.illiquid_bps,
        }
    }

    /// Applies adverse slippage to a reference price.
    pub fn apply(
        &self,
        side: Side,
        reference_price: Price,
        bucket: LiquidityBucket,
    ) -> Result<Price, CoreError> {
        let adjustment = bps_rate(self.bps_for(bucket));
        let multiplier = match side {
            Side::Buy => Decimal::ONE + adjustment,
            Side::Sell => Decimal::ONE - adjustment,
        };
        Price::new(
            reference_price.value() * multiplier,
            reference_price.currency(),
        )
    }
}

impl Default for SlippageModel {
    fn default() -> Self {
        Self::polish_equity_defaults()
    }
}

/// Fill model for daily-bar and event-replay simulation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FillModel {
    /// Maximum fraction of observed volume the backtest may participate in.
    pub max_participation_rate: Decimal,
    /// Ordered liquidity thresholds from highest to lowest notional.
    pub liquidity_rules: Vec<LiquidityBucketRule>,
    /// Fallback bucket when no threshold matches.
    pub fallback_liquidity_bucket: LiquidityBucket,
}

impl FillModel {
    /// Creates a fill model with a max participation rate and default buckets.
    #[must_use]
    pub fn with_max_participation_rate(max_participation_rate: Decimal) -> Self {
        Self {
            max_participation_rate,
            ..Self::default()
        }
    }

    /// Determines the liquidity bucket from one completed daily bar.
    #[must_use]
    pub fn liquidity_bucket_for_bar(&self, bar: &Bar) -> LiquidityBucket {
        let daily_notional = bar.close.value() * bar.volume.units();
        self.liquidity_rules
            .iter()
            .find(|rule| daily_notional >= rule.min_daily_notional.amount())
            .map_or(self.fallback_liquidity_bucket, |rule| rule.bucket)
    }

    /// Determines the liquidity bucket from one replay trade.
    #[must_use]
    pub fn liquidity_bucket_for_trade(&self, trade: &Trade) -> LiquidityBucket {
        let notional = trade.price.value() * trade.quantity.units();
        self.liquidity_rules
            .iter()
            .find(|rule| notional >= rule.min_daily_notional.amount())
            .map_or(self.fallback_liquidity_bucket, |rule| rule.bucket)
    }

    fn fillable_quantity(&self, remaining: Decimal, observed_quantity: Decimal) -> Decimal {
        if remaining <= Decimal::ZERO || observed_quantity <= Decimal::ZERO {
            return Decimal::ZERO;
        }

        let participation_rate = self
            .max_participation_rate
            .clamp(Decimal::ZERO, Decimal::ONE);
        let max_quantity = observed_quantity * participation_rate;
        decimal_min(remaining, max_quantity)
    }
}

impl Default for FillModel {
    fn default() -> Self {
        Self {
            max_participation_rate: Decimal::new(10, 2),
            liquidity_rules: vec![
                LiquidityBucketRule {
                    min_daily_notional: Money::pln(Decimal::new(5_000_000, 0)),
                    bucket: LiquidityBucket::High,
                },
                LiquidityBucketRule {
                    min_daily_notional: Money::pln(Decimal::new(1_000_000, 0)),
                    bucket: LiquidityBucket::Medium,
                },
                LiquidityBucketRule {
                    min_daily_notional: Money::pln(Decimal::new(100_000, 0)),
                    bucket: LiquidityBucket::Low,
                },
            ],
            fallback_liquidity_bucket: LiquidityBucket::Illiquid,
        }
    }
}

/// Corporate action type modeled by the backtester.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CorporateActionKind {
    /// Cash dividend credited to long holders.
    Dividend,
    /// Split or reverse split ratio applied to open quantity and average price.
    Split,
}

/// Corporate action adjustment available to a backtest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CorporateActionAdjustment {
    /// Venue-local symbol affected by the action.
    pub symbol: Symbol,
    /// Effective timestamp. Daily runs apply actions before same-day fills.
    pub effective_at: DateTime<Utc>,
    /// Action kind.
    pub kind: CorporateActionKind,
    /// Dividend amount per share, when applicable.
    pub amount: Option<Money>,
    /// Split ratio, when applicable.
    pub ratio: Option<Decimal>,
    /// Data regime for split reporting.
    pub data_regime: DataRegime,
    /// Optional source or note.
    pub note: Option<String>,
}

impl CorporateActionAdjustment {
    /// Creates a dividend adjustment.
    #[must_use]
    pub fn dividend(
        symbol: Symbol,
        effective_at: DateTime<Utc>,
        amount: Money,
        data_regime: DataRegime,
    ) -> Self {
        Self {
            symbol,
            effective_at,
            kind: CorporateActionKind::Dividend,
            amount: Some(amount),
            ratio: None,
            data_regime,
            note: None,
        }
    }

    /// Creates a split adjustment.
    #[must_use]
    pub fn split(
        symbol: Symbol,
        effective_at: DateTime<Utc>,
        ratio: Decimal,
        data_regime: DataRegime,
    ) -> Self {
        Self {
            symbol,
            effective_at,
            kind: CorporateActionKind::Split,
            amount: None,
            ratio: Some(ratio),
            data_regime,
            note: None,
        }
    }
}

/// Backtest configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BacktestConfig {
    /// Starting cash.
    pub initial_cash: Money,
    /// Trading days used for annualization.
    pub annualization_days: u16,
    /// Annual risk-free rate used in Sharpe/Sortino calculations.
    pub risk_free_rate: Decimal,
    /// Fill assumptions, including max participation.
    pub fill_model: FillModel,
    /// Transaction cost assumptions.
    pub cost_model: CostModel,
    /// Slippage assumptions by liquidity bucket.
    pub slippage_model: SlippageModel,
    /// Optional sector mapping keyed by venue-local symbol.
    pub sector_by_symbol: BTreeMap<String, String>,
    /// Corporate actions known at simulation start.
    pub corporate_actions: Vec<CorporateActionAdjustment>,
}

impl BacktestConfig {
    /// Creates a config with realistic default paper assumptions.
    #[must_use]
    pub fn new(initial_cash: Money) -> Self {
        Self {
            initial_cash,
            ..Self::default()
        }
    }

    /// Adds or replaces a sector mapping entry.
    #[must_use]
    pub fn with_sector(mut self, symbol: impl Into<String>, sector: impl Into<String>) -> Self {
        self.sector_by_symbol
            .insert(symbol.into().to_ascii_uppercase(), sector.into());
        self
    }

    /// Adds a corporate action adjustment.
    #[must_use]
    pub fn with_corporate_action(mut self, action: CorporateActionAdjustment) -> Self {
        self.corporate_actions.push(action);
        self
    }
}

impl Default for BacktestConfig {
    fn default() -> Self {
        Self {
            initial_cash: Money::pln(Decimal::new(1_000_000, 0)),
            annualization_days: 252,
            risk_free_rate: Decimal::ZERO,
            fill_model: FillModel::default(),
            cost_model: CostModel::default(),
            slippage_model: SlippageModel::default(),
            sector_by_symbol: BTreeMap::new(),
            corporate_actions: Vec::new(),
        }
    }
}

/// Event replay input for the backtest engine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum BacktestEvent {
    /// Completed bar. Strategies receive these after prior fills are processed.
    Bar(Bar),
    /// Last-sale trade event used for event-driven fills.
    Trade(Trade),
    /// Core market-data event.
    MarketData(MarketDataEvent),
    /// Corporate action event.
    CorporateAction(CorporateActionAdjustment),
}

impl BacktestEvent {
    /// Event timestamp used for deterministic replay ordering.
    #[must_use]
    pub fn timestamp(&self) -> DateTime<Utc> {
        match self {
            Self::Bar(bar) => bar.start,
            Self::Trade(trade) => trade.timestamp,
            Self::MarketData(event) => market_data_event_timestamp(event),
            Self::CorporateAction(action) => action.effective_at,
        }
    }

    /// Event data regime.
    #[must_use]
    pub fn data_regime(&self) -> DataRegime {
        match self {
            Self::Bar(bar) => bar.data_regime,
            Self::Trade(trade) => trade.data_regime,
            Self::MarketData(event) => event.data_regime(),
            Self::CorporateAction(action) => action.data_regime,
        }
    }
}

/// Simulated fill record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BacktestFill {
    /// Related order id.
    pub order_id: ClientOrderId,
    /// Filled instrument.
    pub instrument: Instrument,
    /// Fill side.
    pub side: Side,
    /// Filled quantity.
    pub quantity: Quantity,
    /// Execution price after slippage.
    pub price: Price,
    /// Transaction cost charged for the fill.
    pub transaction_cost: Money,
    /// Liquidity bucket used for slippage.
    pub liquidity_bucket: LiquidityBucket,
    /// Slippage applied in basis points.
    pub slippage_bps: Decimal,
    /// Fill timestamp.
    pub filled_at: DateTime<Utc>,
    /// Data regime of the execution source.
    pub data_regime: DataRegime,
}

impl BacktestFill {
    fn notional(&self) -> Money {
        Money::new(
            self.price.value() * self.quantity.units(),
            self.price.currency(),
        )
    }
}

/// One point in an equity curve.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EquityPoint {
    /// Point timestamp.
    pub timestamp: DateTime<Utc>,
    /// Trading date.
    pub trading_date: TradingDate,
    /// Data regime associated with the point.
    pub data_regime: DataRegime,
    /// Cash balance after fills/corporate actions.
    pub cash: Money,
    /// Total equity.
    pub equity: Money,
    /// Gross exposure.
    pub gross_exposure: Money,
    /// Signed net exposure.
    pub net_exposure: Money,
}

/// Serializable equity curve.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct EquityCurve {
    /// Time-ordered points.
    pub points: Vec<EquityPoint>,
}

impl EquityCurve {
    /// Returns the last equity value, if present.
    #[must_use]
    pub fn last_equity(&self) -> Option<Money> {
        self.points.last().map(|point| point.equity)
    }
}

/// Performance for one data regime.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RegimePerformance {
    /// Data regime.
    pub data_regime: DataRegime,
    /// Number of equity points in the regime.
    pub observations: usize,
    /// Total return within observed points for the regime.
    pub total_return: f64,
    /// Annualized volatility for the regime.
    pub volatility: f64,
    /// Max drawdown for the regime.
    pub max_drawdown: f64,
    /// Orders submitted while processing this regime.
    pub orders_submitted: usize,
    /// Orders with at least one fill in this regime.
    pub orders_filled: usize,
    /// Turnover attributed to this regime.
    pub turnover: f64,
}

/// Serializable performance report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PerformanceReport {
    /// Strategy name.
    pub strategy_name: String,
    /// Starting cash.
    pub starting_cash: Money,
    /// Ending equity.
    pub ending_equity: Money,
    /// Total return.
    pub total_return: f64,
    /// Annualized return.
    pub annualized_return: f64,
    /// Maximum drawdown.
    pub max_drawdown: f64,
    /// Annualized volatility.
    pub volatility: f64,
    /// Annualized Sharpe ratio.
    pub sharpe: f64,
    /// Annualized Sortino ratio.
    pub sortino: f64,
    /// Fraction of closed trades with positive realized PnL.
    pub win_rate: f64,
    /// Total traded notional divided by average equity.
    pub turnover: f64,
    /// Average holding period in days across closed trades.
    pub average_holding_period_days: f64,
    /// Average absolute exposure by sector, as a fraction of equity.
    pub exposure_by_sector: BTreeMap<String, f64>,
    /// Average absolute exposure by instrument symbol, as a fraction of equity.
    pub exposure_by_instrument: BTreeMap<String, f64>,
    /// Performance split by data regime.
    pub regime_split: Vec<RegimePerformance>,
    /// Equity curve.
    pub equity_curve: EquityCurve,
    /// Simulated fills.
    pub fills: Vec<BacktestFill>,
    /// Research signals emitted by the strategy.
    pub strategy_signals: Vec<StrategySignal>,
    /// Bars processed.
    pub bars_processed: usize,
    /// Events processed.
    pub events_processed: usize,
    /// Orders submitted to the paper OMS.
    pub orders_submitted: usize,
    /// Orders with at least one simulated fill.
    pub orders_filled: usize,
    /// Total transaction costs.
    pub total_transaction_costs: Money,
    /// Total slippage cost versus reference prices.
    pub total_slippage_costs: Money,
}

impl PerformanceReport {
    /// Serializes the report as compact JSON.
    pub fn to_json_string(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(self)
    }

    /// Returns the split for one regime.
    #[must_use]
    pub fn regime(&self, data_regime: DataRegime) -> Option<&RegimePerformance> {
        self.regime_split
            .iter()
            .find(|split| split.data_regime == data_regime)
    }
}

/// Backtest summary retained for callers that only need loop counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BacktestSummary {
    /// Number of bars processed.
    pub bars_processed: usize,
    /// Number of replay events processed.
    pub events_processed: usize,
    /// Number of paper orders submitted.
    pub orders_submitted: usize,
    /// Number of simulated fills.
    pub fills: usize,
}

/// Backtest engine wiring one strategy to one paper OMS and simulator state.
#[derive(Debug, Clone)]
pub struct BacktestEngine<S> {
    strategy: S,
    oms: PaperOms,
    config: BacktestConfig,
    state: SimulationState,
    last_report: Option<PerformanceReport>,
}

impl<S> BacktestEngine<S>
where
    S: Strategy,
{
    /// Creates a backtest engine with default config.
    #[must_use]
    pub fn new(strategy: S, oms: PaperOms) -> Self {
        Self::with_config(strategy, oms, BacktestConfig::default())
    }

    /// Creates a backtest engine with explicit config.
    #[must_use]
    pub fn with_config(strategy: S, oms: PaperOms, config: BacktestConfig) -> Self {
        let state = SimulationState::new(config.initial_cash);
        Self {
            strategy,
            oms,
            config,
            state,
            last_report: None,
        }
    }

    /// Runs a daily-bar backtest and returns a full performance report.
    pub fn run_daily_bars(&mut self, bars: &[Bar]) -> Result<PerformanceReport, BacktestError> {
        self.reset_state();
        let mut sorted_bars = bars.to_vec();
        sorted_bars.sort_by_key(|bar| (bar.start, bar.instrument.symbol.as_str().to_string()));

        let mut index = 0;
        while index < sorted_bars.len() {
            let timestamp = sorted_bars[index].start;
            let mut end = index;
            while end < sorted_bars.len() && sorted_bars[end].start == timestamp {
                end += 1;
            }
            let daily_bars = &sorted_bars[index..end];
            let data_regime = daily_bars
                .first()
                .map_or(DataRegime::Unknown, |bar| bar.data_regime);

            self.apply_configured_corporate_actions(timestamp)?;
            for bar in daily_bars {
                self.state.bars_processed += 1;
                self.process_bar_fills(bar)?;
                self.state.update_mark(&bar.instrument, bar.close);
            }
            let context = StrategyContext::new(timestamp, data_regime, daily_bars.to_vec());
            self.submit_strategy_decisions(&context)?;
            self.record_equity_point(timestamp, data_regime);
            index = end;
        }

        let report = self.build_report();
        self.last_report = Some(report.clone());
        Ok(report)
    }

    /// Runs a deterministic event replay and returns a full performance report.
    pub fn run_event_replay(
        &mut self,
        events: &[BacktestEvent],
    ) -> Result<PerformanceReport, BacktestError> {
        self.reset_state();
        let mut sorted_events = events.to_vec();
        sorted_events.sort_by_key(BacktestEvent::timestamp);

        for event in &sorted_events {
            self.state.events_processed += 1;
            self.apply_configured_corporate_actions(event.timestamp())?;
            match event {
                BacktestEvent::Bar(bar) => {
                    self.state.bars_processed += 1;
                    self.process_bar_fills(bar)?;
                    self.state.update_mark(&bar.instrument, bar.close);
                    let context = StrategyContext::from_bar(bar.clone());
                    self.submit_strategy_decisions(&context)?;
                    self.record_equity_point(bar.start, bar.data_regime);
                }
                BacktestEvent::Trade(trade) => {
                    self.process_trade_fills(trade)?;
                    self.state.update_mark(&trade.instrument, trade.price);
                    self.record_equity_point(trade.timestamp, trade.data_regime);
                }
                BacktestEvent::MarketData(event) => {
                    self.process_market_data_event(event)?;
                }
                BacktestEvent::CorporateAction(action) => {
                    self.apply_corporate_action(action)?;
                    self.record_equity_point(action.effective_at, action.data_regime);
                }
            }
        }

        let report = self.build_report();
        self.last_report = Some(report.clone());
        Ok(report)
    }

    /// Compatibility helper returning only run counts for daily bars.
    pub fn run_bars(&mut self, bars: &[Bar]) -> Result<BacktestSummary, BacktestError> {
        let report = self.run_daily_bars(bars)?;
        Ok(BacktestSummary {
            bars_processed: report.bars_processed,
            events_processed: report.events_processed,
            orders_submitted: report.orders_submitted,
            fills: report.fills.len(),
        })
    }

    /// Returns the paper OMS after a run.
    #[must_use]
    pub fn oms(&self) -> &PaperOms {
        &self.oms
    }

    /// Returns the active config.
    #[must_use]
    pub fn config(&self) -> &BacktestConfig {
        &self.config
    }

    /// Returns the last report produced by this engine, if any.
    #[must_use]
    pub fn last_report(&self) -> Option<&PerformanceReport> {
        self.last_report.as_ref()
    }

    fn reset_state(&mut self) {
        self.state = SimulationState::new(self.config.initial_cash);
        self.last_report = None;
    }

    fn submit_strategy_decisions(
        &mut self,
        context: &StrategyContext,
    ) -> Result<(), BacktestError> {
        self.oms.set_data_regime(context.data_regime);
        for decision in self.strategy.on_bars(context)? {
            match decision {
                StrategyDecision::Signal(signal) => {
                    self.state.strategy_signals.push(signal);
                }
                StrategyDecision::PortfolioTarget(target) => {
                    self.submit_portfolio_target(target, context.as_of)?;
                }
            }
        }
        Ok(())
    }

    fn submit_portfolio_target(
        &mut self,
        target: PortfolioTarget,
        submitted_at: DateTime<Utc>,
    ) -> Result<(), BacktestError> {
        let Some(reference_price) = self.state.marks.get(&target.instrument.id).copied() else {
            return Ok(());
        };
        let equity = self
            .state
            .equity_point(submitted_at, target.data_regime)
            .equity
            .amount();
        let desired_quantity = if reference_price.value() > Decimal::ZERO {
            equity * target.target_weight / reference_price.value()
        } else {
            Decimal::ZERO
        };
        let current_quantity = self
            .state
            .positions
            .get(&target.instrument.id)
            .map_or(Decimal::ZERO, |position| position.quantity);
        let delta = desired_quantity - current_quantity;
        if delta == Decimal::ZERO {
            return Ok(());
        }

        let side = if delta > Decimal::ZERO {
            Side::Buy
        } else {
            Side::Sell
        };
        let quantity = Quantity::new(delta.abs())?;
        let order_id = ClientOrderId::new(format!(
            "target-{}-{}-{}-{}",
            target.strategy_name,
            target.instrument.symbol.as_str(),
            submitted_at.timestamp(),
            self.state.orders_submitted + 1
        ))?;
        let order = Order::limit(
            order_id,
            target.instrument.clone(),
            side,
            quantity,
            reference_price,
            TimeInForce::Day,
            submitted_at,
        );
        let receipt = self.oms.submit(order.clone())?;
        self.state.orders_submitted += 1;
        self.state
            .orders_by_regime
            .entry(target.data_regime)
            .and_modify(|count| *count += 1)
            .or_insert(1);
        if matches!(
            receipt.status,
            OrderStatus::Accepted | OrderStatus::PartiallyFilled | OrderStatus::Filled
        ) {
            self.state.pending_orders.push(PendingOrder::new(
                order,
                target.data_regime,
                submitted_at,
            ));
        }
        Ok(())
    }

    fn process_bar_fills(&mut self, bar: &Bar) -> Result<(), BacktestError> {
        let bucket = self.config.fill_model.liquidity_bucket_for_bar(bar);
        let mut retained = Vec::new();
        let pending_orders = std::mem::take(&mut self.state.pending_orders);
        for mut pending in pending_orders {
            if pending.order.instrument.id != bar.instrument.id {
                retained.push(pending);
                continue;
            }

            let fill_quantity = self
                .config
                .fill_model
                .fillable_quantity(pending.remaining_quantity, bar.volume.units());
            if fill_quantity > Decimal::ZERO
                && is_order_marketable_at_price(&pending.order, bar.open)
            {
                let fill = self.create_fill(
                    &pending.order,
                    fill_quantity,
                    bar.open,
                    bucket,
                    bar.start,
                    bar.data_regime,
                )?;
                self.apply_fill(fill)?;
                pending.remaining_quantity -= fill_quantity;
            }

            if pending.remaining_quantity > Decimal::ZERO
                && !matches!(pending.order.time_in_force, TimeInForce::Day)
            {
                retained.push(pending);
            }
        }
        self.state.pending_orders = retained;
        Ok(())
    }

    fn process_trade_fills(&mut self, trade: &Trade) -> Result<(), BacktestError> {
        let bucket = self.config.fill_model.liquidity_bucket_for_trade(trade);
        let mut retained = Vec::new();
        let pending_orders = std::mem::take(&mut self.state.pending_orders);
        for mut pending in pending_orders {
            if pending.order.instrument.id != trade.instrument.id {
                retained.push(pending);
                continue;
            }

            let fill_quantity = self
                .config
                .fill_model
                .fillable_quantity(pending.remaining_quantity, trade.quantity.units());
            if fill_quantity > Decimal::ZERO
                && is_order_marketable_at_price(&pending.order, trade.price)
            {
                let fill = self.create_fill(
                    &pending.order,
                    fill_quantity,
                    trade.price,
                    bucket,
                    trade.timestamp,
                    trade.data_regime,
                )?;
                self.apply_fill(fill)?;
                pending.remaining_quantity -= fill_quantity;
            }

            if pending.remaining_quantity > Decimal::ZERO
                && !matches!(pending.order.time_in_force, TimeInForce::Day)
            {
                retained.push(pending);
            }
        }
        self.state.pending_orders = retained;
        Ok(())
    }

    fn process_order_book_fills(
        &mut self,
        snapshot: &OrderBookSnapshot,
    ) -> Result<(), BacktestError> {
        let mut retained = Vec::new();
        let pending_orders = std::mem::take(&mut self.state.pending_orders);
        for mut pending in pending_orders {
            if pending.order.instrument.id != snapshot.instrument_id {
                retained.push(pending);
                continue;
            }

            let best_level = match pending.order.side {
                Side::Buy => snapshot.asks.first(),
                Side::Sell => snapshot.bids.first(),
            };
            if let Some(level) = best_level {
                let fill_quantity = self
                    .config
                    .fill_model
                    .fillable_quantity(pending.remaining_quantity, level.quantity.units());
                if fill_quantity > Decimal::ZERO
                    && is_order_marketable_at_price(&pending.order, level.price)
                {
                    let fill = self.create_fill(
                        &pending.order,
                        fill_quantity,
                        level.price,
                        LiquidityBucket::High,
                        snapshot.captured_at,
                        snapshot.data_regime,
                    )?;
                    self.apply_fill(fill)?;
                    pending.remaining_quantity -= fill_quantity;
                }
            }

            if pending.remaining_quantity > Decimal::ZERO
                && !matches!(pending.order.time_in_force, TimeInForce::Day)
            {
                retained.push(pending);
            }
        }
        self.state.pending_orders = retained;
        Ok(())
    }

    fn process_market_data_event(&mut self, event: &MarketDataEvent) -> Result<(), BacktestError> {
        match event {
            MarketDataEvent::Trade(trade) => {
                let synthetic_trade = Trade {
                    instrument: self
                        .state
                        .instrument_by_id
                        .get(&trade.instrument_id)
                        .cloned()
                        .unwrap_or_else(|| {
                            Instrument::polish_equity(trade.symbol.clone(), trade.venue)
                        }),
                    price: trade.price,
                    quantity: trade.quantity,
                    timestamp: trade.traded_at,
                    data_regime: trade.data_regime,
                };
                self.process_trade_fills(&synthetic_trade)?;
                self.state
                    .update_mark(&synthetic_trade.instrument, synthetic_trade.price);
                self.record_equity_point(trade.traded_at, trade.data_regime);
            }
            MarketDataEvent::OrderBook(snapshot) => {
                self.process_order_book_fills(snapshot)?;
                if let Some(mark_price) = order_book_mark(snapshot) {
                    let instrument = self
                        .state
                        .instrument_by_id
                        .get(&snapshot.instrument_id)
                        .cloned()
                        .unwrap_or_else(|| {
                            Instrument::polish_equity(snapshot.symbol.clone(), snapshot.venue)
                        });
                    self.state.update_mark(&instrument, mark_price);
                }
                self.record_equity_point(snapshot.captured_at, snapshot.data_regime);
            }
            MarketDataEvent::TradingPhase {
                event_time,
                data_regime,
                ..
            } => {
                self.record_equity_point(*event_time, *data_regime);
            }
            MarketDataEvent::ReferenceData(snapshot) => {
                for instrument in &snapshot.instruments {
                    self.state
                        .instrument_by_id
                        .insert(instrument.id.clone(), instrument.clone());
                }
                self.record_equity_point(snapshot.as_of, snapshot.data_regime);
            }
        }
        Ok(())
    }

    fn create_fill(
        &self,
        order: &Order,
        quantity: Decimal,
        reference_price: Price,
        bucket: LiquidityBucket,
        filled_at: DateTime<Utc>,
        data_regime: DataRegime,
    ) -> Result<BacktestFill, BacktestError> {
        let execution_price =
            self.config
                .slippage_model
                .apply(order.side, reference_price, bucket)?;
        let quantity = Quantity::new(quantity)?;
        let notional = Money::new(
            execution_price.value() * quantity.units(),
            execution_price.currency(),
        );
        Ok(BacktestFill {
            order_id: order.order_id.clone(),
            instrument: order.instrument.clone(),
            side: order.side,
            quantity,
            price: execution_price,
            transaction_cost: self.config.cost_model.estimate(notional),
            liquidity_bucket: bucket,
            slippage_bps: self.config.slippage_model.bps_for(bucket),
            filled_at,
            data_regime,
        })
    }

    fn apply_fill(&mut self, fill: BacktestFill) -> Result<(), BacktestError> {
        self.oms.apply_fill(PaperFill {
            order_id: fill.order_id.clone(),
            trade_id: None,
            price: fill.price,
            quantity: fill.quantity,
            filled_at: fill.filled_at,
        })?;
        self.state.apply_fill(&fill);
        Ok(())
    }

    fn apply_configured_corporate_actions(
        &mut self,
        timestamp: DateTime<Utc>,
    ) -> Result<(), BacktestError> {
        let due_actions = self
            .config
            .corporate_actions
            .iter()
            .enumerate()
            .filter(|(index, action)| {
                action.effective_at <= timestamp
                    && !self.state.applied_corporate_actions.contains(index)
            })
            .map(|(index, action)| (index, action.clone()))
            .collect::<Vec<_>>();

        for (index, action) in due_actions {
            self.apply_corporate_action(&action)?;
            self.state.applied_corporate_actions.insert(index);
        }
        Ok(())
    }

    fn apply_corporate_action(
        &mut self,
        action: &CorporateActionAdjustment,
    ) -> Result<(), BacktestError> {
        self.state.apply_corporate_action(action)?;
        Ok(())
    }

    fn record_equity_point(&mut self, timestamp: DateTime<Utc>, data_regime: DataRegime) {
        let point = self.state.equity_point(timestamp, data_regime);
        self.state.accumulate_exposures(&point, &self.config);
        self.state.equity_curve.points.push(point);
    }

    fn build_report(&self) -> PerformanceReport {
        let ending_equity = self
            .state
            .equity_curve
            .last_equity()
            .unwrap_or(self.config.initial_cash);
        let returns = equity_returns(&self.state.equity_curve.points);
        let average_equity = average_equity(&self.state.equity_curve.points)
            .unwrap_or_else(|| money_to_f64(self.config.initial_cash));
        let total_return = total_return(
            money_to_f64(self.config.initial_cash),
            money_to_f64(ending_equity),
        );
        let annualized_return = annualized_return(
            total_return,
            self.state.equity_curve.points.first(),
            self.state.equity_curve.points.last(),
            self.config.annualization_days,
        );
        let total_turnover = decimal_to_f64(self.state.total_traded_notional);
        let turnover = if average_equity > 0.0 {
            total_turnover / average_equity
        } else {
            0.0
        };

        PerformanceReport {
            strategy_name: self.strategy.name().to_string(),
            starting_cash: self.config.initial_cash,
            ending_equity,
            total_return,
            annualized_return,
            max_drawdown: max_drawdown(&self.state.equity_curve.points),
            volatility: annualized_volatility(&returns, self.config.annualization_days),
            sharpe: sharpe_ratio(
                &returns,
                self.config.annualization_days,
                decimal_to_f64(self.config.risk_free_rate),
            ),
            sortino: sortino_ratio(
                &returns,
                self.config.annualization_days,
                decimal_to_f64(self.config.risk_free_rate),
            ),
            win_rate: self.state.win_rate(),
            turnover,
            average_holding_period_days: self.state.average_holding_period_days(),
            exposure_by_sector: self.state.normalized_sector_exposure(),
            exposure_by_instrument: self.state.normalized_instrument_exposure(),
            regime_split: self.build_regime_split(),
            equity_curve: self.state.equity_curve.clone(),
            fills: self.state.fills.clone(),
            strategy_signals: self.state.strategy_signals.clone(),
            bars_processed: self.state.bars_processed,
            events_processed: self.state.events_processed,
            orders_submitted: self.state.orders_submitted,
            orders_filled: self.state.filled_order_ids.len(),
            total_transaction_costs: Money::new(
                self.state.total_transaction_costs,
                self.config.initial_cash.currency(),
            ),
            total_slippage_costs: Money::new(
                self.state.total_slippage_costs,
                self.config.initial_cash.currency(),
            ),
        }
    }

    fn build_regime_split(&self) -> Vec<RegimePerformance> {
        let mut regimes = vec![
            DataRegime::PreWats,
            DataRegime::WatsRehearsal,
            DataRegime::PostWats,
        ];
        for point in &self.state.equity_curve.points {
            if !regimes.contains(&point.data_regime) {
                regimes.push(point.data_regime);
            }
        }
        regimes
            .into_iter()
            .filter_map(|data_regime| {
                let points = self
                    .state
                    .equity_curve
                    .points
                    .iter()
                    .filter(|point| point.data_regime == data_regime)
                    .cloned()
                    .collect::<Vec<_>>();
                let observations = points.len();
                let submitted = self
                    .state
                    .orders_by_regime
                    .get(&data_regime)
                    .copied()
                    .unwrap_or(0);
                let filled = self
                    .state
                    .filled_orders_by_regime
                    .get(&data_regime)
                    .map_or(0, HashSet::len);
                let turnover_notional = self
                    .state
                    .turnover_by_regime
                    .get(&data_regime)
                    .copied()
                    .unwrap_or(Decimal::ZERO);
                if observations == 0 && submitted == 0 && filled == 0 {
                    return None;
                }
                let returns = equity_returns(&points);
                let regime_average_equity = average_equity(&points)
                    .unwrap_or_else(|| money_to_f64(self.config.initial_cash));
                Some(RegimePerformance {
                    data_regime,
                    observations,
                    total_return: points.last().map_or(0.0, |last| {
                        total_return(
                            points
                                .first()
                                .map_or(0.0, |first| money_to_f64(first.equity)),
                            money_to_f64(last.equity),
                        )
                    }),
                    volatility: annualized_volatility(&returns, self.config.annualization_days),
                    max_drawdown: max_drawdown(&points),
                    orders_submitted: submitted,
                    orders_filled: filled,
                    turnover: if regime_average_equity > 0.0 {
                        decimal_to_f64(turnover_notional) / regime_average_equity
                    } else {
                        0.0
                    },
                })
            })
            .collect()
    }
}

#[derive(Debug, Clone)]
struct PendingOrder {
    order: Order,
    remaining_quantity: Decimal,
}

impl PendingOrder {
    fn new(order: Order, _data_regime: DataRegime, _submitted_after: DateTime<Utc>) -> Self {
        Self {
            remaining_quantity: order.quantity.units(),
            order,
        }
    }
}

#[derive(Debug, Clone)]
struct PositionState {
    instrument: Instrument,
    quantity: Decimal,
    average_price: Option<Price>,
    opened_at: Option<DateTime<Utc>>,
}

impl PositionState {
    fn new(instrument: Instrument) -> Self {
        Self {
            instrument,
            quantity: Decimal::ZERO,
            average_price: None,
            opened_at: None,
        }
    }

    fn market_value(&self, marks: &HashMap<InstrumentId, Price>) -> Decimal {
        marks
            .get(&self.instrument.id)
            .or(self.average_price.as_ref())
            .map_or(Decimal::ZERO, |price| self.quantity * price.value())
    }
}

#[derive(Debug, Clone)]
struct SimulationState {
    initial_cash: Money,
    cash: Decimal,
    positions: HashMap<InstrumentId, PositionState>,
    marks: HashMap<InstrumentId, Price>,
    instrument_by_id: HashMap<InstrumentId, Instrument>,
    pending_orders: Vec<PendingOrder>,
    fills: Vec<BacktestFill>,
    strategy_signals: Vec<StrategySignal>,
    equity_curve: EquityCurve,
    orders_submitted: usize,
    orders_by_regime: HashMap<DataRegime, usize>,
    filled_order_ids: HashSet<ClientOrderId>,
    filled_orders_by_regime: HashMap<DataRegime, HashSet<ClientOrderId>>,
    turnover_by_regime: HashMap<DataRegime, Decimal>,
    bars_processed: usize,
    events_processed: usize,
    total_traded_notional: Decimal,
    total_transaction_costs: Decimal,
    total_slippage_costs: Decimal,
    closed_trade_stats: ClosedTradeStats,
    sector_exposure_accumulator: BTreeMap<String, f64>,
    instrument_exposure_accumulator: BTreeMap<String, f64>,
    exposure_observations: usize,
    applied_corporate_actions: HashSet<usize>,
}

impl SimulationState {
    fn new(initial_cash: Money) -> Self {
        Self {
            initial_cash,
            cash: initial_cash.amount(),
            positions: HashMap::new(),
            marks: HashMap::new(),
            instrument_by_id: HashMap::new(),
            pending_orders: Vec::new(),
            fills: Vec::new(),
            strategy_signals: Vec::new(),
            equity_curve: EquityCurve::default(),
            orders_submitted: 0,
            orders_by_regime: HashMap::new(),
            filled_order_ids: HashSet::new(),
            filled_orders_by_regime: HashMap::new(),
            turnover_by_regime: HashMap::new(),
            bars_processed: 0,
            events_processed: 0,
            total_traded_notional: Decimal::ZERO,
            total_transaction_costs: Decimal::ZERO,
            total_slippage_costs: Decimal::ZERO,
            closed_trade_stats: ClosedTradeStats::default(),
            sector_exposure_accumulator: BTreeMap::new(),
            instrument_exposure_accumulator: BTreeMap::new(),
            exposure_observations: 0,
            applied_corporate_actions: HashSet::new(),
        }
    }

    fn update_mark(&mut self, instrument: &Instrument, price: Price) {
        self.instrument_by_id
            .insert(instrument.id.clone(), instrument.clone());
        self.marks.insert(instrument.id.clone(), price);
    }

    fn apply_fill(&mut self, fill: &BacktestFill) {
        self.instrument_by_id
            .insert(fill.instrument.id.clone(), fill.instrument.clone());
        self.marks.insert(fill.instrument.id.clone(), fill.price);
        let notional = fill.notional();
        let signed_quantity = match fill.side {
            Side::Buy => fill.quantity.units(),
            Side::Sell => -fill.quantity.units(),
        };
        self.cash -= match fill.side {
            Side::Buy => notional.amount() + fill.transaction_cost.amount(),
            Side::Sell => -notional.amount() + fill.transaction_cost.amount(),
        };
        self.total_traded_notional += notional.amount().abs();
        self.total_transaction_costs += fill.transaction_cost.amount();
        self.filled_order_ids.insert(fill.order_id.clone());
        self.filled_orders_by_regime
            .entry(fill.data_regime)
            .or_default()
            .insert(fill.order_id.clone());
        self.turnover_by_regime
            .entry(fill.data_regime)
            .and_modify(|turnover| *turnover += notional.amount().abs())
            .or_insert(notional.amount().abs());
        self.total_slippage_costs += notional.amount() * bps_rate(fill.slippage_bps).abs();

        let position = self
            .positions
            .entry(fill.instrument.id.clone())
            .or_insert_with(|| PositionState::new(fill.instrument.clone()));
        apply_position_fill(
            position,
            signed_quantity,
            fill.price,
            fill.filled_at,
            &mut self.closed_trade_stats,
        );
        self.fills.push(fill.clone());
    }

    fn apply_corporate_action(
        &mut self,
        action: &CorporateActionAdjustment,
    ) -> Result<(), CoreError> {
        for position in self
            .positions
            .values_mut()
            .filter(|position| position.instrument.symbol == action.symbol)
        {
            match action.kind {
                CorporateActionKind::Dividend => {
                    if position.quantity > Decimal::ZERO {
                        if let Some(amount) = action.amount {
                            self.cash += position.quantity * amount.amount();
                        }
                    }
                }
                CorporateActionKind::Split => {
                    if let Some(ratio) = action.ratio {
                        if ratio > Decimal::ZERO {
                            position.quantity *= ratio;
                            position.average_price = position
                                .average_price
                                .map(|price| Price::new(price.value() / ratio, price.currency()))
                                .transpose()?;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn equity_point(&self, timestamp: DateTime<Utc>, data_regime: DataRegime) -> EquityPoint {
        let gross_exposure = self.gross_exposure();
        let net_exposure = self.net_exposure();
        let equity = self.cash + net_exposure;
        EquityPoint {
            timestamp,
            trading_date: TradingDate::new(timestamp.date_naive()),
            data_regime,
            cash: Money::new(self.cash, self.initial_cash.currency()),
            equity: Money::new(equity, self.initial_cash.currency()),
            gross_exposure: Money::new(gross_exposure, self.initial_cash.currency()),
            net_exposure: Money::new(net_exposure, self.initial_cash.currency()),
        }
    }

    fn gross_exposure(&self) -> Decimal {
        self.positions
            .values()
            .map(|position| position.market_value(&self.marks).abs())
            .sum()
    }

    fn net_exposure(&self) -> Decimal {
        self.positions
            .values()
            .map(|position| position.market_value(&self.marks))
            .sum()
    }

    fn accumulate_exposures(&mut self, point: &EquityPoint, config: &BacktestConfig) {
        let equity = money_to_f64(point.equity).abs();
        if equity <= 0.0 {
            return;
        }
        self.exposure_observations += 1;
        for position in self.positions.values() {
            let exposure = decimal_to_f64(position.market_value(&self.marks).abs()) / equity;
            if exposure == 0.0 {
                continue;
            }
            let symbol = position.instrument.symbol.as_str().to_string();
            self.instrument_exposure_accumulator
                .entry(symbol.clone())
                .and_modify(|value| *value += exposure)
                .or_insert(exposure);
            let sector = config
                .sector_by_symbol
                .get(&symbol)
                .cloned()
                .unwrap_or_else(|| "Unknown".to_string());
            self.sector_exposure_accumulator
                .entry(sector)
                .and_modify(|value| *value += exposure)
                .or_insert(exposure);
        }
    }

    fn normalized_sector_exposure(&self) -> BTreeMap<String, f64> {
        normalize_exposure_map(
            &self.sector_exposure_accumulator,
            self.exposure_observations,
        )
    }

    fn normalized_instrument_exposure(&self) -> BTreeMap<String, f64> {
        normalize_exposure_map(
            &self.instrument_exposure_accumulator,
            self.exposure_observations,
        )
    }

    fn win_rate(&self) -> f64 {
        if self.closed_trade_stats.closed_trades == 0 {
            return 0.0;
        }
        self.closed_trade_stats.winning_trades as f64 / self.closed_trade_stats.closed_trades as f64
    }

    fn average_holding_period_days(&self) -> f64 {
        if self.closed_trade_stats.holding_period_count == 0 {
            return 0.0;
        }
        self.closed_trade_stats.holding_period_days_total
            / self.closed_trade_stats.holding_period_count as f64
    }
}

#[derive(Debug, Clone, Default)]
struct ClosedTradeStats {
    winning_trades: usize,
    closed_trades: usize,
    holding_period_days_total: f64,
    holding_period_count: usize,
}

fn apply_position_fill(
    position: &mut PositionState,
    signed_quantity: Decimal,
    price: Price,
    timestamp: DateTime<Utc>,
    stats: &mut ClosedTradeStats,
) {
    let current_quantity = position.quantity;
    if current_quantity == Decimal::ZERO || same_decimal_sign(current_quantity, signed_quantity) {
        let current_notional = position.average_price.map_or(Decimal::ZERO, |average| {
            average.value() * current_quantity.abs()
        });
        let new_quantity = current_quantity + signed_quantity;
        position.quantity = new_quantity;
        if new_quantity != Decimal::ZERO {
            let new_notional = current_notional + price.value() * signed_quantity.abs();
            position.average_price = Some(
                Price::new(new_notional / new_quantity.abs(), price.currency()).unwrap_or(price),
            );
            if position.opened_at.is_none() {
                position.opened_at = Some(timestamp);
            }
        }
        return;
    }

    let closing_quantity = decimal_min(current_quantity.abs(), signed_quantity.abs());
    if closing_quantity > Decimal::ZERO {
        let average = position.average_price.unwrap_or(price);
        let pnl_per_unit = if current_quantity > Decimal::ZERO {
            price.value() - average.value()
        } else {
            average.value() - price.value()
        };
        let realized = pnl_per_unit * closing_quantity;
        stats.closed_trades += 1;
        if realized > Decimal::ZERO {
            stats.winning_trades += 1;
        }
        if let Some(opened_at) = position.opened_at {
            let held_seconds = (timestamp - opened_at).num_seconds().max(0) as f64;
            stats.holding_period_days_total += held_seconds / 86_400.0;
            stats.holding_period_count += 1;
        }
    }

    let new_quantity = current_quantity + signed_quantity;
    position.quantity = new_quantity;
    if new_quantity == Decimal::ZERO {
        position.average_price = None;
        position.opened_at = None;
    } else if !same_decimal_sign(current_quantity, new_quantity) {
        position.average_price = Some(price);
        position.opened_at = Some(timestamp);
    }
}

fn same_decimal_sign(left: Decimal, right: Decimal) -> bool {
    (left >= Decimal::ZERO && right >= Decimal::ZERO)
        || (left <= Decimal::ZERO && right <= Decimal::ZERO)
}

fn normalize_exposure_map(
    source: &BTreeMap<String, f64>,
    observations: usize,
) -> BTreeMap<String, f64> {
    if observations == 0 {
        return BTreeMap::new();
    }
    source
        .iter()
        .map(|(key, value)| (key.clone(), value / observations as f64))
        .collect()
}

fn is_order_marketable_at_price(order: &Order, price: Price) -> bool {
    match order.order_type {
        OrderType::Market | OrderType::MarketToLimit => true,
        OrderType::Limit | OrderType::Iceberg => match (order.side, order.limit_price) {
            (Side::Buy, Some(limit)) => price.value() <= limit.value(),
            (Side::Sell, Some(limit)) => price.value() >= limit.value(),
            _ => false,
        },
        OrderType::Stop => match (order.side, order.stop_price) {
            (Side::Buy, Some(stop)) => price.value() >= stop.value(),
            (Side::Sell, Some(stop)) => price.value() <= stop.value(),
            _ => false,
        },
    }
}

fn order_book_mark(snapshot: &OrderBookSnapshot) -> Option<Price> {
    match (snapshot.bids.first(), snapshot.asks.first()) {
        (Some(bid), Some(ask)) => Price::new(
            (bid.price.value() + ask.price.value()) / Decimal::new(2, 0),
            bid.price.currency(),
        )
        .ok(),
        (Some(bid), None) => Some(bid.price),
        (None, Some(ask)) => Some(ask.price),
        (None, None) => None,
    }
}

fn market_data_event_timestamp(event: &MarketDataEvent) -> DateTime<Utc> {
    match event {
        MarketDataEvent::Trade(trade) => trade.traded_at,
        MarketDataEvent::OrderBook(snapshot) => snapshot.captured_at,
        MarketDataEvent::TradingPhase { event_time, .. } => *event_time,
        MarketDataEvent::ReferenceData(snapshot) => snapshot.as_of,
    }
}

fn equity_returns(points: &[EquityPoint]) -> Vec<f64> {
    points
        .windows(2)
        .filter_map(|window| {
            let previous = money_to_f64(window[0].equity);
            let current = money_to_f64(window[1].equity);
            if previous.abs() > f64::EPSILON {
                Some(current / previous - 1.0)
            } else {
                None
            }
        })
        .collect()
}

fn average_equity(points: &[EquityPoint]) -> Option<f64> {
    if points.is_empty() {
        return None;
    }
    Some(
        points
            .iter()
            .map(|point| money_to_f64(point.equity))
            .sum::<f64>()
            / points.len() as f64,
    )
}

fn total_return(start: f64, end: f64) -> f64 {
    if start.abs() <= f64::EPSILON {
        return 0.0;
    }
    end / start - 1.0
}

fn annualized_return(
    total_return: f64,
    first: Option<&EquityPoint>,
    last: Option<&EquityPoint>,
    annualization_days: u16,
) -> f64 {
    let Some(first) = first else {
        return 0.0;
    };
    let Some(last) = last else {
        return 0.0;
    };
    let elapsed_days = (last.timestamp - first.timestamp).num_days().max(1) as f64;
    let annualization = f64::from(annualization_days) / elapsed_days;
    (1.0 + total_return).max(0.0).powf(annualization) - 1.0
}

fn max_drawdown(points: &[EquityPoint]) -> f64 {
    let mut peak = f64::NEG_INFINITY;
    let mut max_drawdown = 0.0;
    for point in points {
        let equity = money_to_f64(point.equity);
        if equity > peak {
            peak = equity;
        }
        if peak > 0.0 {
            let drawdown = equity / peak - 1.0;
            if drawdown < max_drawdown {
                max_drawdown = drawdown;
            }
        }
    }
    max_drawdown
}

fn annualized_volatility(returns: &[f64], annualization_days: u16) -> f64 {
    sample_std_dev(returns) * f64::from(annualization_days).sqrt()
}

fn sharpe_ratio(returns: &[f64], annualization_days: u16, annual_risk_free_rate: f64) -> f64 {
    if returns.is_empty() {
        return 0.0;
    }
    let daily_risk_free = annual_risk_free_rate / f64::from(annualization_days);
    let excess_returns = returns
        .iter()
        .map(|value| value - daily_risk_free)
        .collect::<Vec<_>>();
    let volatility = sample_std_dev(&excess_returns);
    if volatility <= f64::EPSILON {
        return 0.0;
    }
    mean(&excess_returns) / volatility * f64::from(annualization_days).sqrt()
}

fn sortino_ratio(returns: &[f64], annualization_days: u16, annual_risk_free_rate: f64) -> f64 {
    if returns.is_empty() {
        return 0.0;
    }
    let daily_risk_free = annual_risk_free_rate / f64::from(annualization_days);
    let excess_returns = returns
        .iter()
        .map(|value| value - daily_risk_free)
        .collect::<Vec<_>>();
    let downside = excess_returns
        .iter()
        .copied()
        .filter(|value| *value < 0.0)
        .collect::<Vec<_>>();
    let downside_deviation = sample_std_dev(&downside);
    if downside_deviation <= f64::EPSILON {
        return 0.0;
    }
    mean(&excess_returns) / downside_deviation * f64::from(annualization_days).sqrt()
}

fn sample_std_dev(values: &[f64]) -> f64 {
    if values.len() < 2 {
        return 0.0;
    }
    let average = mean(values);
    let variance = values
        .iter()
        .map(|value| (value - average).powi(2))
        .sum::<f64>()
        / (values.len() - 1) as f64;
    variance.sqrt()
}

fn mean(values: &[f64]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    values.iter().sum::<f64>() / values.len() as f64
}

fn money_to_f64(money: Money) -> f64 {
    decimal_to_f64(money.amount())
}

fn decimal_to_f64(value: Decimal) -> f64 {
    value.to_f64().unwrap_or(0.0)
}

fn bps_rate(bps: Decimal) -> Decimal {
    bps / Decimal::new(BASIS_POINTS_DENOMINATOR, 0)
}

fn decimal_min(left: Decimal, right: Decimal) -> Decimal {
    if left < right {
        left
    } else {
        right
    }
}

#[allow(dead_code)]
fn trading_date_midnight(trading_date: TradingDate) -> DateTime<Utc> {
    Utc.from_utc_datetime(&trading_date.as_naive_date().and_time(NaiveTime::MIN))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, TimeZone};
    use polquant_core::{Currency, Venue};
    use polquant_data::{HistoryRequest, MarketDataProvider, MockDataProvider};
    use polquant_risk::{RiskEngine, RiskLimits};
    use polquant_strategy::{
        BuyAndHoldStrategy, EventVolumeBreakoutConfig, EventVolumeBreakoutStrategy,
        RebalanceSchedule, SectorNeutralRelativeStrengthConfig,
        SectorNeutralRelativeStrengthStrategy, Wig20MomentumConfig, Wig20MomentumStrategy,
    };

    #[tokio::test]
    async fn runs_buy_and_hold_backtest_on_synthetic_polish_daily_bars(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let provider = MockDataProvider::gpw_equities_sample()?;
        let instrument = Instrument::polish_equity(Symbol::new("PQL")?, Venue::GpwMainMarket);
        let start = Utc
            .with_ymd_and_hms(2026, 1, 2, 0, 0, 0)
            .single()
            .ok_or("invalid test timestamp")?;
        let bars = provider
            .historical_bars(HistoryRequest::new(
                instrument,
                start,
                start + Duration::days(5),
            )?)
            .await?;
        let strategy = BuyAndHoldStrategy::with_target_weight(Decimal::new(1, 3));
        let risk = RiskEngine::new(RiskLimits::pln_single_order_limit(Decimal::new(10_000, 0)));
        let oms = PaperOms::new(risk);
        let config = BacktestConfig {
            cost_model: CostModel::zero(),
            slippage_model: SlippageModel::zero(),
            ..BacktestConfig::default()
        };
        let mut engine = BacktestEngine::with_config(strategy, oms, config);

        let report = engine.run_daily_bars(&bars)?;

        assert_eq!(report.bars_processed, 2);
        assert_eq!(report.orders_submitted, 1);
        assert_eq!(report.orders_filled, 1);
        assert_eq!(report.fills[0].filled_at, bars[1].start);
        assert_eq!(engine.oms().orders().len(), 1);
        Ok(())
    }

    #[test]
    fn report_is_serializable_to_json_and_split_by_regime() -> Result<(), Box<dyn std::error::Error>>
    {
        let instrument = Instrument::polish_equity(Symbol::new("PKO")?, Venue::GpwMainMarket);
        let bars = synthetic_bars(&instrument)?;
        let strategy = BuyAndHoldStrategy::new(Quantity::new(Decimal::new(10, 0))?);
        let risk = RiskEngine::new(RiskLimits::pln_single_order_limit(Decimal::new(
            1_000_000, 0,
        )));
        let oms = PaperOms::new(risk);
        let config = BacktestConfig {
            cost_model: CostModel::zero(),
            slippage_model: SlippageModel::zero(),
            sector_by_symbol: BTreeMap::from([("PKO".to_string(), "Financials".to_string())]),
            ..BacktestConfig::default()
        };
        let mut engine = BacktestEngine::with_config(strategy, oms, config);

        let report = engine.run_daily_bars(&bars)?;
        let json = report.to_json_string()?;

        assert!(json.contains("\"strategy_name\""));
        assert!(report.regime(DataRegime::PreWats).is_some());
        assert!(report.regime(DataRegime::WatsRehearsal).is_some());
        assert!(report.regime(DataRegime::PostWats).is_some());
        assert!(report.exposure_by_sector.contains_key("Financials"));
        Ok(())
    }

    #[test]
    fn event_replay_fills_after_strategy_observes_completed_bar(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let instrument = Instrument::polish_equity(Symbol::new("PKO")?, Venue::GpwMainMarket);
        let first_bar = bar(
            instrument.clone(),
            2026,
            1,
            2,
            Decimal::new(100, 0),
            Decimal::new(100, 0),
            DataRegime::PreWats,
        )?;
        let trade = Trade {
            instrument,
            price: Price::pln(Decimal::new(100, 0))?,
            quantity: Quantity::new(Decimal::new(10_000, 0))?,
            timestamp: first_bar.start + Duration::days(1),
            data_regime: DataRegime::PreWats,
        };
        let strategy = BuyAndHoldStrategy::new(Quantity::new(Decimal::new(5, 0))?);
        let risk = RiskEngine::new(RiskLimits::pln_single_order_limit(Decimal::new(
            1_000_000, 0,
        )));
        let oms = PaperOms::new(risk);
        let config = BacktestConfig {
            cost_model: CostModel::zero(),
            slippage_model: SlippageModel::zero(),
            ..BacktestConfig::default()
        };
        let mut engine = BacktestEngine::with_config(strategy, oms, config);

        let report = engine.run_event_replay(&[
            BacktestEvent::Bar(first_bar.clone()),
            BacktestEvent::Trade(trade),
        ])?;

        assert_eq!(report.events_processed, 2);
        assert_eq!(report.orders_filled, 1);
        assert!(report.fills[0].filled_at > first_bar.start);
        Ok(())
    }

    #[test]
    fn compatibility_run_bars_returns_summary() -> Result<(), Box<dyn std::error::Error>> {
        let instrument = Instrument::polish_equity(Symbol::new("PKO")?, Venue::GpwMainMarket);
        let bars = synthetic_bars(&instrument)?;
        let strategy = BuyAndHoldStrategy::new(Quantity::new(Decimal::new(10, 0))?);
        let risk = RiskEngine::new(RiskLimits::pln_single_order_limit(Decimal::new(
            1_000_000, 0,
        )));
        let oms = PaperOms::new(risk);
        let mut engine = BacktestEngine::new(strategy, oms);

        let summary = engine.run_bars(&bars)?;

        assert_eq!(summary.bars_processed, bars.len());
        assert_eq!(summary.orders_submitted, 1);
        assert!(engine.last_report().is_some());
        Ok(())
    }

    #[test]
    fn backtest_runs_wig20_style_momentum_strategy() -> Result<(), Box<dyn std::error::Error>> {
        let bars = sample_strategy_bars(&[("PKO", 2), ("KGH", 4), ("CDR", 3)], 5)?;
        let strategy = Wig20MomentumStrategy::new(Wig20MomentumConfig {
            lookback_3m_bars: 1,
            lookback_12m_bars: 2,
            target_names: 2,
            max_weight_per_name: Decimal::new(5, 2),
            rebalance_schedule: RebalanceSchedule::Daily,
        });
        let mut engine =
            BacktestEngine::with_config(strategy, permissive_oms(), zero_cost_config());

        let report = engine.run_daily_bars(&bars)?;

        assert!(report.orders_submitted > 0);
        assert!(report.orders_filled > 0);
        assert!(!report.strategy_signals.is_empty());
        Ok(())
    }

    #[test]
    fn backtest_runs_sector_neutral_relative_strength_strategy(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let bars = sample_strategy_bars(&[("PKO", 2), ("PEO", 3), ("CDR", 4), ("ALE", 1)], 5)?;
        let strategy =
            SectorNeutralRelativeStrengthStrategy::new(SectorNeutralRelativeStrengthConfig {
                lookback_bars: 1,
                names_per_sector: 1,
                max_weight_per_name: Decimal::new(5, 2),
                max_sector_weight: Decimal::new(10, 2),
                rebalance_schedule: RebalanceSchedule::Daily,
                sector_by_symbol: BTreeMap::from([
                    ("PKO".to_string(), "Financials".to_string()),
                    ("PEO".to_string(), "Financials".to_string()),
                    ("CDR".to_string(), "Consumer Discretionary".to_string()),
                    ("ALE".to_string(), "Consumer Discretionary".to_string()),
                ]),
            });
        let mut engine =
            BacktestEngine::with_config(strategy, permissive_oms(), zero_cost_config());

        let report = engine.run_daily_bars(&bars)?;

        assert!(report.orders_submitted > 0);
        assert!(report.orders_filled > 0);
        assert!(report
            .strategy_signals
            .iter()
            .any(|signal| signal.sector.as_deref() == Some("Financials")));
        Ok(())
    }

    #[test]
    fn backtest_runs_event_volume_breakout_as_watchlist_only(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let instrument = Instrument::polish_equity(Symbol::new("PKO")?, Venue::GpwMainMarket);
        let mut bars = Vec::new();
        for day in 0..3 {
            bars.push(bar_on_offset(
                instrument.clone(),
                day,
                Decimal::new(100, 0),
                Decimal::new(100, 0),
                Decimal::new(100, 0),
            )?);
        }
        bars.push(bar_on_offset(
            instrument,
            3,
            Decimal::new(100, 0),
            Decimal::new(100, 0),
            Decimal::new(1_000, 0),
        )?);
        let strategy = EventVolumeBreakoutStrategy::new(EventVolumeBreakoutConfig {
            rolling_volume_window: 3,
            volume_multiple: Decimal::new(3, 0),
            min_absolute_volume: None,
        });
        let mut engine =
            BacktestEngine::with_config(strategy, permissive_oms(), zero_cost_config());

        let report = engine.run_daily_bars(&bars)?;

        assert_eq!(report.orders_submitted, 0);
        assert_eq!(report.orders_filled, 0);
        assert_eq!(report.strategy_signals.len(), 1);
        Ok(())
    }

    fn synthetic_bars(instrument: &Instrument) -> Result<Vec<Bar>, CoreError> {
        Ok(vec![
            bar(
                instrument.clone(),
                2026,
                1,
                2,
                Decimal::new(100, 0),
                Decimal::new(100, 0),
                DataRegime::PreWats,
            )?,
            bar(
                instrument.clone(),
                2026,
                1,
                5,
                Decimal::new(100, 0),
                Decimal::new(102, 0),
                DataRegime::WatsRehearsal,
            )?,
            bar(
                instrument.clone(),
                2026,
                1,
                6,
                Decimal::new(102, 0),
                Decimal::new(101, 0),
                DataRegime::PostWats,
            )?,
        ])
    }

    fn sample_strategy_bars(symbols: &[(&str, i64)], days: usize) -> Result<Vec<Bar>, CoreError> {
        let mut bars = Vec::new();
        for day in 0..days {
            for (symbol, slope) in symbols {
                let instrument =
                    Instrument::polish_equity(Symbol::new(*symbol)?, Venue::GpwMainMarket);
                let base = Decimal::new(100 + *slope, 0);
                let open = if day == 0 {
                    base
                } else {
                    base + Decimal::from((day as i64 - 1) * *slope)
                };
                let close = base + Decimal::from(day as i64 * *slope);
                bars.push(bar_on_offset(
                    instrument,
                    day,
                    open,
                    close,
                    Decimal::new(100_000, 0),
                )?);
            }
        }
        Ok(bars)
    }

    fn permissive_oms() -> PaperOms {
        PaperOms::new(RiskEngine::new(RiskLimits::pln_single_order_limit(
            Decimal::new(10_000_000, 0),
        )))
    }

    fn zero_cost_config() -> BacktestConfig {
        BacktestConfig {
            cost_model: CostModel::zero(),
            slippage_model: SlippageModel::zero(),
            ..BacktestConfig::default()
        }
    }

    fn bar(
        instrument: Instrument,
        year: i32,
        month: u32,
        day: u32,
        open: Decimal,
        close: Decimal,
        data_regime: DataRegime,
    ) -> Result<Bar, CoreError> {
        let timestamp = Utc
            .with_ymd_and_hms(year, month, day, 8, 0, 0)
            .single()
            .ok_or(CoreError::InvalidTradingDate { year, month, day })?;
        Ok(Bar {
            instrument,
            start: timestamp,
            open: Price::pln(open)?,
            high: Price::pln(open.max(close) + Decimal::new(1, 0))?,
            low: Price::pln(open.min(close) - Decimal::new(1, 0))?,
            close: Price::pln(close)?,
            volume: Quantity::new(Decimal::new(100_000, 0))?,
            data_regime,
        })
    }

    fn bar_on_offset(
        instrument: Instrument,
        day_offset: usize,
        open: Decimal,
        close: Decimal,
        volume: Decimal,
    ) -> Result<Bar, CoreError> {
        let timestamp = Utc.with_ymd_and_hms(2026, 1, 2, 8, 0, 0).single().ok_or(
            CoreError::InvalidTradingDate {
                year: 2026,
                month: 1,
                day: 2,
            },
        )? + Duration::days(day_offset as i64);
        Ok(Bar {
            instrument,
            start: timestamp,
            open: Price::pln(open)?,
            high: Price::pln(open.max(close) + Decimal::new(1, 0))?,
            low: Price::pln(open.min(close) - Decimal::new(1, 0))?,
            close: Price::pln(close)?,
            volume: Quantity::new(volume)?,
            data_regime: DataRegime::PreWats,
        })
    }

    #[test]
    fn cost_model_estimates_bps_and_minimum_fee() {
        let model = CostModel::polish_equity_defaults();
        let cost = model.estimate(Money::new(Decimal::new(100, 0), Currency::Pln));

        assert_eq!(cost.amount(), Decimal::new(1, 0));
    }

    #[test]
    fn fill_model_buckets_by_daily_notional() -> Result<(), Box<dyn std::error::Error>> {
        let instrument = Instrument::polish_equity(Symbol::new("PKO")?, Venue::GpwMainMarket);
        let bar = bar(
            instrument,
            2026,
            1,
            2,
            Decimal::new(100, 0),
            Decimal::new(100, 0),
            DataRegime::PreWats,
        )?;

        assert_eq!(
            FillModel::default().liquidity_bucket_for_bar(&bar),
            LiquidityBucket::High
        );
        Ok(())
    }
}
