//! Market-data engine over normalized `polquant-core` events.
//!
//! This crate does not parse WATS or vendor protocols. It consumes normalized
//! snapshots, trades, reference-data updates, and explicit incremental book
//! updates, then maintains in-memory market-data state for paper trading,
//! backtests, dashboards, and replay.

#![forbid(unsafe_code)]

use chrono::{DateTime, Utc};
use polquant_core::{
    Bar, DataRegime, Instrument, InstrumentId, InstrumentType,
    MarketDataEvent as CoreMarketDataEvent, MarketSegment, OrderBookLevel, OrderBookSnapshot,
    Price, Quantity, ReferenceDataSnapshot, SessionId, Symbol, TradeEvent, TradingDate,
    TradingPhase, Venue,
};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use tokio::sync::broadcast;
use tracing::debug;

/// Re-export of the normalized core market-data event consumed by this crate.
pub type MarketDataEvent = CoreMarketDataEvent;

/// Market-data layer errors.
#[derive(Debug, thiserror::Error)]
pub enum MarketDataError {
    /// Broadcast channel capacity must be positive.
    #[error("market data bus capacity must be positive")]
    ZeroCapacity,

    /// Depth request must be positive.
    #[error("market data depth must be positive")]
    InvalidDepth,

    /// Incremental update arrived before a book snapshot was available.
    #[error("incremental update for {instrument_id} arrived before an order-book snapshot")]
    IncrementalBeforeSnapshot {
        /// Instrument identifier.
        instrument_id: InstrumentId,
    },

    /// A requested order book is missing.
    #[error("order book for {instrument_id} is not available")]
    MissingOrderBook {
        /// Instrument identifier.
        instrument_id: InstrumentId,
    },

    /// A bar update attempted to mix currencies.
    #[error(
        "bar currency mismatch for {instrument_id}: existing {existing:?}, incoming {incoming:?}"
    )]
    BarCurrencyMismatch {
        /// Instrument identifier.
        instrument_id: InstrumentId,
        /// Existing bar currency.
        existing: polquant_core::Currency,
        /// Incoming trade currency.
        incoming: polquant_core::Currency,
    },

    /// Core validation failed while normalizing derived state.
    #[error(transparent)]
    Core(#[from] polquant_core::CoreError),
}

/// Recovery action suggested when the engine detects a market-data gap.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MarketDataRecoveryAction {
    /// Reload a fresh snapshot before consuming more incrementals.
    SnapshotReload,
    /// Replay from a specific expected sequence.
    ReplayFromSequence {
        /// Sequence number the engine expected next.
        expected_sequence: u64,
        /// Sequence number that arrived.
        received_sequence: u64,
    },
    /// Drop the current session state.
    DropSession,
    /// Stop automated recovery and require a human decision.
    ManualIntervention,
}

/// Market-data sequence gap detected while consuming incrementals.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarketDataGap {
    /// Instrument affected by the gap.
    pub instrument_id: InstrumentId,
    /// Active session when the gap was detected.
    pub session_id: Option<SessionId>,
    /// Expected next sequence.
    pub expected_sequence: u64,
    /// Received sequence.
    pub received_sequence: u64,
    /// Data regime for pre-WATS/rehearsal/post-WATS separation.
    pub data_regime: DataRegime,
}

/// Callback hook used by the engine when sequence gaps are detected.
pub type GapDetectionHook = Box<dyn Fn(&MarketDataGap) -> MarketDataRecoveryAction + Send + Sync>;

/// Side of an order-book update.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BookSide {
    /// Bid side.
    Bid,
    /// Ask side.
    Ask,
}

/// Normalized level update action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OrderBookUpdateAction {
    /// Insert or replace a price level.
    Upsert,
    /// Remove a price level.
    Delete,
}

/// Normalized incremental order-book level update.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrderBookDeltaLevel {
    /// Book side to update.
    pub side: BookSide,
    /// Update action.
    pub action: OrderBookUpdateAction,
    /// Price level.
    pub price: Price,
    /// Quantity for upsert actions.
    pub quantity: Option<Quantity>,
    /// Optional visible order count.
    pub order_count: Option<u32>,
}

/// Normalized incremental order-book update.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrderBookIncrementalUpdate {
    /// Instrument identifier.
    pub instrument_id: InstrumentId,
    /// Venue-local symbol.
    pub symbol: Symbol,
    /// Venue.
    pub venue: Venue,
    /// Optional session identifier.
    pub session_id: Option<SessionId>,
    /// Optional normalized sequence number.
    pub sequence: Option<u64>,
    /// Trading phase at update time.
    pub trading_phase: TradingPhase,
    /// Level updates.
    pub levels: Vec<OrderBookDeltaLevel>,
    /// Event timestamp.
    pub event_time: DateTime<Utc>,
    /// Data regime for pre-WATS/rehearsal/post-WATS separation.
    pub data_regime: DataRegime,
}

/// Best bid and offer for one instrument.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bbo {
    /// Best bid, if present.
    pub bid: Option<OrderBookLevel>,
    /// Best ask, if present.
    pub ask: Option<OrderBookLevel>,
    /// Data regime for the underlying book.
    pub data_regime: DataRegime,
}

/// Bounded depth view for one instrument.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrderBookDepth {
    /// Bid levels from best to worse.
    pub bids: Vec<OrderBookLevel>,
    /// Ask levels from best to worse.
    pub asks: Vec<OrderBookLevel>,
    /// Data regime for the underlying book.
    pub data_regime: DataRegime,
}

/// Per-instrument order-book state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrderBook {
    instrument_id: InstrumentId,
    symbol: Symbol,
    venue: Venue,
    trading_phase: TradingPhase,
    bids: BTreeMap<Decimal, OrderBookLevel>,
    asks: BTreeMap<Decimal, OrderBookLevel>,
    last_sequence: Option<u64>,
    session_id: Option<SessionId>,
    data_regime: DataRegime,
    updated_at: DateTime<Utc>,
}

impl OrderBook {
    /// Builds order-book state from a normalized snapshot.
    #[must_use]
    pub fn from_snapshot(
        snapshot: &OrderBookSnapshot,
        session_id: Option<SessionId>,
        sequence: Option<u64>,
    ) -> Self {
        let mut book = Self {
            instrument_id: snapshot.instrument_id.clone(),
            symbol: snapshot.symbol.clone(),
            venue: snapshot.venue,
            trading_phase: snapshot.trading_phase,
            bids: BTreeMap::new(),
            asks: BTreeMap::new(),
            last_sequence: sequence,
            session_id,
            data_regime: snapshot.data_regime,
            updated_at: snapshot.captured_at,
        };

        for level in &snapshot.bids {
            book.bids.insert(level.price.value(), *level);
        }
        for level in &snapshot.asks {
            book.asks.insert(level.price.value(), *level);
        }

        book
    }

    /// Instrument identifier.
    #[must_use]
    pub fn instrument_id(&self) -> &InstrumentId {
        &self.instrument_id
    }

    /// Last applied sequence number, if sequence-aware input is available.
    #[must_use]
    pub fn last_sequence(&self) -> Option<u64> {
        self.last_sequence
    }

    /// Active session identifier.
    #[must_use]
    pub fn session_id(&self) -> Option<&SessionId> {
        self.session_id.as_ref()
    }

    /// Applies an incremental update after sequence checks have passed.
    pub fn apply_incremental(
        &mut self,
        update: &OrderBookIncrementalUpdate,
    ) -> Result<(), MarketDataError> {
        self.symbol = update.symbol.clone();
        self.venue = update.venue;
        self.trading_phase = update.trading_phase;
        self.session_id = update.session_id.clone();
        self.data_regime = update.data_regime;
        self.updated_at = update.event_time;

        for level in &update.levels {
            self.apply_delta_level(level);
        }

        if let Some(sequence) = update.sequence {
            self.last_sequence = Some(sequence);
        }
        Ok(())
    }

    /// Applies a trading phase update without touching depth.
    pub fn apply_trading_phase(&mut self, phase: TradingPhase, event_time: DateTime<Utc>) {
        self.trading_phase = phase;
        self.updated_at = event_time;
    }

    /// Returns the best bid and offer.
    #[must_use]
    pub fn bbo(&self) -> Bbo {
        Bbo {
            bid: self.bids.iter().next_back().map(|(_price, level)| *level),
            ask: self.asks.iter().next().map(|(_price, level)| *level),
            data_regime: self.data_regime,
        }
    }

    /// Returns a bounded depth view.
    pub fn depth(&self, depth: usize) -> Result<OrderBookDepth, MarketDataError> {
        if depth == 0 {
            return Err(MarketDataError::InvalidDepth);
        }

        Ok(OrderBookDepth {
            bids: self
                .bids
                .iter()
                .rev()
                .take(depth)
                .map(|(_price, level)| *level)
                .collect(),
            asks: self
                .asks
                .iter()
                .take(depth)
                .map(|(_price, level)| *level)
                .collect(),
            data_regime: self.data_regime,
        })
    }

    fn apply_delta_level(&mut self, level: &OrderBookDeltaLevel) {
        let target = match level.side {
            BookSide::Bid => &mut self.bids,
            BookSide::Ask => &mut self.asks,
        };

        match level.action {
            OrderBookUpdateAction::Upsert => {
                if let Some(quantity) = level.quantity {
                    target.insert(
                        level.price.value(),
                        OrderBookLevel {
                            price: level.price,
                            quantity,
                            order_count: level.order_count,
                        },
                    );
                }
            }
            OrderBookUpdateAction::Delete => {
                target.remove(&level.price.value());
            }
        }
    }
}

/// Aggregates OHLCV bars from trade events.
#[derive(Debug, Clone, Default)]
pub struct BarAggregator {
    bars: HashMap<(InstrumentId, TradingDate), Bar>,
}

impl BarAggregator {
    /// Creates an empty bar aggregator.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Clears all aggregated bars.
    pub fn reset(&mut self) {
        self.bars.clear();
    }

    /// Applies a trade and returns the updated bar.
    pub fn apply_trade(&mut self, trade: &TradeEvent) -> Result<Bar, MarketDataError> {
        let key = (trade.instrument_id.clone(), trade.trading_date);
        if let Some(existing) = self.bars.get_mut(&key) {
            if existing.close.currency() != trade.price.currency() {
                return Err(MarketDataError::BarCurrencyMismatch {
                    instrument_id: trade.instrument_id.clone(),
                    existing: existing.close.currency(),
                    incoming: trade.price.currency(),
                });
            }

            if trade.price.value() > existing.high.value() {
                existing.high = trade.price;
            }
            if trade.price.value() < existing.low.value() {
                existing.low = trade.price;
            }
            existing.close = trade.price;
            existing.volume = Quantity::new(existing.volume.units() + trade.quantity.units())?;
            existing.data_regime = trade.data_regime;
            return Ok(existing.clone());
        }

        let bar = Bar {
            instrument: instrument_from_trade(trade),
            start: trading_date_to_utc_start(trade.trading_date),
            open: trade.price,
            high: trade.price,
            low: trade.price,
            close: trade.price,
            volume: trade.quantity,
            data_regime: trade.data_regime,
        };
        self.bars.insert(key, bar.clone());
        Ok(bar)
    }

    /// Returns a bar for an instrument and trading date.
    #[must_use]
    pub fn bar(&self, instrument_id: &InstrumentId, trading_date: TradingDate) -> Option<&Bar> {
        self.bars.get(&(instrument_id.clone(), trading_date))
    }

    /// Returns all aggregated bars.
    #[must_use]
    pub fn bars(&self) -> Vec<Bar> {
        self.bars.values().cloned().collect()
    }
}

/// Effect returned by the market-data engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarketDataEffect {
    /// Event was applied without derived output.
    Applied,
    /// A trade updated an OHLCV bar.
    BarUpdated(Bar),
    /// State was reset.
    StateReset {
        /// Reset reason.
        reason: MarketDataResetReason,
    },
    /// A gap was detected and a recovery action was suggested.
    GapDetected {
        /// Gap details.
        gap: MarketDataGap,
        /// Suggested recovery action.
        action: MarketDataRecoveryAction,
    },
}

/// Reason market-data state was reset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarketDataResetReason {
    /// A new session identifier was observed.
    NewSession {
        /// New session.
        session_id: SessionId,
    },
    /// Reference data version changed.
    ReferenceDataVersion {
        /// New reference data snapshot identifier.
        snapshot_id: String,
    },
    /// Data regime changed.
    DataRegime {
        /// New data regime.
        data_regime: DataRegime,
    },
}

/// Market-data engine with per-instrument book state and bar aggregation.
pub struct MarketDataEngine {
    order_books: HashMap<InstrumentId, OrderBook>,
    bar_aggregator: BarAggregator,
    current_session_id: Option<SessionId>,
    reference_data_version: Option<String>,
    data_regime: Option<DataRegime>,
    gaps: Vec<MarketDataGap>,
    gap_hook: Option<GapDetectionHook>,
}

impl Default for MarketDataEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl MarketDataEngine {
    /// Creates an empty engine.
    #[must_use]
    pub fn new() -> Self {
        Self {
            order_books: HashMap::new(),
            bar_aggregator: BarAggregator::new(),
            current_session_id: None,
            reference_data_version: None,
            data_regime: None,
            gaps: Vec::new(),
            gap_hook: None,
        }
    }

    /// Adds a gap detection hook.
    #[must_use]
    pub fn with_gap_hook(mut self, hook: GapDetectionHook) -> Self {
        self.gap_hook = Some(hook);
        self
    }

    /// Active session id.
    #[must_use]
    pub fn current_session_id(&self) -> Option<&SessionId> {
        self.current_session_id.as_ref()
    }

    /// Active reference data version.
    #[must_use]
    pub fn reference_data_version(&self) -> Option<&str> {
        self.reference_data_version.as_deref()
    }

    /// Active data regime.
    #[must_use]
    pub fn data_regime(&self) -> Option<DataRegime> {
        self.data_regime
    }

    /// Recorded gap history.
    #[must_use]
    pub fn gaps(&self) -> &[MarketDataGap] {
        &self.gaps
    }

    /// Returns an order book by instrument.
    #[must_use]
    pub fn order_book(&self, instrument_id: &InstrumentId) -> Option<&OrderBook> {
        self.order_books.get(instrument_id)
    }

    /// Returns aggregated bars.
    #[must_use]
    pub fn bars(&self) -> Vec<Bar> {
        self.bar_aggregator.bars()
    }

    /// Explicitly starts a session. If the session changes, state is reset.
    pub fn start_session(
        &mut self,
        session_id: SessionId,
        data_regime: DataRegime,
    ) -> MarketDataEffect {
        if self.current_session_id.as_ref() == Some(&session_id) {
            self.data_regime = Some(data_regime);
            return MarketDataEffect::Applied;
        }

        self.reset_state();
        self.current_session_id = Some(session_id.clone());
        self.data_regime = Some(data_regime);
        MarketDataEffect::StateReset {
            reason: MarketDataResetReason::NewSession { session_id },
        }
    }

    /// Applies a normalized core event.
    pub fn apply_event(
        &mut self,
        event: &MarketDataEvent,
    ) -> Result<MarketDataEffect, MarketDataError> {
        let regime_effect = self.ensure_data_regime(event.data_regime());
        match event {
            MarketDataEvent::Trade(trade) => {
                let _session_effect =
                    self.ensure_session(trade.session_id.clone(), trade.data_regime);
                Ok(MarketDataEffect::BarUpdated(self.handle_trade(trade)?))
            }
            MarketDataEvent::OrderBook(snapshot) => {
                self.apply_snapshot(snapshot, self.current_session_id.clone(), None)?;
                Ok(regime_effect.unwrap_or(MarketDataEffect::Applied))
            }
            MarketDataEvent::TradingPhase {
                instrument_id,
                phase,
                event_time,
                ..
            } => {
                if let Some(book) = self.order_books.get_mut(instrument_id) {
                    book.apply_trading_phase(*phase, *event_time);
                }
                Ok(regime_effect.unwrap_or(MarketDataEffect::Applied))
            }
            MarketDataEvent::ReferenceData(snapshot) => Ok(self.apply_reference_data(snapshot)),
        }
    }

    /// Applies a normalized order-book snapshot.
    pub fn apply_snapshot(
        &mut self,
        snapshot: &OrderBookSnapshot,
        session_id: Option<SessionId>,
        sequence: Option<u64>,
    ) -> Result<MarketDataEffect, MarketDataError> {
        if let Some(effect) = self.ensure_session(session_id.clone(), snapshot.data_regime) {
            if !matches!(effect, MarketDataEffect::Applied) {
                self.current_session_id = session_id.clone();
            }
        }
        let regime_effect = self.ensure_data_regime(snapshot.data_regime);
        let book = OrderBook::from_snapshot(snapshot, session_id, sequence);
        self.order_books
            .insert(snapshot.instrument_id.clone(), book);
        Ok(regime_effect.unwrap_or(MarketDataEffect::Applied))
    }

    /// Applies a normalized incremental order-book update.
    pub fn apply_incremental_update(
        &mut self,
        update: OrderBookIncrementalUpdate,
    ) -> Result<MarketDataEffect, MarketDataError> {
        if let Some(effect) = self.ensure_session(update.session_id.clone(), update.data_regime) {
            if !matches!(effect, MarketDataEffect::Applied) {
                return Ok(effect);
            }
        }
        if let Some(effect) = self.ensure_data_regime(update.data_regime) {
            return Ok(effect);
        }

        let book = self
            .order_books
            .get_mut(&update.instrument_id)
            .ok_or_else(|| MarketDataError::IncrementalBeforeSnapshot {
                instrument_id: update.instrument_id.clone(),
            })?;

        if let (Some(last), Some(received)) = (book.last_sequence(), update.sequence) {
            let expected = last + 1;
            if received != expected {
                let gap = MarketDataGap {
                    instrument_id: update.instrument_id.clone(),
                    session_id: update.session_id.clone(),
                    expected_sequence: expected,
                    received_sequence: received,
                    data_regime: update.data_regime,
                };
                let action = self.recovery_action_for_gap(&gap);
                self.gaps.push(gap.clone());
                return Ok(MarketDataEffect::GapDetected { gap, action });
            }
        }

        book.apply_incremental(&update)?;
        Ok(MarketDataEffect::Applied)
    }

    /// Handles a trade event and updates OHLCV state.
    pub fn handle_trade(&mut self, trade: &TradeEvent) -> Result<Bar, MarketDataError> {
        self.bar_aggregator.apply_trade(trade)
    }

    /// Returns the BBO for an instrument.
    pub fn bbo(&self, instrument_id: &InstrumentId) -> Result<Bbo, MarketDataError> {
        self.order_books
            .get(instrument_id)
            .map(OrderBook::bbo)
            .ok_or_else(|| MarketDataError::MissingOrderBook {
                instrument_id: instrument_id.clone(),
            })
    }

    /// Returns depth N for an instrument.
    pub fn depth(
        &self,
        instrument_id: &InstrumentId,
        depth: usize,
    ) -> Result<OrderBookDepth, MarketDataError> {
        self.order_books
            .get(instrument_id)
            .ok_or_else(|| MarketDataError::MissingOrderBook {
                instrument_id: instrument_id.clone(),
            })?
            .depth(depth)
    }

    /// Applies a reference data version and resets state when it changes.
    pub fn apply_reference_data(&mut self, snapshot: &ReferenceDataSnapshot) -> MarketDataEffect {
        if self.reference_data_version.as_deref() == Some(snapshot.snapshot_id.as_str()) {
            self.data_regime = Some(snapshot.data_regime);
            return MarketDataEffect::Applied;
        }

        self.reset_state();
        self.reference_data_version = Some(snapshot.snapshot_id.clone());
        self.data_regime = Some(snapshot.data_regime);
        MarketDataEffect::StateReset {
            reason: MarketDataResetReason::ReferenceDataVersion {
                snapshot_id: snapshot.snapshot_id.clone(),
            },
        }
    }

    fn reset_state(&mut self) {
        self.order_books.clear();
        self.bar_aggregator.reset();
    }

    fn ensure_session(
        &mut self,
        session_id: Option<SessionId>,
        data_regime: DataRegime,
    ) -> Option<MarketDataEffect> {
        let session_id = session_id?;
        Some(self.start_session(session_id, data_regime))
    }

    fn ensure_data_regime(&mut self, data_regime: DataRegime) -> Option<MarketDataEffect> {
        if self.data_regime == Some(data_regime) {
            return None;
        }
        if self.data_regime.is_none() {
            self.data_regime = Some(data_regime);
            return None;
        }

        self.reset_state();
        self.data_regime = Some(data_regime);
        Some(MarketDataEffect::StateReset {
            reason: MarketDataResetReason::DataRegime { data_regime },
        })
    }

    fn recovery_action_for_gap(&self, gap: &MarketDataGap) -> MarketDataRecoveryAction {
        self.gap_hook
            .as_ref()
            .map_or(MarketDataRecoveryAction::SnapshotReload, |hook| hook(gap))
    }
}

/// Replayable market-data log event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MarketDataLogEvent {
    /// Explicit session start or restart.
    SessionStarted {
        /// Session identifier.
        session_id: SessionId,
        /// Session data regime.
        data_regime: DataRegime,
    },
    /// Core normalized event.
    Core(MarketDataEvent),
    /// Snapshot with optional session and sequence metadata.
    Snapshot {
        /// Snapshot event.
        snapshot: OrderBookSnapshot,
        /// Optional session identifier.
        session_id: Option<SessionId>,
        /// Optional snapshot sequence.
        sequence: Option<u64>,
    },
    /// Normalized incremental update.
    Incremental(OrderBookIncrementalUpdate),
}

/// Replay runner for deterministic market-data event logs.
#[derive(Debug, Clone, Default)]
pub struct MarketDataReplay {
    events: Vec<MarketDataLogEvent>,
}

impl MarketDataReplay {
    /// Creates a replay from an event log.
    #[must_use]
    pub fn new(events: Vec<MarketDataLogEvent>) -> Self {
        Self { events }
    }

    /// Event log.
    #[must_use]
    pub fn events(&self) -> &[MarketDataLogEvent] {
        &self.events
    }

    /// Replays all events into an engine.
    pub fn replay(
        &self,
        engine: &mut MarketDataEngine,
    ) -> Result<Vec<MarketDataEffect>, MarketDataError> {
        let mut effects = Vec::with_capacity(self.events.len());
        for event in &self.events {
            let effect = match event {
                MarketDataLogEvent::SessionStarted {
                    session_id,
                    data_regime,
                } => engine.start_session(session_id.clone(), *data_regime),
                MarketDataLogEvent::Core(event) => engine.apply_event(event)?,
                MarketDataLogEvent::Snapshot {
                    snapshot,
                    session_id,
                    sequence,
                } => engine.apply_snapshot(snapshot, session_id.clone(), *sequence)?,
                MarketDataLogEvent::Incremental(update) => {
                    engine.apply_incremental_update(update.clone())?
                }
            };
            effects.push(effect);
        }
        Ok(effects)
    }
}

/// In-process market-data bus for normalized core events.
#[derive(Debug, Clone)]
pub struct InMemoryMarketDataBus {
    sender: broadcast::Sender<MarketDataEvent>,
}

impl InMemoryMarketDataBus {
    /// Creates a bus with bounded broadcast capacity.
    pub fn new(capacity: usize) -> Result<Self, MarketDataError> {
        if capacity == 0 {
            return Err(MarketDataError::ZeroCapacity);
        }
        let (sender, _receiver) = broadcast::channel(capacity);
        Ok(Self { sender })
    }

    /// Subscribes to market-data events.
    #[must_use]
    pub fn subscribe(&self) -> broadcast::Receiver<MarketDataEvent> {
        self.sender.subscribe()
    }

    /// Publishes an event and returns the number of active receivers.
    #[must_use]
    pub fn publish(&self, event: MarketDataEvent) -> usize {
        match self.sender.send(event) {
            Ok(receivers) => receivers,
            Err(error) => {
                debug!(?error, "dropping market-data event without subscribers");
                0
            }
        }
    }
}

fn instrument_from_trade(trade: &TradeEvent) -> Instrument {
    Instrument {
        id: trade.instrument_id.clone(),
        symbol: trade.symbol.clone(),
        isin: None,
        mic: trade.venue.default_mic(),
        venue: trade.venue,
        segment: market_segment_for_venue(trade.venue),
        instrument_type: InstrumentType::Unknown,
        currency: trade.price.currency(),
        name: None,
        min_order_quantity: None,
        price_tick: None,
    }
}

fn market_segment_for_venue(venue: Venue) -> MarketSegment {
    match venue {
        Venue::GPWMain => MarketSegment::MainMarket,
        Venue::NewConnect => MarketSegment::NewConnect,
        Venue::Catalyst => MarketSegment::Catalyst,
        Venue::BondSpot => MarketSegment::BondSpot,
        Venue::Unknown => MarketSegment::Unknown,
    }
}

fn trading_date_to_utc_start(trading_date: TradingDate) -> DateTime<Utc> {
    let naive = trading_date
        .as_naive_date()
        .and_hms_opt(0, 0, 0)
        .unwrap_or_else(|| trading_date.as_naive_date().and_time(Default::default()));
    DateTime::from_naive_utc_and_offset(naive, Utc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{TimeZone, Utc};
    use polquant_core::{LiquidityFlag, Side, TradeId};
    use rust_decimal::Decimal;

    #[tokio::test]
    async fn broadcasts_core_market_data_events() -> Result<(), Box<dyn std::error::Error>> {
        let bus = InMemoryMarketDataBus::new(8)?;
        let mut receiver = bus.subscribe();
        let event = MarketDataEvent::TradingPhase {
            instrument_id: instrument_id()?,
            symbol: Symbol::new("PKO")?,
            phase: TradingPhase::Continuous,
            event_time: ts(8, 0, 0)?,
            data_regime: DataRegime::PreWats,
        };

        assert_eq!(bus.publish(event), 1);
        let received = receiver.recv().await?;
        assert!(matches!(received, MarketDataEvent::TradingPhase { .. }));
        Ok(())
    }

    #[test]
    fn applies_snapshot_then_incremental_update() -> Result<(), Box<dyn std::error::Error>> {
        let mut engine = MarketDataEngine::new();
        let session_id = SessionId::new("session-a")?;
        engine.apply_snapshot(&snapshot()?, Some(session_id.clone()), Some(10))?;

        let update = OrderBookIncrementalUpdate {
            instrument_id: instrument_id()?,
            symbol: Symbol::new("PKO")?,
            venue: Venue::GPWMain,
            session_id: Some(session_id),
            sequence: Some(11),
            trading_phase: TradingPhase::Continuous,
            levels: vec![
                OrderBookDeltaLevel {
                    side: BookSide::Bid,
                    action: OrderBookUpdateAction::Upsert,
                    price: price("100.20")?,
                    quantity: Some(quantity("120")?),
                    order_count: Some(3),
                },
                OrderBookDeltaLevel {
                    side: BookSide::Ask,
                    action: OrderBookUpdateAction::Delete,
                    price: price("101.00")?,
                    quantity: None,
                    order_count: None,
                },
            ],
            event_time: ts(8, 1, 0)?,
            data_regime: DataRegime::PreWats,
        };

        assert_eq!(
            engine.apply_incremental_update(update)?,
            MarketDataEffect::Applied
        );

        let depth = engine.depth(&instrument_id()?, 2)?;
        assert_eq!(depth.bids[0].price.value(), decimal("100.20")?);
        assert_eq!(depth.asks[0].price.value(), decimal("101.50")?);
        assert_eq!(
            engine
                .order_book(&instrument_id()?)
                .and_then(OrderBook::last_sequence),
            Some(11)
        );
        Ok(())
    }

    #[test]
    fn calculates_bbo_from_book_state() -> Result<(), Box<dyn std::error::Error>> {
        let mut engine = MarketDataEngine::new();
        engine.apply_snapshot(&snapshot()?, None, None)?;

        let bbo = engine.bbo(&instrument_id()?)?;

        assert_eq!(
            bbo.bid.map(|level| level.price.value()),
            Some(decimal("100.00")?)
        );
        assert_eq!(
            bbo.ask.map(|level| level.price.value()),
            Some(decimal("101.00")?)
        );
        assert_eq!(bbo.data_regime, DataRegime::PreWats);
        Ok(())
    }

    #[test]
    fn resets_state_on_new_session() -> Result<(), Box<dyn std::error::Error>> {
        let mut engine = MarketDataEngine::new();
        let first_session = SessionId::new("session-a")?;
        let second_session = SessionId::new("session-b")?;
        engine.apply_snapshot(&snapshot()?, Some(first_session), Some(1))?;
        assert!(engine.order_book(&instrument_id()?).is_some());

        let effect = engine.start_session(second_session.clone(), DataRegime::PreWats);

        assert_eq!(
            effect,
            MarketDataEffect::StateReset {
                reason: MarketDataResetReason::NewSession {
                    session_id: second_session
                }
            }
        );
        assert!(engine.order_book(&instrument_id()?).is_none());
        Ok(())
    }

    #[test]
    fn aggregates_ohlcv_from_trade_events() -> Result<(), Box<dyn std::error::Error>> {
        let mut aggregator = BarAggregator::new();
        let trade_a = trade("t1", "100.00", "10", 8, 0, 0)?;
        let trade_b = trade("t2", "102.50", "5", 8, 1, 0)?;
        let trade_c = trade("t3", "99.50", "2", 8, 2, 0)?;

        aggregator.apply_trade(&trade_a)?;
        aggregator.apply_trade(&trade_b)?;
        let bar = aggregator.apply_trade(&trade_c)?;

        assert_eq!(bar.open.value(), decimal("100.00")?);
        assert_eq!(bar.high.value(), decimal("102.50")?);
        assert_eq!(bar.low.value(), decimal("99.50")?);
        assert_eq!(bar.close.value(), decimal("99.50")?);
        assert_eq!(bar.volume.units(), decimal("17")?);
        assert_eq!(bar.data_regime, DataRegime::PreWats);
        Ok(())
    }

    #[test]
    fn detects_sequence_gap_with_recovery_action() -> Result<(), Box<dyn std::error::Error>> {
        let mut engine = MarketDataEngine::new();
        let session_id = SessionId::new("session-a")?;
        engine.apply_snapshot(&snapshot()?, Some(session_id.clone()), Some(10))?;
        let update = OrderBookIncrementalUpdate {
            instrument_id: instrument_id()?,
            symbol: Symbol::new("PKO")?,
            venue: Venue::GPWMain,
            session_id: Some(session_id),
            sequence: Some(12),
            trading_phase: TradingPhase::Continuous,
            levels: Vec::new(),
            event_time: ts(8, 1, 0)?,
            data_regime: DataRegime::PreWats,
        };

        let effect = engine.apply_incremental_update(update)?;

        assert!(matches!(
            effect,
            MarketDataEffect::GapDetected {
                action: MarketDataRecoveryAction::SnapshotReload,
                ..
            }
        ));
        assert_eq!(engine.gaps().len(), 1);
        Ok(())
    }

    fn snapshot() -> Result<OrderBookSnapshot, Box<dyn std::error::Error>> {
        Ok(OrderBookSnapshot {
            instrument_id: instrument_id()?,
            symbol: Symbol::new("PKO")?,
            venue: Venue::GPWMain,
            trading_phase: TradingPhase::Continuous,
            bids: vec![level("99.50", "80", 2)?, level("100.00", "100", 4)?],
            asks: vec![level("101.50", "90", 2)?, level("101.00", "110", 5)?],
            captured_at: ts(8, 0, 0)?,
            data_regime: DataRegime::PreWats,
        })
    }

    fn trade(
        id: &str,
        px: &str,
        qty: &str,
        hour: u32,
        minute: u32,
        second: u32,
    ) -> Result<TradeEvent, Box<dyn std::error::Error>> {
        Ok(TradeEvent {
            trade_id: TradeId::new(id)?,
            instrument_id: instrument_id()?,
            symbol: Symbol::new("PKO")?,
            venue: Venue::GPWMain,
            session_id: Some(SessionId::new("session-a")?),
            trading_date: trading_date()?,
            traded_at: ts(hour, minute, second)?,
            price: price(px)?,
            quantity: quantity(qty)?,
            aggressor_side: Some(Side::Buy),
            liquidity_flag: LiquidityFlag::Removed,
            data_regime: DataRegime::PreWats,
        })
    }

    fn level(
        px: &str,
        qty: &str,
        order_count: u32,
    ) -> Result<OrderBookLevel, Box<dyn std::error::Error>> {
        Ok(OrderBookLevel {
            price: price(px)?,
            quantity: quantity(qty)?,
            order_count: Some(order_count),
        })
    }

    fn instrument_id() -> Result<InstrumentId, Box<dyn std::error::Error>> {
        Ok(InstrumentId::new("SYN-GPW-PKO")?)
    }

    fn trading_date() -> Result<TradingDate, Box<dyn std::error::Error>> {
        Ok(TradingDate::from_ymd(2026, 1, 2)?)
    }

    fn ts(
        hour: u32,
        minute: u32,
        second: u32,
    ) -> Result<DateTime<Utc>, Box<dyn std::error::Error>> {
        Utc.with_ymd_and_hms(2026, 1, 2, hour, minute, second)
            .single()
            .ok_or_else(|| "invalid test timestamp".into())
    }

    fn price(value: &str) -> Result<Price, Box<dyn std::error::Error>> {
        Ok(Price::pln(decimal(value)?)?)
    }

    fn quantity(value: &str) -> Result<Quantity, Box<dyn std::error::Error>> {
        Ok(Quantity::new(decimal(value)?)?)
    }

    fn decimal(value: &str) -> Result<Decimal, Box<dyn std::error::Error>> {
        Ok(value.parse()?)
    }
}
