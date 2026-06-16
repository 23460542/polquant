//! Normalized market-data events and in-memory distribution.

#![forbid(unsafe_code)]

use polquant_core::{Bar, Quote, Trade};
use tokio::sync::broadcast;
use tracing::debug;

/// Market-data layer errors.
#[derive(Debug, thiserror::Error)]
pub enum MarketDataError {
    /// Broadcast channel capacity must be positive.
    #[error("market data bus capacity must be positive")]
    ZeroCapacity,
}

/// Normalized market-data event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarketDataEvent {
    /// Best bid/ask quote.
    Quote(Quote),
    /// Last-sale trade.
    Trade(Trade),
    /// OHLCV bar.
    Bar(Bar),
}

/// In-process market-data bus.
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

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{TimeZone, Utc};
    use polquant_core::{Instrument, Price, Quantity, Symbol, Venue};
    use rust_decimal::Decimal;

    #[tokio::test]
    async fn broadcasts_bar_events() -> Result<(), Box<dyn std::error::Error>> {
        let bus = InMemoryMarketDataBus::new(8)?;
        let mut receiver = bus.subscribe();
        let instrument = Instrument::polish_equity(Symbol::new("PQL")?, Venue::GpwMainMarket);
        let start = Utc
            .with_ymd_and_hms(2026, 1, 2, 8, 0, 0)
            .single()
            .ok_or("invalid test timestamp")?;
        let bar = Bar {
            instrument,
            start,
            open: Price::pln(Decimal::new(100, 0))?,
            high: Price::pln(Decimal::new(101, 0))?,
            low: Price::pln(Decimal::new(99, 0))?,
            close: Price::pln(Decimal::new(100, 0))?,
            volume: Quantity::new(Decimal::new(1_000, 0))?,
        };

        assert_eq!(bus.publish(MarketDataEvent::Bar(bar)), 1);
        let received = receiver.recv().await?;
        assert!(matches!(received, MarketDataEvent::Bar(_)));
        Ok(())
    }
}
