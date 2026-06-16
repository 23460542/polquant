//! Paper pre-trade risk checks for `polquant`.

#![forbid(unsafe_code)]

use polquant_core::{Currency, Money, Order};
use rust_decimal::Decimal;

/// Risk engine errors.
#[derive(Debug, thiserror::Error)]
pub enum RiskError {
    /// The order currency does not match the configured risk limit.
    #[error("risk currency mismatch: limit is {limit}, order is {order}")]
    CurrencyMismatch {
        /// Limit currency.
        limit: Currency,
        /// Order currency.
        order: Currency,
    },
}

/// Pre-trade risk decision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RiskDecision {
    /// The order may enter the paper OMS.
    Approved,
    /// The order is rejected with a human-readable reason.
    Rejected(String),
}

/// Configurable paper risk limits.
#[derive(Debug, Clone, Copy)]
pub struct RiskLimits {
    /// Maximum notional accepted for a single order.
    pub max_order_notional: Money,
}

impl RiskLimits {
    /// Creates PLN single-order notional limit.
    #[must_use]
    pub fn pln_single_order_limit(amount: Decimal) -> Self {
        Self {
            max_order_notional: Money::pln(amount),
        }
    }
}

/// Stateless pre-trade risk engine.
#[derive(Debug, Clone, Copy)]
pub struct RiskEngine {
    limits: RiskLimits,
}

impl RiskEngine {
    /// Creates a risk engine.
    #[must_use]
    pub fn new(limits: RiskLimits) -> Self {
        Self { limits }
    }

    /// Returns the active limits.
    #[must_use]
    pub fn limits(&self) -> RiskLimits {
        self.limits
    }

    /// Checks an order before it enters the paper OMS.
    pub fn check_order(&self, order: &Order) -> Result<RiskDecision, RiskError> {
        let Some(notional) = order.estimated_notional() else {
            return Ok(RiskDecision::Rejected(
                "market orders require a bounded reference price in paper mode".to_string(),
            ));
        };

        if notional.currency() != self.limits.max_order_notional.currency() {
            return Err(RiskError::CurrencyMismatch {
                limit: self.limits.max_order_notional.currency(),
                order: notional.currency(),
            });
        }

        if notional.amount() > self.limits.max_order_notional.amount() {
            return Ok(RiskDecision::Rejected(format!(
                "order notional {} {} exceeds limit {} {}",
                notional.amount(),
                notional.currency(),
                self.limits.max_order_notional.amount(),
                self.limits.max_order_notional.currency()
            )));
        }

        Ok(RiskDecision::Approved)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use polquant_core::{
        ClientOrderId, Instrument, Price, Quantity, Side, Symbol, TimeInForce, Venue,
    };

    #[test]
    fn rejects_orders_above_notional_limit() -> Result<(), Box<dyn std::error::Error>> {
        let risk = RiskEngine::new(RiskLimits::pln_single_order_limit(Decimal::new(1_000, 0)));
        let instrument = Instrument::polish_equity(Symbol::new("PQL")?, Venue::GpwMainMarket);
        let order = Order::limit(
            ClientOrderId::new("risk-test")?,
            instrument,
            Side::Buy,
            Quantity::new(Decimal::new(20, 0))?,
            Price::pln(Decimal::new(100, 0))?,
            TimeInForce::Day,
            Utc::now(),
        );

        assert!(matches!(
            risk.check_order(&order)?,
            RiskDecision::Rejected(_)
        ));
        Ok(())
    }
}
