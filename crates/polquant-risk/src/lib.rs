//! Paper and simulation pre-trade risk checks for `polquant`.
//!
//! The risk engine is deliberately conservative by default: `RiskEngine::default`
//! runs in `ResearchOnly` mode and rejects new orders. OMS code must opt into a
//! paper or simulated-live mode explicitly, and every order must pass this crate
//! before a mock gateway can accept it.

#![forbid(unsafe_code)]

use chrono::{DateTime, Duration, Utc};
use polquant_core::{Currency, DataRegime, InstrumentId, Money, Order, Price, Side, TradingPhase};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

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

/// Trading mode gate for all pre-trade checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TradingMode {
    /// Research-only mode. New orders are always rejected.
    ResearchOnly,
    /// Paper trading mode. Orders may be accepted by mock gateways after risk checks.
    Paper,
    /// Simulated-live mode. Orders still route only to mock/simulation gateways.
    SimulatedLive,
    /// Live trading is disabled. New orders are always rejected.
    LiveDisabled,
}

/// Pre-trade risk decision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RiskDecision {
    /// The order may enter the paper OMS.
    Approved,
    /// The order is rejected with a human-readable reason.
    Rejected(String),
}

impl RiskDecision {
    /// Returns true if the decision is approved.
    #[must_use]
    pub fn is_approved(&self) -> bool {
        matches!(self, Self::Approved)
    }
}

/// Configurable paper/simulation risk limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RiskLimits {
    /// Maximum notional accepted for a single order.
    pub max_order_notional: Money,
    /// Maximum projected notional for one instrument position.
    pub max_position_notional: Money,
    /// Maximum daily loss before new orders are blocked.
    pub max_daily_loss: Money,
    /// Maximum gross portfolio exposure.
    pub max_portfolio_gross_exposure: Money,
    /// Maximum single-name exposure.
    pub max_single_name_exposure: Money,
}

impl RiskLimits {
    /// Creates PLN limits using one amount for all exposure-style caps.
    #[must_use]
    pub fn pln_single_order_limit(amount: Decimal) -> Self {
        let limit = Money::pln(amount);
        Self {
            max_order_notional: limit,
            max_position_notional: limit,
            max_daily_loss: limit,
            max_portfolio_gross_exposure: limit,
            max_single_name_exposure: limit,
        }
    }

    /// Creates permissive but finite PLN paper limits for local demos/tests.
    #[must_use]
    pub fn generous_paper_defaults() -> Self {
        let order = Money::pln(Decimal::new(100_000, 0));
        Self {
            max_order_notional: order,
            max_position_notional: Money::pln(Decimal::new(250_000, 0)),
            max_daily_loss: Money::pln(Decimal::new(50_000, 0)),
            max_portfolio_gross_exposure: Money::pln(Decimal::new(1_000_000, 0)),
            max_single_name_exposure: Money::pln(Decimal::new(250_000, 0)),
        }
    }
}

/// Risk policy including mode, kill switch, freshness, and regime gates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RiskPolicy {
    /// Limit set.
    pub limits: RiskLimits,
    /// Trading mode.
    pub trading_mode: TradingMode,
    /// Emergency switch blocking all new orders.
    pub kill_switch_enabled: bool,
    /// Trading phases in which new orders are allowed.
    pub allowed_trading_phases: Vec<TradingPhase>,
    /// Data regimes in which new orders are allowed.
    pub allowed_data_regimes: Vec<DataRegime>,
    /// Maximum accepted age for reference data.
    pub max_reference_data_age: Duration,
    /// Maximum accepted age for market data.
    pub max_market_data_age: Duration,
}

impl Default for RiskPolicy {
    fn default() -> Self {
        Self {
            limits: RiskLimits::generous_paper_defaults(),
            trading_mode: TradingMode::ResearchOnly,
            kill_switch_enabled: false,
            allowed_trading_phases: vec![TradingPhase::Continuous],
            allowed_data_regimes: vec![DataRegime::PreWats, DataRegime::WatsRehearsal],
            max_reference_data_age: Duration::minutes(30),
            max_market_data_age: Duration::seconds(15),
        }
    }
}

impl RiskPolicy {
    /// Creates a paper-trading policy from limits.
    #[must_use]
    pub fn paper(limits: RiskLimits) -> Self {
        Self {
            limits,
            trading_mode: TradingMode::Paper,
            ..Self::default()
        }
    }
}

/// Position snapshot used by pre-trade risk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PositionRiskSnapshot {
    /// Instrument identifier.
    pub instrument_id: InstrumentId,
    /// Signed net quantity. Positive is long; negative is short.
    pub net_quantity: Decimal,
    /// Mark or average price used for notional calculations.
    pub mark_price: Price,
}

impl PositionRiskSnapshot {
    /// Absolute notional value.
    #[must_use]
    pub fn gross_notional(&self) -> Money {
        Money::new(
            abs_decimal(self.net_quantity) * self.mark_price.value(),
            self.mark_price.currency(),
        )
    }
}

/// Portfolio state used by pre-trade risk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortfolioRiskState {
    /// Cash balance.
    pub cash: Money,
    /// Realized PnL for the current trading day.
    pub realized_pnl_today: Money,
    /// Current positions.
    pub positions: Vec<PositionRiskSnapshot>,
}

impl PortfolioRiskState {
    /// Empty paper portfolio with cash.
    #[must_use]
    pub fn cash_only(cash: Money) -> Self {
        Self {
            cash,
            realized_pnl_today: Money::new(Decimal::ZERO, cash.currency()),
            positions: Vec::new(),
        }
    }

    fn position_for(&self, instrument_id: &InstrumentId) -> Option<&PositionRiskSnapshot> {
        self.positions
            .iter()
            .find(|position| &position.instrument_id == instrument_id)
    }

    fn current_gross_exposure(&self, currency: Currency) -> Result<Money, RiskError> {
        let mut total = Decimal::ZERO;
        for position in &self.positions {
            let notional = position.gross_notional();
            ensure_currency(currency, notional.currency())?;
            total += notional.amount();
        }
        Ok(Money::new(total, currency))
    }
}

/// Context needed for a complete pre-trade check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RiskContext {
    /// Current timestamp.
    pub now: DateTime<Utc>,
    /// Current trading phase for the instrument.
    pub trading_phase: TradingPhase,
    /// Timestamp of the reference data used by the OMS.
    pub reference_data_as_of: DateTime<Utc>,
    /// Timestamp of the market data used by the OMS.
    pub market_data_as_of: DateTime<Utc>,
    /// Data regime of the order workflow.
    pub data_regime: DataRegime,
    /// Portfolio state before the order.
    pub portfolio: PortfolioRiskState,
}

impl RiskContext {
    /// Fresh paper context for compatibility/demo callers.
    #[must_use]
    pub fn fresh_paper(now: DateTime<Utc>, data_regime: DataRegime, cash: Money) -> Self {
        Self {
            now,
            trading_phase: TradingPhase::Continuous,
            reference_data_as_of: now,
            market_data_as_of: now,
            data_regime,
            portfolio: PortfolioRiskState::cash_only(cash),
        }
    }
}

/// Pre-trade risk engine.
#[derive(Debug, Clone, Default)]
pub struct RiskEngine {
    policy: RiskPolicy,
}

impl RiskEngine {
    /// Creates a paper-mode risk engine from limits.
    #[must_use]
    pub fn new(limits: RiskLimits) -> Self {
        Self::with_policy(RiskPolicy::paper(limits))
    }

    /// Creates a paper-mode risk engine from limits.
    #[must_use]
    pub fn paper_trading(limits: RiskLimits) -> Self {
        Self::new(limits)
    }

    /// Creates a risk engine from an explicit policy.
    #[must_use]
    pub fn with_policy(policy: RiskPolicy) -> Self {
        Self { policy }
    }

    /// Returns the active policy.
    #[must_use]
    pub fn policy(&self) -> &RiskPolicy {
        &self.policy
    }

    /// Returns the active limits.
    #[must_use]
    pub fn limits(&self) -> RiskLimits {
        self.policy.limits
    }

    /// Enables or disables the kill switch.
    pub fn set_kill_switch(&mut self, enabled: bool) {
        self.policy.kill_switch_enabled = enabled;
    }

    /// Checks an order using a fresh paper context for compatibility callers.
    pub fn check_order(&self, order: &Order) -> Result<RiskDecision, RiskError> {
        let now = Utc::now();
        let context = RiskContext::fresh_paper(
            now,
            DataRegime::PreWats,
            Money::pln(Decimal::new(1_000_000, 0)),
        );
        self.check_order_with_context(order, &context)
    }

    /// Checks an order before it enters the paper OMS.
    pub fn check_order_with_context(
        &self,
        order: &Order,
        context: &RiskContext,
    ) -> Result<RiskDecision, RiskError> {
        if self.policy.kill_switch_enabled {
            return Ok(reject("kill switch is enabled"));
        }

        match self.policy.trading_mode {
            TradingMode::ResearchOnly => {
                return Ok(reject("trading mode is ResearchOnly"));
            }
            TradingMode::LiveDisabled => {
                return Ok(reject("live trading is disabled"));
            }
            TradingMode::Paper | TradingMode::SimulatedLive => {}
        }

        if !self
            .policy
            .allowed_trading_phases
            .contains(&context.trading_phase)
        {
            return Ok(reject(format!(
                "trading phase {:?} is not allowed",
                context.trading_phase
            )));
        }

        if !self
            .policy
            .allowed_data_regimes
            .contains(&context.data_regime)
        {
            return Ok(reject(format!(
                "data regime {:?} is not allowed",
                context.data_regime
            )));
        }

        if context.now - context.reference_data_as_of > self.policy.max_reference_data_age {
            return Ok(reject("reference data is stale"));
        }

        if context.now - context.market_data_as_of > self.policy.max_market_data_age {
            return Ok(reject("market data is stale"));
        }

        let Some(order_notional) = order.estimated_notional() else {
            return Ok(reject(
                "market orders require a bounded reference price in paper mode",
            ));
        };

        let currency = self.policy.limits.max_order_notional.currency();
        ensure_currency(currency, order_notional.currency())?;
        ensure_currency(currency, context.portfolio.cash.currency())?;
        ensure_currency(currency, context.portfolio.realized_pnl_today.currency())?;

        if order_notional.amount() > self.policy.limits.max_order_notional.amount() {
            return Ok(reject(format!(
                "order notional {} {} exceeds limit {} {}",
                order_notional.amount(),
                order_notional.currency(),
                self.policy.limits.max_order_notional.amount(),
                self.policy.limits.max_order_notional.currency()
            )));
        }

        let daily_loss = -context.portfolio.realized_pnl_today.amount();
        if daily_loss > self.policy.limits.max_daily_loss.amount() {
            return Ok(reject(format!(
                "daily loss {} {} exceeds limit {} {}",
                daily_loss,
                currency,
                self.policy.limits.max_daily_loss.amount(),
                self.policy.limits.max_daily_loss.currency()
            )));
        }

        let current_position = context
            .portfolio
            .position_for(&order.instrument.id)
            .map_or(Decimal::ZERO, |position| position.net_quantity);
        let projected_position = match order.side {
            Side::Buy => current_position + order.quantity.units(),
            Side::Sell => current_position - order.quantity.units(),
        };
        let Some(reference_price) = order.limit_price.or_else(|| {
            context
                .portfolio
                .position_for(&order.instrument.id)
                .map(|position| position.mark_price)
        }) else {
            return Ok(reject(
                "order requires a bounded reference price for position risk",
            ));
        };
        let projected_name_exposure = abs_decimal(projected_position) * reference_price.value();

        if projected_name_exposure > self.policy.limits.max_position_notional.amount() {
            return Ok(reject(format!(
                "projected position notional {} {} exceeds limit {} {}",
                projected_name_exposure,
                currency,
                self.policy.limits.max_position_notional.amount(),
                self.policy.limits.max_position_notional.currency()
            )));
        }

        if projected_name_exposure > self.policy.limits.max_single_name_exposure.amount() {
            return Ok(reject(format!(
                "projected single-name exposure {} {} exceeds limit {} {}",
                projected_name_exposure,
                currency,
                self.policy.limits.max_single_name_exposure.amount(),
                self.policy.limits.max_single_name_exposure.currency()
            )));
        }

        let current_gross = context.portfolio.current_gross_exposure(currency)?.amount();
        let current_name_exposure = context
            .portfolio
            .position_for(&order.instrument.id)
            .map_or(Decimal::ZERO, |position| position.gross_notional().amount());
        let projected_gross = current_gross - current_name_exposure + projected_name_exposure;
        if projected_gross > self.policy.limits.max_portfolio_gross_exposure.amount() {
            return Ok(reject(format!(
                "projected gross exposure {} {} exceeds limit {} {}",
                projected_gross,
                currency,
                self.policy.limits.max_portfolio_gross_exposure.amount(),
                self.policy.limits.max_portfolio_gross_exposure.currency()
            )));
        }

        Ok(RiskDecision::Approved)
    }
}

fn reject(reason: impl Into<String>) -> RiskDecision {
    RiskDecision::Rejected(reason.into())
}

fn ensure_currency(expected: Currency, actual: Currency) -> Result<(), RiskError> {
    if expected != actual {
        return Err(RiskError::CurrencyMismatch {
            limit: expected,
            order: actual,
        });
    }
    Ok(())
}

fn abs_decimal(value: Decimal) -> Decimal {
    if value < Decimal::ZERO {
        -value
    } else {
        value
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
    fn default_mode_rejects_orders() -> Result<(), Box<dyn std::error::Error>> {
        let risk = RiskEngine::default();
        let order = test_order("risk-default", Decimal::new(10, 0), Decimal::new(100, 0))?;

        assert_eq!(
            risk.check_order(&order)?,
            RiskDecision::Rejected("trading mode is ResearchOnly".to_string())
        );
        Ok(())
    }

    #[test]
    fn rejects_orders_above_notional_limit() -> Result<(), Box<dyn std::error::Error>> {
        let risk = RiskEngine::new(RiskLimits::pln_single_order_limit(Decimal::new(1_000, 0)));
        let order = test_order("risk-test", Decimal::new(20, 0), Decimal::new(100, 0))?;

        assert!(matches!(
            risk.check_order(&order)?,
            RiskDecision::Rejected(_)
        ));
        Ok(())
    }

    #[test]
    fn kill_switch_blocks_new_orders() -> Result<(), Box<dyn std::error::Error>> {
        let mut risk = RiskEngine::new(RiskLimits::generous_paper_defaults());
        risk.set_kill_switch(true);
        let order = test_order("risk-kill", Decimal::new(1, 0), Decimal::new(100, 0))?;

        assert_eq!(
            risk.check_order(&order)?,
            RiskDecision::Rejected("kill switch is enabled".to_string())
        );
        Ok(())
    }

    #[test]
    fn stale_market_data_blocks_order() -> Result<(), Box<dyn std::error::Error>> {
        let risk = RiskEngine::new(RiskLimits::generous_paper_defaults());
        let now = Utc::now();
        let context = RiskContext {
            market_data_as_of: now - Duration::minutes(1),
            ..RiskContext::fresh_paper(
                now,
                DataRegime::PreWats,
                Money::pln(Decimal::new(1_000_000, 0)),
            )
        };
        let order = test_order("risk-stale-md", Decimal::new(1, 0), Decimal::new(100, 0))?;

        assert_eq!(
            risk.check_order_with_context(&order, &context)?,
            RiskDecision::Rejected("market data is stale".to_string())
        );
        Ok(())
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
