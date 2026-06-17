//! Strategy framework and synthetic-data sample strategies.
//!
//! Strategies in this crate emit research signals and desired portfolio
//! targets. They do not route orders directly; risk and OMS layers decide what
//! can actually be traded.

#![forbid(unsafe_code)]

use chrono::{DateTime, Datelike, Utc};
use polquant_core::{Bar, CoreError, DataRegime, Instrument, Quantity, Symbol, TradingDate};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::File;
use std::path::Path;

/// Strategy errors.
#[derive(Debug, thiserror::Error)]
pub enum StrategyError {
    /// Core validation failed while constructing strategy output.
    #[error(transparent)]
    Core(#[from] CoreError),
    /// Config file could not be read.
    #[error("failed to read strategy config `{path}`: {source}")]
    Io {
        /// Config path.
        path: String,
        /// Source IO error.
        source: std::io::Error,
    },
    /// TOML config could not be parsed.
    #[error(transparent)]
    Toml(#[from] toml::de::Error),
    /// Sector CSV could not be read.
    #[error("failed to read sector map CSV `{path}`: {source}")]
    Csv {
        /// CSV path.
        path: String,
        /// Source CSV error.
        source: csv::Error,
    },
    /// Required strategy input was missing.
    #[error("{0}")]
    MissingInput(String),
}

/// Strategy result alias.
pub type StrategyResult<T> = Result<T, StrategyError>;

/// Per-call strategy context. Bars are completed observations for one timestamp.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StrategyContext {
    /// Timestamp for this completed observation batch.
    pub as_of: DateTime<Utc>,
    /// Data regime associated with this batch.
    pub data_regime: DataRegime,
    /// Completed bars available to the strategy for this timestamp.
    pub bars: Vec<Bar>,
}

impl StrategyContext {
    /// Creates a strategy context from completed bars.
    #[must_use]
    pub fn new(as_of: DateTime<Utc>, data_regime: DataRegime, bars: Vec<Bar>) -> Self {
        Self {
            as_of,
            data_regime,
            bars,
        }
    }

    /// Creates a single-bar context.
    #[must_use]
    pub fn from_bar(bar: Bar) -> Self {
        Self {
            as_of: bar.start,
            data_regime: bar.data_regime,
            bars: vec![bar],
        }
    }

    /// Trading date derived from `as_of`.
    #[must_use]
    pub fn trading_date(&self) -> TradingDate {
        TradingDate::new(self.as_of.date_naive())
    }
}

/// Rebalance cadence for target-emitting strategies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RebalanceSchedule {
    /// Rebalance every completed trading day.
    Daily,
    /// Rebalance on the first observed trading day of a new month.
    Monthly,
    /// Never rebalance automatically.
    Never,
}

impl RebalanceSchedule {
    /// Returns true when a target strategy should rebalance at `trading_date`.
    #[must_use]
    pub fn should_rebalance(
        self,
        trading_date: TradingDate,
        last_rebalance_date: Option<TradingDate>,
    ) -> bool {
        match self {
            Self::Daily => Some(trading_date) != last_rebalance_date,
            Self::Monthly => match last_rebalance_date {
                Some(last) => {
                    let current = trading_date.as_naive_date();
                    let previous = last.as_naive_date();
                    current.year() != previous.year() || current.month() != previous.month()
                }
                None => true,
            },
            Self::Never => false,
        }
    }
}

/// Strategy signal type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum StrategySignalKind {
    /// Cross-sectional ranking signal.
    Ranking,
    /// Candidate selected for a target portfolio.
    Selection,
    /// Watchlist-only signal requiring separate review.
    Watchlist,
}

/// Research signal emitted by a strategy.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StrategySignal {
    /// Human-readable strategy name.
    pub strategy_name: String,
    /// Venue-local symbol.
    pub symbol: Symbol,
    /// Instrument when known.
    pub instrument: Option<Instrument>,
    /// Signal kind.
    pub kind: StrategySignalKind,
    /// Deterministic score used by the strategy.
    pub score: Decimal,
    /// Optional rank within the relevant universe.
    pub rank: Option<usize>,
    /// Optional sector for sector-aware strategies.
    pub sector: Option<String>,
    /// Timestamp when the signal was generated.
    pub generated_at: DateTime<Utc>,
    /// Data regime used by the signal inputs.
    pub data_regime: DataRegime,
    /// Short strategy explanation.
    pub reason: String,
}

/// Desired portfolio target emitted by a strategy.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PortfolioTarget {
    /// Human-readable strategy name.
    pub strategy_name: String,
    /// Target instrument.
    pub instrument: Instrument,
    /// Long-only target weight as fraction of equity.
    pub target_weight: Decimal,
    /// Timestamp when the target was generated.
    pub generated_at: DateTime<Utc>,
    /// Data regime used by the target inputs.
    pub data_regime: DataRegime,
    /// Short strategy explanation.
    pub reason: String,
}

/// Output emitted by a strategy.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum StrategyDecision {
    /// Emit a research signal.
    Signal(StrategySignal),
    /// Set one desired portfolio target.
    PortfolioTarget(PortfolioTarget),
}

/// Mutable state shared by sample strategies.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct StrategyState {
    /// Historical completed bars keyed by symbol. Current context is appended
    /// only after outputs are generated.
    pub bars_by_symbol: BTreeMap<String, Vec<Bar>>,
    /// Last rebalance date for target-producing strategies.
    pub last_rebalance_date: Option<TradingDate>,
    /// Latest context timestamp observed by this strategy.
    pub last_observed_at: Option<DateTime<Utc>>,
    /// Signals emitted so far.
    pub emitted_signals: Vec<StrategySignal>,
    /// Portfolio targets emitted so far.
    pub emitted_targets: Vec<PortfolioTarget>,
}

impl StrategyState {
    /// Records a completed context after strategy output generation.
    pub fn observe_context(&mut self, context: &StrategyContext) {
        for bar in &context.bars {
            self.bars_by_symbol
                .entry(bar.instrument.symbol.as_str().to_string())
                .or_default()
                .push(bar.clone());
        }
        self.last_observed_at = Some(context.as_of);
    }

    /// Returns completed history observed before the current context.
    #[must_use]
    pub fn history_for(&self, symbol: &Symbol) -> &[Bar] {
        self.bars_by_symbol
            .get(symbol.as_str())
            .map_or(&[], Vec::as_slice)
    }

    /// Records outputs for deterministic inspection.
    pub fn record_outputs(&mut self, outputs: &[StrategyDecision]) {
        for output in outputs {
            match output {
                StrategyDecision::Signal(signal) => self.emitted_signals.push(signal.clone()),
                StrategyDecision::PortfolioTarget(target) => {
                    self.emitted_targets.push(target.clone());
                }
            }
        }
    }
}

/// Strategy interface over completed market observations.
pub trait Strategy {
    /// Human-readable strategy name.
    fn name(&self) -> &str;

    /// Current strategy state.
    fn state(&self) -> &StrategyState;

    /// Handles a completed batch of bars.
    fn on_bars(&mut self, context: &StrategyContext) -> StrategyResult<Vec<StrategyDecision>>;

    /// Handles a single completed bar.
    fn on_bar(&mut self, bar: &Bar) -> StrategyResult<Vec<StrategyDecision>> {
        self.on_bars(&StrategyContext::from_bar(bar.clone()))
    }
}

/// Minimal target-on-first-bar strategy retained for smoke tests.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuyAndHoldStrategy {
    name: String,
    target_weight: Decimal,
    submitted: bool,
    state: StrategyState,
}

impl BuyAndHoldStrategy {
    /// Creates a sample strategy that targets 100% weight once.
    #[must_use]
    pub fn new(_quantity: Quantity) -> Self {
        Self::with_target_weight(Decimal::ONE)
    }

    /// Creates a sample strategy with an explicit long-only target weight.
    #[must_use]
    pub fn with_target_weight(target_weight: Decimal) -> Self {
        Self {
            name: "buy-and-hold-target".to_string(),
            target_weight,
            submitted: false,
            state: StrategyState::default(),
        }
    }
}

impl Strategy for BuyAndHoldStrategy {
    fn name(&self) -> &str {
        &self.name
    }

    fn state(&self) -> &StrategyState {
        &self.state
    }

    fn on_bars(&mut self, context: &StrategyContext) -> StrategyResult<Vec<StrategyDecision>> {
        let mut outputs = Vec::new();
        if !self.submitted {
            if let Some(bar) = context.bars.first() {
                self.submitted = true;
                outputs.push(StrategyDecision::PortfolioTarget(PortfolioTarget {
                    strategy_name: self.name.clone(),
                    instrument: bar.instrument.clone(),
                    target_weight: self.target_weight,
                    generated_at: context.as_of,
                    data_regime: context.data_regime,
                    reason: "initial long-only target".to_string(),
                }));
            }
        }
        self.state.record_outputs(&outputs);
        self.state.observe_context(context);
        Ok(outputs)
    }
}

/// Config for WIG20-style momentum.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Wig20MomentumConfig {
    /// Short momentum lookback, normally about three trading months.
    pub lookback_3m_bars: usize,
    /// Long momentum lookback, normally about twelve trading months.
    pub lookback_12m_bars: usize,
    /// Maximum number of long names.
    pub target_names: usize,
    /// Maximum target weight per name.
    pub max_weight_per_name: Decimal,
    /// Rebalance cadence.
    pub rebalance_schedule: RebalanceSchedule,
}

impl Wig20MomentumConfig {
    /// Loads config from TOML text.
    pub fn from_toml_str(value: &str) -> StrategyResult<Self> {
        Ok(toml::from_str(value)?)
    }

    /// Loads config from a TOML path.
    pub fn from_toml_path(path: impl AsRef<Path>) -> StrategyResult<Self> {
        load_toml_path(path)
    }
}

impl Default for Wig20MomentumConfig {
    fn default() -> Self {
        Self {
            lookback_3m_bars: 63,
            lookback_12m_bars: 252,
            target_names: 10,
            max_weight_per_name: Decimal::new(10, 2),
            rebalance_schedule: RebalanceSchedule::Monthly,
        }
    }
}

/// WIG20-style long-only momentum sample.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Wig20MomentumStrategy {
    name: String,
    config: Wig20MomentumConfig,
    state: StrategyState,
}

impl Wig20MomentumStrategy {
    /// Creates a momentum strategy from config.
    #[must_use]
    pub fn new(config: Wig20MomentumConfig) -> Self {
        Self {
            name: "wig20-style-momentum".to_string(),
            config,
            state: StrategyState::default(),
        }
    }

    /// Config reference.
    #[must_use]
    pub fn config(&self) -> &Wig20MomentumConfig {
        &self.config
    }
}

impl Strategy for Wig20MomentumStrategy {
    fn name(&self) -> &str {
        &self.name
    }

    fn state(&self) -> &StrategyState {
        &self.state
    }

    fn on_bars(&mut self, context: &StrategyContext) -> StrategyResult<Vec<StrategyDecision>> {
        let trading_date = context.trading_date();
        if !self
            .config
            .rebalance_schedule
            .should_rebalance(trading_date, self.state.last_rebalance_date)
        {
            self.state.observe_context(context);
            return Ok(Vec::new());
        }

        let mut ranked = Vec::new();
        for bar in &context.bars {
            let history = self.state.history_for(&bar.instrument.symbol);
            let Some(short_momentum) = momentum_return(history, self.config.lookback_3m_bars)
            else {
                continue;
            };
            let Some(long_momentum) = momentum_return(history, self.config.lookback_12m_bars)
            else {
                continue;
            };
            let score = (short_momentum + long_momentum) / Decimal::new(2, 0);
            ranked.push(RankedInstrument {
                instrument: bar.instrument.clone(),
                score,
                sector: None,
            });
        }

        ranked.sort_by(compare_ranked);
        let selected = ranked
            .into_iter()
            .take(self.config.target_names)
            .collect::<Vec<_>>();
        let outputs = portfolio_outputs(
            &self.name,
            context,
            selected,
            self.config.max_weight_per_name,
            None,
            "3m/12m momentum rank",
        );
        if !outputs.is_empty() {
            self.state.last_rebalance_date = Some(trading_date);
        }
        self.state.record_outputs(&outputs);
        self.state.observe_context(context);
        Ok(outputs)
    }
}

/// Config for sector-neutral relative strength.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SectorNeutralRelativeStrengthConfig {
    /// Lookback used for within-sector relative strength.
    pub lookback_bars: usize,
    /// Number of names selected per sector.
    pub names_per_sector: usize,
    /// Maximum target weight per name.
    pub max_weight_per_name: Decimal,
    /// Maximum target exposure per sector.
    pub max_sector_weight: Decimal,
    /// Rebalance cadence.
    pub rebalance_schedule: RebalanceSchedule,
    /// Sector labels keyed by symbol.
    pub sector_by_symbol: BTreeMap<String, String>,
}

impl SectorNeutralRelativeStrengthConfig {
    /// Loads config from TOML text.
    pub fn from_toml_str(value: &str) -> StrategyResult<Self> {
        Ok(toml::from_str(value)?)
    }

    /// Loads config from a TOML path.
    pub fn from_toml_path(path: impl AsRef<Path>) -> StrategyResult<Self> {
        load_toml_path(path)
    }

    /// Loads the sector map from `sector_map.csv`.
    pub fn load_sector_map_csv(path: impl AsRef<Path>) -> StrategyResult<BTreeMap<String, String>> {
        load_sector_map_csv(path)
    }

    /// Returns a copy of this config with sectors loaded from CSV.
    pub fn with_sector_map_csv(mut self, path: impl AsRef<Path>) -> StrategyResult<Self> {
        self.sector_by_symbol = load_sector_map_csv(path)?;
        Ok(self)
    }
}

impl Default for SectorNeutralRelativeStrengthConfig {
    fn default() -> Self {
        Self {
            lookback_bars: 63,
            names_per_sector: 1,
            max_weight_per_name: Decimal::new(8, 2),
            max_sector_weight: Decimal::new(20, 2),
            rebalance_schedule: RebalanceSchedule::Monthly,
            sector_by_symbol: BTreeMap::new(),
        }
    }
}

/// Sector-neutral relative-strength sample.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SectorNeutralRelativeStrengthStrategy {
    name: String,
    config: SectorNeutralRelativeStrengthConfig,
    state: StrategyState,
}

impl SectorNeutralRelativeStrengthStrategy {
    /// Creates a sector-neutral strategy from config.
    #[must_use]
    pub fn new(config: SectorNeutralRelativeStrengthConfig) -> Self {
        Self {
            name: "sector-neutral-relative-strength".to_string(),
            config,
            state: StrategyState::default(),
        }
    }

    /// Config reference.
    #[must_use]
    pub fn config(&self) -> &SectorNeutralRelativeStrengthConfig {
        &self.config
    }
}

impl Strategy for SectorNeutralRelativeStrengthStrategy {
    fn name(&self) -> &str {
        &self.name
    }

    fn state(&self) -> &StrategyState {
        &self.state
    }

    fn on_bars(&mut self, context: &StrategyContext) -> StrategyResult<Vec<StrategyDecision>> {
        let trading_date = context.trading_date();
        if !self
            .config
            .rebalance_schedule
            .should_rebalance(trading_date, self.state.last_rebalance_date)
        {
            self.state.observe_context(context);
            return Ok(Vec::new());
        }

        let mut by_sector: BTreeMap<String, Vec<RankedInstrument>> = BTreeMap::new();
        for bar in &context.bars {
            let symbol = bar.instrument.symbol.as_str();
            let sector = self
                .config
                .sector_by_symbol
                .get(symbol)
                .cloned()
                .unwrap_or_else(|| "Unknown".to_string());
            let history = self.state.history_for(&bar.instrument.symbol);
            let Some(score) = momentum_return(history, self.config.lookback_bars) else {
                continue;
            };
            by_sector
                .entry(sector.clone())
                .or_default()
                .push(RankedInstrument {
                    instrument: bar.instrument.clone(),
                    score,
                    sector: Some(sector),
                });
        }

        let sector_count = by_sector.len().max(1);
        let equal_sector_weight = Decimal::ONE / Decimal::from(sector_count as u32);
        let sector_budget = decimal_min(equal_sector_weight, self.config.max_sector_weight);
        let mut outputs = Vec::new();
        for (sector, mut ranked) in by_sector {
            ranked.sort_by(compare_ranked);
            let selected = ranked
                .into_iter()
                .take(self.config.names_per_sector)
                .collect::<Vec<_>>();
            if selected.is_empty() {
                continue;
            }
            let weight = decimal_min(
                self.config.max_weight_per_name,
                sector_budget / Decimal::from(selected.len() as u32),
            );
            outputs.extend(portfolio_outputs(
                &self.name,
                context,
                selected,
                weight,
                Some(&sector),
                "within-sector relative strength rank",
            ));
        }

        if !outputs.is_empty() {
            self.state.last_rebalance_date = Some(trading_date);
        }
        self.state.record_outputs(&outputs);
        self.state.observe_context(context);
        Ok(outputs)
    }
}

/// Config for event-volume breakout watchlist signals.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventVolumeBreakoutConfig {
    /// Prior completed bars used for the rolling average.
    pub rolling_volume_window: usize,
    /// Current volume must be at least this multiple of the prior average.
    pub volume_multiple: Decimal,
    /// Optional minimum absolute volume filter.
    pub min_absolute_volume: Option<Decimal>,
}

impl EventVolumeBreakoutConfig {
    /// Loads config from TOML text.
    pub fn from_toml_str(value: &str) -> StrategyResult<Self> {
        Ok(toml::from_str(value)?)
    }

    /// Loads config from a TOML path.
    pub fn from_toml_path(path: impl AsRef<Path>) -> StrategyResult<Self> {
        load_toml_path(path)
    }
}

impl Default for EventVolumeBreakoutConfig {
    fn default() -> Self {
        Self {
            rolling_volume_window: 20,
            volume_multiple: Decimal::new(3, 0),
            min_absolute_volume: None,
        }
    }
}

/// Event-volume breakout sample that emits watchlist signals only.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EventVolumeBreakoutStrategy {
    name: String,
    config: EventVolumeBreakoutConfig,
    state: StrategyState,
}

impl EventVolumeBreakoutStrategy {
    /// Creates an event-volume breakout strategy from config.
    #[must_use]
    pub fn new(config: EventVolumeBreakoutConfig) -> Self {
        Self {
            name: "event-volume-breakout".to_string(),
            config,
            state: StrategyState::default(),
        }
    }

    /// Config reference.
    #[must_use]
    pub fn config(&self) -> &EventVolumeBreakoutConfig {
        &self.config
    }
}

impl Strategy for EventVolumeBreakoutStrategy {
    fn name(&self) -> &str {
        &self.name
    }

    fn state(&self) -> &StrategyState {
        &self.state
    }

    fn on_bars(&mut self, context: &StrategyContext) -> StrategyResult<Vec<StrategyDecision>> {
        let mut outputs = Vec::new();
        for bar in &context.bars {
            let history = self.state.history_for(&bar.instrument.symbol);
            let Some(average_volume) =
                rolling_average_volume(history, self.config.rolling_volume_window)
            else {
                continue;
            };
            if let Some(minimum) = self.config.min_absolute_volume {
                if bar.volume.units() < minimum {
                    continue;
                }
            }
            if bar.volume.units() >= average_volume * self.config.volume_multiple {
                outputs.push(StrategyDecision::Signal(StrategySignal {
                    strategy_name: self.name.clone(),
                    symbol: bar.instrument.symbol.clone(),
                    instrument: Some(bar.instrument.clone()),
                    kind: StrategySignalKind::Watchlist,
                    score: bar.volume.units() / average_volume,
                    rank: None,
                    sector: None,
                    generated_at: context.as_of,
                    data_regime: context.data_regime,
                    reason: "abnormal completed-bar volume versus prior rolling average"
                        .to_string(),
                }));
            }
        }

        self.state.record_outputs(&outputs);
        self.state.observe_context(context);
        Ok(outputs)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RankedInstrument {
    instrument: Instrument,
    score: Decimal,
    sector: Option<String>,
}

fn portfolio_outputs(
    strategy_name: &str,
    context: &StrategyContext,
    selected: Vec<RankedInstrument>,
    per_name_weight: Decimal,
    forced_sector: Option<&str>,
    reason: &str,
) -> Vec<StrategyDecision> {
    selected
        .into_iter()
        .enumerate()
        .flat_map(|(index, ranked)| {
            let sector = forced_sector
                .map(ToString::to_string)
                .or_else(|| ranked.sector.clone());
            let signal = StrategySignal {
                strategy_name: strategy_name.to_string(),
                symbol: ranked.instrument.symbol.clone(),
                instrument: Some(ranked.instrument.clone()),
                kind: StrategySignalKind::Selection,
                score: ranked.score,
                rank: Some(index + 1),
                sector: sector.clone(),
                generated_at: context.as_of,
                data_regime: context.data_regime,
                reason: reason.to_string(),
            };
            let target = PortfolioTarget {
                strategy_name: strategy_name.to_string(),
                instrument: ranked.instrument,
                target_weight: per_name_weight,
                generated_at: context.as_of,
                data_regime: context.data_regime,
                reason: match sector {
                    Some(value) => format!("{reason}; sector={value}"),
                    None => reason.to_string(),
                },
            };
            vec![
                StrategyDecision::Signal(signal),
                StrategyDecision::PortfolioTarget(target),
            ]
        })
        .collect()
}

fn compare_ranked(left: &RankedInstrument, right: &RankedInstrument) -> std::cmp::Ordering {
    right.score.cmp(&left.score).then_with(|| {
        left.instrument
            .symbol
            .as_str()
            .cmp(right.instrument.symbol.as_str())
    })
}

fn momentum_return(history: &[Bar], lookback_bars: usize) -> Option<Decimal> {
    if lookback_bars == 0 || history.len() <= lookback_bars {
        return None;
    }
    let start = history
        .get(history.len().saturating_sub(lookback_bars + 1))?
        .close
        .value();
    let end = history.last()?.close.value();
    if start <= Decimal::ZERO {
        return None;
    }
    Some(end / start - Decimal::ONE)
}

fn rolling_average_volume(history: &[Bar], window: usize) -> Option<Decimal> {
    if window == 0 || history.len() < window {
        return None;
    }
    let total = history
        .iter()
        .rev()
        .take(window)
        .map(|bar| bar.volume.units())
        .sum::<Decimal>();
    Some(total / Decimal::from(window as u32))
}

fn decimal_min(left: Decimal, right: Decimal) -> Decimal {
    if left < right {
        left
    } else {
        right
    }
}

fn load_toml_path<T>(path: impl AsRef<Path>) -> StrategyResult<T>
where
    T: for<'de> Deserialize<'de>,
{
    let path = path.as_ref();
    let value = std::fs::read_to_string(path).map_err(|source| StrategyError::Io {
        path: path.display().to_string(),
        source,
    })?;
    Ok(toml::from_str(&value)?)
}

#[derive(Debug, Deserialize)]
struct SectorMapCsvRow {
    symbol: String,
    sector: String,
}

fn load_sector_map_csv(path: impl AsRef<Path>) -> StrategyResult<BTreeMap<String, String>> {
    let path = path.as_ref();
    let file = File::open(path).map_err(|source| StrategyError::Io {
        path: path.display().to_string(),
        source,
    })?;
    let mut reader = csv::ReaderBuilder::new()
        .trim(csv::Trim::All)
        .from_reader(file);
    let mut sectors = BTreeMap::new();
    for row in reader.deserialize::<SectorMapCsvRow>() {
        let row = row.map_err(|source| StrategyError::Csv {
            path: path.display().to_string(),
            source,
        })?;
        sectors.insert(row.symbol.to_ascii_uppercase(), row.sector);
    }
    Ok(sectors)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, TimeZone};
    use polquant_core::{DataRegime, Price, Venue};
    use std::path::PathBuf;

    #[test]
    fn buy_and_hold_emits_target_not_order() -> Result<(), Box<dyn std::error::Error>> {
        let bars = bars_for_symbols(&["PQL"], 3)?;
        let mut strategy = BuyAndHoldStrategy::with_target_weight(Decimal::new(50, 2));

        let outputs = strategy.on_bars(&context_for_day(&bars, 0))?;

        assert_eq!(outputs.len(), 1);
        assert!(matches!(outputs[0], StrategyDecision::PortfolioTarget(_)));
        assert!(strategy.on_bars(&context_for_day(&bars, 1))?.is_empty());
        Ok(())
    }

    #[test]
    fn wig20_momentum_is_deterministic_and_uses_prior_history(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let bars = custom_momentum_bars()?;
        let config = Wig20MomentumConfig {
            lookback_3m_bars: 1,
            lookback_12m_bars: 2,
            target_names: 1,
            max_weight_per_name: Decimal::new(25, 2),
            rebalance_schedule: RebalanceSchedule::Daily,
        };
        let mut first = Wig20MomentumStrategy::new(config.clone());
        let mut second = Wig20MomentumStrategy::new(config);
        let mut first_outputs = Vec::new();
        let mut second_outputs = Vec::new();

        for day in 0..4 {
            first_outputs = first.on_bars(&context_for_day(&bars, day))?;
            second_outputs = second.on_bars(&context_for_day(&bars, day))?;
        }

        assert_eq!(first_outputs, second_outputs);
        let selected_symbol = first_outputs.iter().find_map(|output| match output {
            StrategyDecision::PortfolioTarget(target) => Some(target.instrument.symbol.as_str()),
            StrategyDecision::Signal(_) => None,
        });
        assert_eq!(selected_symbol, Some("BBB"));
        Ok(())
    }

    #[test]
    fn sector_neutral_loads_sector_map_csv_and_caps_weights(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let sector_path =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data/sample/sector_map.csv");
        let sector_by_symbol =
            SectorNeutralRelativeStrengthConfig::load_sector_map_csv(sector_path)?;
        let bars = bars_for_symbols(&["PKO", "PEO", "CDR", "ALE"], 4)?;
        let mut strategy =
            SectorNeutralRelativeStrengthStrategy::new(SectorNeutralRelativeStrengthConfig {
                lookback_bars: 1,
                names_per_sector: 1,
                max_weight_per_name: Decimal::new(10, 2),
                max_sector_weight: Decimal::new(25, 2),
                rebalance_schedule: RebalanceSchedule::Daily,
                sector_by_symbol,
            });

        let mut outputs = Vec::new();
        for day in 0..4 {
            outputs = strategy.on_bars(&context_for_day(&bars, day))?;
        }
        let targets = outputs
            .iter()
            .filter_map(|output| match output {
                StrategyDecision::PortfolioTarget(target) => Some(target),
                StrategyDecision::Signal(_) => None,
            })
            .collect::<Vec<_>>();

        assert_eq!(targets.len(), 2);
        assert!(targets
            .iter()
            .all(|target| target.target_weight <= Decimal::new(10, 2)));
        Ok(())
    }

    #[test]
    fn event_volume_breakout_uses_prior_average_only() -> Result<(), Box<dyn std::error::Error>> {
        let instrument = Instrument::polish_equity(Symbol::new("PKO")?, Venue::GpwMainMarket);
        let mut bars = Vec::new();
        for day in 0..3 {
            bars.push(bar(
                instrument.clone(),
                day,
                Decimal::new(100, 0),
                Decimal::new(100, 0),
            )?);
        }
        bars.push(bar(
            instrument,
            3,
            Decimal::new(100, 0),
            Decimal::new(1_000, 0),
        )?);
        let mut strategy = EventVolumeBreakoutStrategy::new(EventVolumeBreakoutConfig {
            rolling_volume_window: 3,
            volume_multiple: Decimal::new(3, 0),
            min_absolute_volume: None,
        });
        let mut outputs = Vec::new();

        for current_bar in bars.iter().take(4) {
            outputs = strategy.on_bars(&StrategyContext::new(
                current_bar.start,
                DataRegime::PreWats,
                vec![current_bar.clone()],
            ))?;
        }

        assert_eq!(outputs.len(), 1);
        assert!(matches!(
            outputs[0],
            StrategyDecision::Signal(StrategySignal {
                kind: StrategySignalKind::Watchlist,
                ..
            })
        ));
        Ok(())
    }

    #[test]
    fn configs_load_from_toml() -> Result<(), Box<dyn std::error::Error>> {
        let momentum = Wig20MomentumConfig::from_toml_str(
            r#"
lookback_3m_bars = 3
lookback_12m_bars = 12
target_names = 5
max_weight_per_name = "0.10"
rebalance_schedule = "Monthly"
"#,
        )?;
        let volume = EventVolumeBreakoutConfig::from_toml_str(
            r#"
rolling_volume_window = 10
volume_multiple = "2.5"
min_absolute_volume = "10000"
"#,
        )?;

        assert_eq!(momentum.target_names, 5);
        assert_eq!(volume.volume_multiple, Decimal::new(25, 1));
        Ok(())
    }

    fn bars_for_symbols(symbols: &[&str], days: usize) -> Result<Vec<Vec<Bar>>, CoreError> {
        let mut by_day = Vec::new();
        for day in 0..days {
            let mut daily = Vec::new();
            for (index, symbol) in symbols.iter().enumerate() {
                let instrument =
                    Instrument::polish_equity(Symbol::new(*symbol)?, Venue::GpwMainMarket);
                let close = Decimal::new(100 + day as i64 + index as i64, 0);
                daily.push(bar(
                    instrument,
                    day,
                    close,
                    Decimal::new(10_000 + index as i64, 0),
                )?);
            }
            by_day.push(daily);
        }
        Ok(by_day)
    }

    fn custom_momentum_bars() -> Result<Vec<Vec<Bar>>, CoreError> {
        let aaa = Instrument::polish_equity(Symbol::new("AAA")?, Venue::GpwMainMarket);
        let bbb = Instrument::polish_equity(Symbol::new("BBB")?, Venue::GpwMainMarket);
        let aaa_prices = [
            Decimal::new(100, 0),
            Decimal::new(101, 0),
            Decimal::new(102, 0),
            Decimal::new(160, 0),
        ];
        let bbb_prices = [
            Decimal::new(100, 0),
            Decimal::new(120, 0),
            Decimal::new(130, 0),
            Decimal::new(131, 0),
        ];
        let mut days = Vec::new();
        for day in 0..4 {
            days.push(vec![
                bar(aaa.clone(), day, aaa_prices[day], Decimal::new(10_000, 0))?,
                bar(bbb.clone(), day, bbb_prices[day], Decimal::new(10_000, 0))?,
            ]);
        }
        Ok(days)
    }

    fn context_for_day(days: &[Vec<Bar>], day: usize) -> StrategyContext {
        StrategyContext::new(days[day][0].start, DataRegime::PreWats, days[day].clone())
    }

    fn bar(
        instrument: Instrument,
        day_offset: usize,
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
            open: Price::pln(close)?,
            high: Price::pln(close + Decimal::ONE)?,
            low: Price::pln(close - Decimal::ONE)?,
            close: Price::pln(close)?,
            volume: Quantity::new(volume)?,
            data_regime: DataRegime::PreWats,
        })
    }
}
