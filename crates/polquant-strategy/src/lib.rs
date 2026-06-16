//! Strategy traits and paper-only sample implementations.

#![forbid(unsafe_code)]

use polquant_core::{Bar, ClientOrderId, CoreError, Order, Quantity, Side, TimeInForce};

/// Strategy errors.
#[derive(Debug, thiserror::Error)]
pub enum StrategyError {
    /// Core validation failed while constructing an order intent.
    #[error(transparent)]
    Core(#[from] CoreError),
}

/// Strategy result alias.
pub type StrategyResult<T> = Result<T, StrategyError>;

/// Decision emitted by a strategy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StrategyDecision {
    /// Submit a paper order to the OMS.
    SubmitOrder(Order),
}

/// Strategy interface over normalized bars.
pub trait Strategy {
    /// Human-readable strategy name.
    fn name(&self) -> &str;

    /// Handles a completed bar and returns zero or more paper decisions.
    fn on_bar(&mut self, bar: &Bar) -> StrategyResult<Vec<StrategyDecision>>;
}

/// Minimal buy-on-first-bar sample for backtest wiring.
#[derive(Debug, Clone)]
pub struct BuyAndHoldStrategy {
    name: String,
    quantity: Quantity,
    submitted: bool,
}

impl BuyAndHoldStrategy {
    /// Creates a sample strategy that buys once at the first observed close.
    #[must_use]
    pub fn new(quantity: Quantity) -> Self {
        Self {
            name: "buy-and-hold-paper".to_string(),
            quantity,
            submitted: false,
        }
    }
}

impl Strategy for BuyAndHoldStrategy {
    fn name(&self) -> &str {
        &self.name
    }

    fn on_bar(&mut self, bar: &Bar) -> StrategyResult<Vec<StrategyDecision>> {
        if self.submitted {
            return Ok(Vec::new());
        }

        self.submitted = true;
        let order = Order::limit(
            ClientOrderId::new(format!("{}-{}", self.name, bar.instrument.symbol.as_str()))?,
            bar.instrument.clone(),
            Side::Buy,
            self.quantity,
            bar.close,
            TimeInForce::Day,
            bar.start,
        );

        Ok(vec![StrategyDecision::SubmitOrder(order)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{TimeZone, Utc};
    use polquant_core::{Instrument, Price, Symbol, Venue};
    use rust_decimal::Decimal;

    #[test]
    fn buy_and_hold_only_submits_once() -> Result<(), Box<dyn std::error::Error>> {
        let instrument = Instrument::polish_equity(Symbol::new("PQL")?, Venue::GpwMainMarket);
        let bar = Bar {
            instrument,
            start: Utc
                .with_ymd_and_hms(2026, 1, 2, 8, 0, 0)
                .single()
                .ok_or("invalid test timestamp")?,
            open: Price::pln(Decimal::new(100, 0))?,
            high: Price::pln(Decimal::new(101, 0))?,
            low: Price::pln(Decimal::new(99, 0))?,
            close: Price::pln(Decimal::new(100, 0))?,
            volume: Quantity::new(Decimal::new(1_000, 0))?,
        };
        let mut strategy = BuyAndHoldStrategy::new(Quantity::new(Decimal::new(10, 0))?);

        assert_eq!(strategy.on_bar(&bar)?.len(), 1);
        assert!(strategy.on_bar(&bar)?.is_empty());
        Ok(())
    }
}
