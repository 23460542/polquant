//! Normalized mock market-data messages for the WATS adapter boundary.

use crate::{WatsMessageEnvelope, WatsSequenceNumber};
use polquant_core::{
    DataRegime, InstrumentId, MarketDataEvent, OrderBookSnapshot, ReferenceDataSnapshot, SessionId,
    Symbol, TradeEvent, TradingPhase,
};
use polquant_md::{
    MarketDataEffect, MarketDataEngine, MarketDataError, OrderBookIncrementalUpdate,
};
use serde::{Deserialize, Serialize};

/// Market-data output produced by a WATS adapter after normalization.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum WatsMarketDataMessage {
    /// Session lifecycle event.
    Session {
        /// Safe envelope metadata.
        envelope: WatsMessageEnvelope,
        /// Session event.
        event: crate::WatsSessionEvent,
    },
    /// Reference-data snapshot.
    ReferenceData {
        /// Safe envelope metadata.
        envelope: WatsMessageEnvelope,
        /// Normalized reference data.
        snapshot: ReferenceDataSnapshot,
    },
    /// Order-book snapshot used to seed book state.
    Snapshot {
        /// Safe envelope metadata.
        envelope: WatsMessageEnvelope,
        /// Snapshot sequence.
        sequence: Option<WatsSequenceNumber>,
        /// Normalized snapshot.
        snapshot: OrderBookSnapshot,
    },
    /// Top-of-book snapshot.
    Bbo {
        /// Safe envelope metadata.
        envelope: WatsMessageEnvelope,
        /// Normalized snapshot carrying top bid/ask.
        snapshot: OrderBookSnapshot,
    },
    /// Full-depth snapshot.
    FullDepth {
        /// Safe envelope metadata.
        envelope: WatsMessageEnvelope,
        /// Normalized full-depth snapshot.
        snapshot: OrderBookSnapshot,
    },
    /// Incremental order-book update.
    Incremental {
        /// Safe envelope metadata.
        envelope: WatsMessageEnvelope,
        /// Normalized incremental update.
        update: OrderBookIncrementalUpdate,
    },
    /// Trade print.
    Trade {
        /// Safe envelope metadata.
        envelope: WatsMessageEnvelope,
        /// Normalized trade.
        trade: TradeEvent,
    },
    /// Halt phase update.
    Halt {
        /// Safe envelope metadata.
        envelope: WatsMessageEnvelope,
        /// Instrument identifier.
        instrument_id: InstrumentId,
        /// Venue-local symbol.
        symbol: Symbol,
    },
    /// Resume phase update.
    Resume {
        /// Safe envelope metadata.
        envelope: WatsMessageEnvelope,
        /// Instrument identifier.
        instrument_id: InstrumentId,
        /// Venue-local symbol.
        symbol: Symbol,
    },
}

impl WatsMarketDataMessage {
    /// Converts the mock WATS message into a normalized core event when possible.
    #[must_use]
    pub fn to_core_event(&self) -> Option<MarketDataEvent> {
        match self {
            Self::ReferenceData { snapshot, .. } => {
                Some(MarketDataEvent::ReferenceData(snapshot.clone()))
            }
            Self::Snapshot { snapshot, .. }
            | Self::Bbo { snapshot, .. }
            | Self::FullDepth { snapshot, .. } => {
                Some(MarketDataEvent::OrderBook(snapshot.clone()))
            }
            Self::Trade { trade, .. } => Some(MarketDataEvent::Trade(trade.clone())),
            Self::Halt {
                envelope,
                instrument_id,
                symbol,
            } => Some(MarketDataEvent::TradingPhase {
                instrument_id: instrument_id.clone(),
                symbol: symbol.clone(),
                phase: TradingPhase::Halted,
                event_time: envelope.received_at,
                data_regime: envelope.data_regime,
            }),
            Self::Resume {
                envelope,
                instrument_id,
                symbol,
            } => Some(MarketDataEvent::TradingPhase {
                instrument_id: instrument_id.clone(),
                symbol: symbol.clone(),
                phase: TradingPhase::Continuous,
                event_time: envelope.received_at,
                data_regime: envelope.data_regime,
            }),
            Self::Session { .. } | Self::Incremental { .. } => None,
        }
    }

    /// Returns the normalized incremental update, if this message carries one.
    #[must_use]
    pub fn to_incremental_update(&self) -> Option<OrderBookIncrementalUpdate> {
        match self {
            Self::Incremental { update, .. } => Some(update.clone()),
            _ => None,
        }
    }

    /// Returns the data regime associated with the message.
    #[must_use]
    pub fn data_regime(&self) -> DataRegime {
        self.envelope().data_regime
    }

    /// Returns the session identifier associated with the message.
    #[must_use]
    pub fn session_id(&self) -> Option<&SessionId> {
        self.envelope().session_id.as_ref()
    }

    /// Applies this message to a `polquant-md` engine.
    pub fn apply_to_engine(
        &self,
        engine: &mut MarketDataEngine,
    ) -> Result<MarketDataEffect, MarketDataError> {
        match self {
            Self::Session { envelope, .. } => match &envelope.session_id {
                Some(session_id) => {
                    Ok(engine.start_session(session_id.clone(), envelope.data_regime))
                }
                None => Ok(MarketDataEffect::Applied),
            },
            Self::Snapshot {
                envelope,
                sequence,
                snapshot,
            } => engine.apply_snapshot(
                snapshot,
                envelope.session_id.clone(),
                sequence.map(WatsSequenceNumber::value),
            ),
            Self::Incremental { update, .. } => engine.apply_incremental_update(update.clone()),
            _ => match self.to_core_event() {
                Some(event) => engine.apply_event(&event),
                None => Ok(MarketDataEffect::Applied),
            },
        }
    }

    fn envelope(&self) -> &WatsMessageEnvelope {
        match self {
            Self::Session { envelope, .. }
            | Self::ReferenceData { envelope, .. }
            | Self::Snapshot { envelope, .. }
            | Self::Bbo { envelope, .. }
            | Self::FullDepth { envelope, .. }
            | Self::Incremental { envelope, .. }
            | Self::Trade { envelope, .. }
            | Self::Halt { envelope, .. }
            | Self::Resume { envelope, .. } => envelope,
        }
    }
}
