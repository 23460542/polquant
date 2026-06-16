//! Paper order-management system for `polquant`.

#![forbid(unsafe_code)]

use polquant_core::{ClientOrderId, Order};
use polquant_risk::{RiskDecision, RiskEngine, RiskError};
use serde::{Deserialize, Serialize};
use tracing::info;

/// OMS errors.
#[derive(Debug, thiserror::Error)]
pub enum OmsError {
    /// Risk check failed unexpectedly.
    #[error(transparent)]
    Risk(#[from] RiskError),
}

/// Paper order status.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum OrderStatus {
    /// Order accepted into the paper book.
    Accepted,
    /// Order rejected before acceptance.
    Rejected {
        /// Rejection reason.
        reason: String,
    },
}

/// Receipt returned after paper submission.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrderReceipt {
    /// Client order identifier.
    pub client_order_id: ClientOrderId,
    /// Paper status.
    pub status: OrderStatus,
}

/// Stored paper order record.
#[derive(Debug, Clone)]
pub struct PaperOrderRecord {
    /// Submitted order.
    pub order: Order,
    /// Current paper status.
    pub status: OrderStatus,
}

/// Paper OMS with pre-trade risk.
#[derive(Debug, Clone)]
pub struct PaperOms {
    risk: RiskEngine,
    orders: Vec<PaperOrderRecord>,
}

impl PaperOms {
    /// Creates a paper OMS.
    #[must_use]
    pub fn new(risk: RiskEngine) -> Self {
        Self {
            risk,
            orders: Vec::new(),
        }
    }

    /// Submits an order to the paper OMS.
    pub fn submit(&mut self, order: Order) -> Result<OrderReceipt, OmsError> {
        let decision = self.risk.check_order(&order)?;
        let status = match decision {
            RiskDecision::Approved => OrderStatus::Accepted,
            RiskDecision::Rejected(reason) => OrderStatus::Rejected { reason },
        };

        info!(
            client_order_id = %order.client_order_id,
            status = ?status,
            "paper order processed"
        );

        let receipt = OrderReceipt {
            client_order_id: order.client_order_id.clone(),
            status: status.clone(),
        };
        self.orders.push(PaperOrderRecord { order, status });
        Ok(receipt)
    }

    /// Returns immutable paper order records.
    #[must_use]
    pub fn orders(&self) -> &[PaperOrderRecord] {
        &self.orders
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use polquant_core::{Instrument, Price, Quantity, Side, Symbol, TimeInForce, Venue};
    use polquant_risk::RiskLimits;
    use rust_decimal::Decimal;

    #[test]
    fn accepts_order_that_passes_risk() -> Result<(), Box<dyn std::error::Error>> {
        let risk = RiskEngine::new(RiskLimits::pln_single_order_limit(Decimal::new(10_000, 0)));
        let mut oms = PaperOms::new(risk);
        let instrument = Instrument::polish_equity(Symbol::new("PQL")?, Venue::GpwMainMarket);
        let order = Order::limit(
            ClientOrderId::new("oms-test")?,
            instrument,
            Side::Buy,
            Quantity::new(Decimal::new(10, 0))?,
            Price::pln(Decimal::new(100, 0))?,
            TimeInForce::Day,
            Utc::now(),
        );

        let receipt = oms.submit(order)?;

        assert_eq!(receipt.status, OrderStatus::Accepted);
        assert_eq!(oms.orders().len(), 1);
        Ok(())
    }
}
