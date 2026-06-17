//! Paper order-management system for `polquant`.
//!
//! This crate has no live broker integration. Orders are validated, checked by
//! `polquant-risk`, and routed only to a deterministic in-process mock gateway.

#![forbid(unsafe_code)]

use chrono::{DateTime, Utc};
use polquant_core::{
    ClientOrderId, DataRegime, InstrumentId, Money, Order, OrderType, PortfolioId, Position, Price,
    Quantity, Side, Symbol, TradeId, TradingDate, TradingPhase,
};
use polquant_risk::{
    PortfolioRiskState, PositionRiskSnapshot, RiskContext, RiskDecision, RiskEngine, RiskError,
};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use tracing::info;

/// OMS errors.
#[derive(Debug, thiserror::Error)]
pub enum OmsError {
    /// Risk check failed unexpectedly.
    #[error(transparent)]
    Risk(#[from] RiskError),

    /// Order was not found.
    #[error("unknown order `{order_id}`")]
    UnknownOrder {
        /// Order identifier.
        order_id: ClientOrderId,
    },

    /// Order cannot transition from its current state.
    #[error("invalid order transition for `{order_id}`: {reason}")]
    InvalidTransition {
        /// Order identifier.
        order_id: ClientOrderId,
        /// Human-readable reason.
        reason: String,
    },

    /// Order failed local validation.
    #[error("invalid order `{order_id}`: {reason}")]
    InvalidOrder {
        /// Order identifier.
        order_id: ClientOrderId,
        /// Human-readable reason.
        reason: String,
    },

    /// Core domain validation failed.
    #[error(transparent)]
    Core(#[from] polquant_core::CoreError),
}

/// Paper order status.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum OrderStatus {
    /// Order was submitted to the OMS.
    Submitted,
    /// Order accepted into the paper book.
    Accepted,
    /// Order partially filled.
    PartiallyFilled,
    /// Order fully filled.
    Filled,
    /// Order cancelled.
    Cancelled,
    /// Order rejected before acceptance.
    Rejected {
        /// Rejection reason.
        reason: String,
    },
}

impl OrderStatus {
    fn is_terminal(&self) -> bool {
        matches!(self, Self::Filled | Self::Cancelled | Self::Rejected { .. })
    }
}

/// Receipt returned after paper submission.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrderReceipt {
    /// Client order identifier.
    pub client_order_id: ClientOrderId,
    /// Paper status.
    pub status: OrderStatus,
}

/// Paper fill record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaperFill {
    /// Related order identifier.
    pub order_id: ClientOrderId,
    /// Optional trade identifier.
    pub trade_id: Option<TradeId>,
    /// Fill price.
    pub price: Price,
    /// Fill quantity.
    pub quantity: Quantity,
    /// Fill timestamp.
    pub filled_at: DateTime<Utc>,
}

/// Stored paper order record.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaperOrderRecord {
    /// Submitted order.
    pub order: Order,
    /// Current paper status.
    pub status: OrderStatus,
    /// Filled quantity.
    pub filled_quantity: Decimal,
    /// Fills.
    pub fills: Vec<PaperFill>,
}

impl PaperOrderRecord {
    fn remaining_quantity(&self) -> Decimal {
        self.order.quantity.units() - self.filled_quantity
    }
}

/// Paper position tracked by the OMS.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaperPosition {
    /// Instrument identifier.
    pub instrument_id: InstrumentId,
    /// Venue-local symbol.
    pub symbol: Symbol,
    /// Signed net quantity. Positive is long; negative is short.
    pub net_quantity: Decimal,
    /// Average price for the current open position.
    pub average_price: Option<Price>,
    /// Realized PnL tracked by the paper OMS.
    pub realized_pnl: Money,
}

/// Audit log action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AuditAction {
    /// Order reached the OMS.
    Submitted,
    /// Local validation passed.
    Validated,
    /// Local validation rejected the order.
    ValidationRejected,
    /// Risk rejected the order.
    RiskRejected,
    /// Order routed to mock gateway.
    RoutedToMockGateway,
    /// Mock gateway accepted the order.
    Accepted,
    /// Mock gateway rejected the order.
    GatewayRejected,
    /// Order cancelled.
    Cancelled,
    /// Partial fill applied.
    PartiallyFilled,
    /// Full fill applied.
    Filled,
    /// Replay event applied.
    ReplayApplied,
}

/// Immutable audit entry for OMS transitions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditLogEntry {
    /// Monotonic audit sequence.
    pub sequence: u64,
    /// Related order id, if applicable.
    pub order_id: Option<ClientOrderId>,
    /// Action.
    pub action: AuditAction,
    /// Resulting order status, if applicable.
    pub status: Option<OrderStatus>,
    /// Human-readable message.
    pub message: String,
    /// Timestamp.
    pub timestamp: DateTime<Utc>,
}

/// Deterministic mock gateway result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MockGatewayResult {
    /// Accepted by the mock gateway.
    Accepted,
    /// Rejected by the mock gateway.
    Rejected {
        /// Rejection reason.
        reason: String,
    },
    /// Cancelled by the mock gateway.
    Cancelled,
}

/// Paper gateway boundary used by the OMS.
pub trait PaperOrderGateway {
    /// Submits an order to the gateway.
    fn submit(&mut self, order: &Order) -> MockGatewayResult;

    /// Cancels an order at the gateway.
    fn cancel(&mut self, order_id: &ClientOrderId) -> MockGatewayResult;
}

/// Deterministic in-process mock gateway.
#[derive(Debug, Clone, Default)]
pub struct MockPaperOrderGateway {
    accepted_orders: Vec<ClientOrderId>,
}

impl MockPaperOrderGateway {
    /// Accepted order ids.
    #[must_use]
    pub fn accepted_orders(&self) -> &[ClientOrderId] {
        &self.accepted_orders
    }
}

impl PaperOrderGateway for MockPaperOrderGateway {
    fn submit(&mut self, order: &Order) -> MockGatewayResult {
        if order
            .order_id
            .as_str()
            .to_ascii_lowercase()
            .starts_with("gateway-reject")
        {
            return MockGatewayResult::Rejected {
                reason: "deterministic mock gateway rejection".to_string(),
            };
        }
        self.accepted_orders.push(order.order_id.clone());
        MockGatewayResult::Accepted
    }

    fn cancel(&mut self, _order_id: &ClientOrderId) -> MockGatewayResult {
        MockGatewayResult::Cancelled
    }
}

/// Replay event for deterministic OMS reconstruction.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OmsReplayEvent {
    /// Submit an order.
    Submit(Box<Order>),
    /// Cancel an order.
    Cancel {
        /// Order identifier.
        order_id: ClientOrderId,
    },
    /// Apply a fill.
    Fill(PaperFill),
}

/// Paper OMS with pre-trade risk and deterministic mock gateway routing.
#[derive(Debug, Clone)]
pub struct PaperOms {
    risk: RiskEngine,
    gateway: MockPaperOrderGateway,
    orders: Vec<PaperOrderRecord>,
    order_index: HashMap<ClientOrderId, usize>,
    positions: HashMap<InstrumentId, PaperPosition>,
    cash: Money,
    realized_pnl_today: Money,
    audit_log: Vec<AuditLogEntry>,
    next_audit_sequence: u64,
    trading_phase: TradingPhase,
    reference_data_as_of: DateTime<Utc>,
    market_data_as_of: DateTime<Utc>,
    data_regime: DataRegime,
    portfolio_id: PortfolioId,
}

impl PaperOms {
    /// Creates a paper OMS with conservative paper defaults.
    pub fn new(risk: RiskEngine) -> Self {
        let now = Utc::now();
        Self {
            risk,
            gateway: MockPaperOrderGateway::default(),
            orders: Vec::new(),
            order_index: HashMap::new(),
            positions: HashMap::new(),
            cash: Money::pln(Decimal::new(1_000_000, 0)),
            realized_pnl_today: Money::pln(Decimal::ZERO),
            audit_log: Vec::new(),
            next_audit_sequence: 1,
            trading_phase: TradingPhase::Continuous,
            reference_data_as_of: now,
            market_data_as_of: now,
            data_regime: DataRegime::PreWats,
            portfolio_id: PortfolioId::paper_default(),
        }
    }

    /// Creates a paper OMS with explicit starting cash.
    pub fn with_initial_cash(risk: RiskEngine, cash: Money) -> Self {
        let mut oms = Self::new(risk);
        oms.realized_pnl_today = Money::new(Decimal::ZERO, cash.currency());
        oms.cash = cash;
        oms
    }

    /// Updates the trading phase used for risk checks.
    pub fn set_trading_phase(&mut self, trading_phase: TradingPhase) {
        self.trading_phase = trading_phase;
    }

    /// Updates reference-data freshness.
    pub fn set_reference_data_as_of(&mut self, reference_data_as_of: DateTime<Utc>) {
        self.reference_data_as_of = reference_data_as_of;
    }

    /// Updates market-data freshness.
    pub fn set_market_data_as_of(&mut self, market_data_as_of: DateTime<Utc>) {
        self.market_data_as_of = market_data_as_of;
    }

    /// Updates the data regime used for risk checks.
    pub fn set_data_regime(&mut self, data_regime: DataRegime) {
        self.data_regime = data_regime;
    }

    /// Access to the risk engine.
    #[must_use]
    pub fn risk(&self) -> &RiskEngine {
        &self.risk
    }

    /// Mutable access to the risk engine.
    pub fn risk_mut(&mut self) -> &mut RiskEngine {
        &mut self.risk
    }

    /// Submits an order to the paper OMS.
    pub fn submit(&mut self, order: Order) -> Result<OrderReceipt, OmsError> {
        self.record_audit(
            Some(order.order_id.clone()),
            AuditAction::Submitted,
            Some(OrderStatus::Submitted),
            "order submitted to paper OMS",
        );

        if let Err(error) = self.validate_order(&order) {
            let status = OrderStatus::Rejected {
                reason: error.to_string(),
            };
            self.insert_or_update_order(order.clone(), status.clone());
            self.record_audit(
                Some(order.order_id.clone()),
                AuditAction::ValidationRejected,
                Some(status.clone()),
                error.to_string(),
            );
            return Ok(OrderReceipt {
                client_order_id: order.order_id,
                status,
            });
        }

        self.record_audit(
            Some(order.order_id.clone()),
            AuditAction::Validated,
            Some(OrderStatus::Submitted),
            "order validation passed",
        );

        match self
            .risk
            .check_order_with_context(&order, &self.risk_context())?
        {
            RiskDecision::Approved => {}
            RiskDecision::Rejected(reason) => {
                let status = OrderStatus::Rejected {
                    reason: reason.clone(),
                };
                self.insert_or_update_order(order.clone(), status.clone());
                self.record_audit(
                    Some(order.order_id.clone()),
                    AuditAction::RiskRejected,
                    Some(status.clone()),
                    reason,
                );
                return Ok(OrderReceipt {
                    client_order_id: order.order_id,
                    status,
                });
            }
        }

        self.record_audit(
            Some(order.order_id.clone()),
            AuditAction::RoutedToMockGateway,
            Some(OrderStatus::Submitted),
            "order routed to deterministic mock gateway",
        );

        let gateway_result = self.gateway.submit(&order);
        let status = match gateway_result {
            MockGatewayResult::Accepted => {
                self.record_audit(
                    Some(order.order_id.clone()),
                    AuditAction::Accepted,
                    Some(OrderStatus::Accepted),
                    "mock gateway accepted order",
                );
                OrderStatus::Accepted
            }
            MockGatewayResult::Rejected { reason } => {
                let status = OrderStatus::Rejected {
                    reason: reason.clone(),
                };
                self.record_audit(
                    Some(order.order_id.clone()),
                    AuditAction::GatewayRejected,
                    Some(status.clone()),
                    reason,
                );
                status
            }
            MockGatewayResult::Cancelled => OrderStatus::Cancelled,
        };

        info!(
            client_order_id = %order.order_id,
            status = ?status,
            "paper order processed"
        );

        self.insert_or_update_order(order.clone(), status.clone());
        Ok(OrderReceipt {
            client_order_id: order.order_id,
            status,
        })
    }

    /// Cancels an accepted or partially-filled order.
    pub fn cancel(&mut self, order_id: &ClientOrderId) -> Result<OrderReceipt, OmsError> {
        let index =
            self.order_index
                .get(order_id)
                .copied()
                .ok_or_else(|| OmsError::UnknownOrder {
                    order_id: order_id.clone(),
                })?;
        if self.orders[index].status.is_terminal() {
            return Err(OmsError::InvalidTransition {
                order_id: order_id.clone(),
                reason: "terminal orders cannot be cancelled".to_string(),
            });
        }

        match self.gateway.cancel(order_id) {
            MockGatewayResult::Cancelled | MockGatewayResult::Accepted => {
                self.orders[index].status = OrderStatus::Cancelled;
                self.record_audit(
                    Some(order_id.clone()),
                    AuditAction::Cancelled,
                    Some(OrderStatus::Cancelled),
                    "order cancelled by mock gateway",
                );
                Ok(OrderReceipt {
                    client_order_id: order_id.clone(),
                    status: OrderStatus::Cancelled,
                })
            }
            MockGatewayResult::Rejected { reason } => Err(OmsError::InvalidTransition {
                order_id: order_id.clone(),
                reason,
            }),
        }
    }

    /// Applies a fill to an accepted order.
    pub fn apply_fill(&mut self, fill: PaperFill) -> Result<OrderReceipt, OmsError> {
        let index = self
            .order_index
            .get(&fill.order_id)
            .copied()
            .ok_or_else(|| OmsError::UnknownOrder {
                order_id: fill.order_id.clone(),
            })?;
        if self.orders[index].status.is_terminal() {
            return Err(OmsError::InvalidTransition {
                order_id: fill.order_id.clone(),
                reason: "terminal orders cannot receive fills".to_string(),
            });
        }
        if fill.quantity.units() > self.orders[index].remaining_quantity() {
            return Err(OmsError::InvalidTransition {
                order_id: fill.order_id.clone(),
                reason: "fill quantity exceeds remaining quantity".to_string(),
            });
        }

        self.apply_cash_and_position(index, &fill)?;
        self.orders[index].filled_quantity += fill.quantity.units();
        self.orders[index].fills.push(fill.clone());

        let status = if self.orders[index].remaining_quantity() == Decimal::ZERO {
            OrderStatus::Filled
        } else {
            OrderStatus::PartiallyFilled
        };
        self.orders[index].status = status.clone();

        let action = match status {
            OrderStatus::Filled => AuditAction::Filled,
            _ => AuditAction::PartiallyFilled,
        };
        self.record_audit(
            Some(fill.order_id.clone()),
            action,
            Some(status.clone()),
            "fill applied to paper order",
        );

        Ok(OrderReceipt {
            client_order_id: fill.order_id,
            status,
        })
    }

    /// Replays deterministic OMS events into the current OMS.
    pub fn replay(&mut self, events: &[OmsReplayEvent]) -> Result<Vec<OrderReceipt>, OmsError> {
        let mut receipts = Vec::new();
        for event in events {
            let receipt = match event {
                OmsReplayEvent::Submit(order) => self.submit(order.as_ref().clone())?,
                OmsReplayEvent::Cancel { order_id } => self.cancel(order_id)?,
                OmsReplayEvent::Fill(fill) => self.apply_fill(fill.clone())?,
            };
            self.record_audit(
                Some(receipt.client_order_id.clone()),
                AuditAction::ReplayApplied,
                Some(receipt.status.clone()),
                "OMS replay event applied",
            );
            receipts.push(receipt);
        }
        Ok(receipts)
    }

    /// Returns immutable paper order records.
    #[must_use]
    pub fn orders(&self) -> &[PaperOrderRecord] {
        &self.orders
    }

    /// Returns an order by id.
    #[must_use]
    pub fn order(&self, order_id: &ClientOrderId) -> Option<&PaperOrderRecord> {
        self.order_index
            .get(order_id)
            .and_then(|index| self.orders.get(*index))
    }

    /// Current cash balance.
    #[must_use]
    pub fn cash(&self) -> Money {
        self.cash
    }

    /// Current positions.
    #[must_use]
    pub fn positions(&self) -> Vec<PaperPosition> {
        self.positions.values().cloned().collect()
    }

    /// Audit log.
    #[must_use]
    pub fn audit_log(&self) -> &[AuditLogEntry] {
        &self.audit_log
    }

    /// Core portfolio snapshot.
    #[must_use]
    pub fn portfolio_snapshot(
        &self,
        trading_date: TradingDate,
    ) -> polquant_core::PortfolioSnapshot {
        let positions = self
            .positions
            .values()
            .map(|position| Position {
                portfolio_id: self.portfolio_id.clone(),
                instrument_id: position.instrument_id.clone(),
                symbol: position.symbol.clone(),
                net_quantity: position.net_quantity,
                average_price: position.average_price,
                market_value: position.average_price.map(|price| {
                    Money::new(position.net_quantity * price.value(), price.currency())
                }),
                realized_pnl: position.realized_pnl,
                unrealized_pnl: Money::new(Decimal::ZERO, self.cash.currency()),
            })
            .collect();

        polquant_core::PortfolioSnapshot {
            portfolio_id: self.portfolio_id.clone(),
            trading_date,
            cash: self.cash,
            equity: self.cash,
            positions,
            generated_at: Utc::now(),
        }
    }

    fn validate_order(&self, order: &Order) -> Result<(), OmsError> {
        if self.order_index.contains_key(&order.order_id) {
            return Err(OmsError::InvalidOrder {
                order_id: order.order_id.clone(),
                reason: "duplicate order id".to_string(),
            });
        }
        if matches!(order.order_type, OrderType::Limit) && order.limit_price.is_none() {
            return Err(OmsError::InvalidOrder {
                order_id: order.order_id.clone(),
                reason: "limit orders require limit_price".to_string(),
            });
        }
        if order.quantity.units() <= Decimal::ZERO {
            return Err(OmsError::InvalidOrder {
                order_id: order.order_id.clone(),
                reason: "quantity must be positive".to_string(),
            });
        }
        Ok(())
    }

    fn insert_or_update_order(&mut self, order: Order, status: OrderStatus) {
        if let Some(index) = self.order_index.get(&order.order_id).copied() {
            self.orders[index].status = status;
            return;
        }

        let index = self.orders.len();
        self.order_index.insert(order.order_id.clone(), index);
        self.orders.push(PaperOrderRecord {
            order,
            status,
            filled_quantity: Decimal::ZERO,
            fills: Vec::new(),
        });
    }

    fn risk_context(&self) -> RiskContext {
        RiskContext {
            now: Utc::now(),
            trading_phase: self.trading_phase,
            reference_data_as_of: self.reference_data_as_of,
            market_data_as_of: self.market_data_as_of,
            data_regime: self.data_regime,
            portfolio: self.portfolio_risk_state(),
        }
    }

    fn portfolio_risk_state(&self) -> PortfolioRiskState {
        PortfolioRiskState {
            cash: self.cash,
            realized_pnl_today: self.realized_pnl_today,
            positions: self
                .positions
                .values()
                .filter_map(|position| {
                    position
                        .average_price
                        .map(|mark_price| PositionRiskSnapshot {
                            instrument_id: position.instrument_id.clone(),
                            net_quantity: position.net_quantity,
                            mark_price,
                        })
                })
                .collect(),
        }
    }

    fn apply_cash_and_position(&mut self, index: usize, fill: &PaperFill) -> Result<(), OmsError> {
        let order = self.orders[index].order.clone();
        let notional = fill.price.value() * fill.quantity.units();
        self.cash = match order.side {
            Side::Buy => Money::new(self.cash.amount() - notional, self.cash.currency()),
            Side::Sell => Money::new(self.cash.amount() + notional, self.cash.currency()),
        };

        let entry = self
            .positions
            .entry(order.instrument.id.clone())
            .or_insert_with(|| PaperPosition {
                instrument_id: order.instrument.id.clone(),
                symbol: order.instrument.symbol.clone(),
                net_quantity: Decimal::ZERO,
                average_price: None,
                realized_pnl: Money::new(Decimal::ZERO, fill.price.currency()),
            });

        update_position(entry, order.side, fill.price, fill.quantity)?;
        self.realized_pnl_today = Money::new(
            self.realized_pnl_today.amount() + entry.realized_pnl.amount(),
            self.realized_pnl_today.currency(),
        );
        Ok(())
    }

    fn record_audit(
        &mut self,
        order_id: Option<ClientOrderId>,
        action: AuditAction,
        status: Option<OrderStatus>,
        message: impl Into<String>,
    ) {
        let sequence = self.next_audit_sequence;
        self.next_audit_sequence += 1;
        self.audit_log.push(AuditLogEntry {
            sequence,
            order_id,
            action,
            status,
            message: message.into(),
            timestamp: Utc::now(),
        });
    }
}

fn update_position(
    position: &mut PaperPosition,
    side: Side,
    price: Price,
    quantity: Quantity,
) -> Result<(), OmsError> {
    match side {
        Side::Buy => apply_buy(position, price, quantity),
        Side::Sell => apply_sell(position, price, quantity),
    }
}

fn apply_buy(
    position: &mut PaperPosition,
    price: Price,
    quantity: Quantity,
) -> Result<(), OmsError> {
    let current = position.net_quantity;
    let fill_qty = quantity.units();
    if current >= Decimal::ZERO {
        let current_notional = position
            .average_price
            .map_or(Decimal::ZERO, |avg| avg.value() * current);
        let new_quantity = current + fill_qty;
        position.average_price = Some(Price::new(
            (current_notional + price.value() * fill_qty) / new_quantity,
            price.currency(),
        )?);
        position.net_quantity = new_quantity;
    } else {
        position.net_quantity = current + fill_qty;
        if position.net_quantity == Decimal::ZERO {
            position.average_price = None;
        }
    }
    Ok(())
}

fn apply_sell(
    position: &mut PaperPosition,
    price: Price,
    quantity: Quantity,
) -> Result<(), OmsError> {
    let current = position.net_quantity;
    let fill_qty = quantity.units();
    if current > Decimal::ZERO {
        if let Some(avg) = position.average_price {
            let closing_qty = fill_qty.min(current);
            let realized = (price.value() - avg.value()) * closing_qty;
            position.realized_pnl = Money::new(
                position.realized_pnl.amount() + realized,
                position.realized_pnl.currency(),
            );
        }
        position.net_quantity = current - fill_qty;
        if position.net_quantity <= Decimal::ZERO {
            position.average_price = if position.net_quantity == Decimal::ZERO {
                None
            } else {
                Some(price)
            };
        }
    } else {
        let new_abs_quantity = -current + fill_qty;
        position.average_price = Some(price);
        position.net_quantity = -new_abs_quantity;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, Utc};
    use polquant_core::{Instrument, TimeInForce, Venue};
    use polquant_risk::{RiskLimits, TradingMode};

    #[test]
    fn accepts_rejects_cancels_and_fills_orders() -> Result<(), Box<dyn std::error::Error>> {
        let mut oms = test_oms();
        let accepted_order = test_order("accepted-1", Decimal::new(10, 0), Decimal::new(100, 0))?;
        let accepted_id = accepted_order.order_id.clone();

        let accepted = oms.submit(accepted_order)?;
        assert_eq!(accepted.status, OrderStatus::Accepted);

        let partial = oms.apply_fill(PaperFill {
            order_id: accepted_id.clone(),
            trade_id: Some(TradeId::new("fill-1")?),
            price: Price::pln(Decimal::new(100, 0))?,
            quantity: Quantity::new(Decimal::new(4, 0))?,
            filled_at: Utc::now(),
        })?;
        assert_eq!(partial.status, OrderStatus::PartiallyFilled);

        let full = oms.apply_fill(PaperFill {
            order_id: accepted_id.clone(),
            trade_id: Some(TradeId::new("fill-2")?),
            price: Price::pln(Decimal::new(101, 0))?,
            quantity: Quantity::new(Decimal::new(6, 0))?,
            filled_at: Utc::now(),
        })?;
        assert_eq!(full.status, OrderStatus::Filled);
        assert_eq!(oms.positions()[0].net_quantity, Decimal::new(10, 0));

        let cancel_order = test_order("cancel-1", Decimal::new(1, 0), Decimal::new(100, 0))?;
        let cancel_id = cancel_order.order_id.clone();
        assert_eq!(oms.submit(cancel_order)?.status, OrderStatus::Accepted);
        assert_eq!(oms.cancel(&cancel_id)?.status, OrderStatus::Cancelled);

        let rejected = oms.submit(test_order(
            "too-large",
            Decimal::new(2_000, 0),
            Decimal::new(100, 0),
        )?)?;
        assert!(matches!(rejected.status, OrderStatus::Rejected { .. }));

        assert!(oms
            .audit_log()
            .iter()
            .any(|entry| entry.action == AuditAction::PartiallyFilled));
        assert!(oms
            .audit_log()
            .iter()
            .any(|entry| entry.action == AuditAction::Filled));
        assert!(oms
            .audit_log()
            .iter()
            .any(|entry| entry.action == AuditAction::Cancelled));
        assert!(oms
            .audit_log()
            .iter()
            .any(|entry| entry.action == AuditAction::RiskRejected));
        Ok(())
    }

    #[test]
    fn kill_switch_prevents_all_new_orders() -> Result<(), Box<dyn std::error::Error>> {
        let mut oms = test_oms();
        oms.risk_mut().set_kill_switch(true);

        let receipt = oms.submit(test_order(
            "kill-switch",
            Decimal::new(1, 0),
            Decimal::new(100, 0),
        )?)?;

        assert_eq!(
            receipt.status,
            OrderStatus::Rejected {
                reason: "kill switch is enabled".to_string()
            }
        );
        Ok(())
    }

    #[test]
    fn stale_market_data_prevents_order_submission() -> Result<(), Box<dyn std::error::Error>> {
        let mut oms = test_oms();
        oms.set_market_data_as_of(Utc::now() - Duration::minutes(1));

        let receipt = oms.submit(test_order(
            "stale-md",
            Decimal::new(1, 0),
            Decimal::new(100, 0),
        )?)?;

        assert_eq!(
            receipt.status,
            OrderStatus::Rejected {
                reason: "market data is stale".to_string()
            }
        );
        Ok(())
    }

    #[test]
    fn replay_reconstructs_paper_order_flow() -> Result<(), Box<dyn std::error::Error>> {
        let mut oms = test_oms();
        let order = test_order("replay-1", Decimal::new(2, 0), Decimal::new(100, 0))?;
        let order_id = order.order_id.clone();
        let events = vec![
            OmsReplayEvent::Submit(Box::new(order)),
            OmsReplayEvent::Fill(PaperFill {
                order_id: order_id.clone(),
                trade_id: Some(TradeId::new("replay-fill")?),
                price: Price::pln(Decimal::new(100, 0))?,
                quantity: Quantity::new(Decimal::new(2, 0))?,
                filled_at: Utc::now(),
            }),
        ];

        let receipts = oms.replay(&events)?;

        assert_eq!(receipts.len(), 2);
        assert_eq!(
            oms.order(&order_id).map(|record| &record.status),
            Some(&OrderStatus::Filled)
        );
        assert!(oms
            .audit_log()
            .iter()
            .any(|entry| entry.action == AuditAction::ReplayApplied));
        Ok(())
    }

    #[test]
    fn research_only_mode_rejects_orders() -> Result<(), Box<dyn std::error::Error>> {
        let risk = RiskEngine::default();
        assert_eq!(risk.policy().trading_mode, TradingMode::ResearchOnly);
        let mut oms = PaperOms::new(risk);

        let receipt = oms.submit(test_order(
            "research-only",
            Decimal::new(1, 0),
            Decimal::new(100, 0),
        )?)?;

        assert_eq!(
            receipt.status,
            OrderStatus::Rejected {
                reason: "trading mode is ResearchOnly".to_string()
            }
        );
        Ok(())
    }

    fn test_oms() -> PaperOms {
        PaperOms::new(RiskEngine::new(RiskLimits {
            max_order_notional: Money::pln(Decimal::new(100_000, 0)),
            max_position_notional: Money::pln(Decimal::new(250_000, 0)),
            max_daily_loss: Money::pln(Decimal::new(50_000, 0)),
            max_portfolio_gross_exposure: Money::pln(Decimal::new(500_000, 0)),
            max_single_name_exposure: Money::pln(Decimal::new(250_000, 0)),
        }))
    }

    fn test_order(
        order_id: &str,
        quantity: Decimal,
        price: Decimal,
    ) -> Result<Order, Box<dyn std::error::Error>> {
        let instrument = Instrument::polish_equity(Symbol::new("PQL")?, Venue::GpwMainMarket);
        Ok(Order::limit(
            ClientOrderId::new(order_id)?,
            instrument,
            Side::Buy,
            Quantity::new(quantity)?,
            Price::pln(price)?,
            TimeInForce::Day,
            Utc::now(),
        ))
    }
}
