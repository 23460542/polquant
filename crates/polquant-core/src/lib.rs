//! Core domain types for the Polish-markets `polquant` workspace.

#![forbid(unsafe_code)]

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::fmt::{Display, Formatter};

/// Core domain errors shared by higher-level crates.
#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    /// A ticker or client identifier was empty.
    #[error("{field} cannot be empty")]
    EmptyIdentifier {
        /// Name of the invalid field.
        field: &'static str,
    },

    /// A decimal quantity was zero or negative.
    #[error("{field} must be positive, got {value}")]
    NonPositiveDecimal {
        /// Name of the invalid field.
        field: &'static str,
        /// Invalid value.
        value: Decimal,
    },
}

/// Result alias for core operations.
pub type CoreResult<T> = Result<T, CoreError>;

/// Exchange or market venue in the Polish-market scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Venue {
    /// Warsaw Stock Exchange main market.
    GpwMainMarket,
    /// NewConnect alternative market.
    NewConnect,
    /// Catalyst bond market.
    Catalyst,
    /// Placeholder for other Polish regulated venues.
    OtherPolish,
}

impl Display for Venue {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        let value = match self {
            Self::GpwMainMarket => "GPW_MAIN",
            Self::NewConnect => "NEW_CONNECT",
            Self::Catalyst => "CATALYST",
            Self::OtherPolish => "OTHER_POLISH",
        };
        formatter.write_str(value)
    }
}

/// Currency supported by the initial paper-trading domain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Currency {
    /// Polish zloty.
    Pln,
}

impl Display for Currency {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Pln => formatter.write_str("PLN"),
        }
    }
}

/// Provider-neutral instrument symbol.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Symbol(String);

impl Symbol {
    /// Creates a normalized uppercase symbol.
    pub fn new(value: impl Into<String>) -> CoreResult<Self> {
        let symbol = value.into().trim().to_ascii_uppercase();
        if symbol.is_empty() {
            return Err(CoreError::EmptyIdentifier { field: "symbol" });
        }
        Ok(Self(symbol))
    }

    /// Returns the symbol as a string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Display for Symbol {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Tradable instrument metadata.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Instrument {
    /// Exchange-local symbol.
    pub symbol: Symbol,
    /// Venue where the instrument trades.
    pub venue: Venue,
    /// Trading currency.
    pub currency: Currency,
}

impl Instrument {
    /// Creates an equity-like Polish-market instrument.
    #[must_use]
    pub fn polish_equity(symbol: Symbol, venue: Venue) -> Self {
        Self {
            symbol,
            venue,
            currency: Currency::Pln,
        }
    }
}

/// Monetary amount.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Money {
    amount: Decimal,
    currency: Currency,
}

impl Money {
    /// Creates a monetary amount.
    #[must_use]
    pub fn new(amount: Decimal, currency: Currency) -> Self {
        Self { amount, currency }
    }

    /// Creates a PLN amount.
    #[must_use]
    pub fn pln(amount: Decimal) -> Self {
        Self::new(amount, Currency::Pln)
    }

    /// Decimal amount.
    #[must_use]
    pub fn amount(&self) -> Decimal {
        self.amount
    }

    /// Currency code.
    #[must_use]
    pub fn currency(&self) -> Currency {
        self.currency
    }
}

/// Positive price.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Price {
    value: Decimal,
    currency: Currency,
}

impl Price {
    /// Creates a positive price.
    pub fn new(value: Decimal, currency: Currency) -> CoreResult<Self> {
        ensure_positive("price", value)?;
        Ok(Self { value, currency })
    }

    /// Creates a positive PLN price.
    pub fn pln(value: Decimal) -> CoreResult<Self> {
        Self::new(value, Currency::Pln)
    }

    /// Decimal price value.
    #[must_use]
    pub fn value(&self) -> Decimal {
        self.value
    }

    /// Price currency.
    #[must_use]
    pub fn currency(&self) -> Currency {
        self.currency
    }
}

/// Positive tradable quantity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Quantity(Decimal);

impl Quantity {
    /// Creates a positive quantity.
    pub fn new(units: Decimal) -> CoreResult<Self> {
        ensure_positive("quantity", units)?;
        Ok(Self(units))
    }

    /// Returns quantity units.
    #[must_use]
    pub fn units(&self) -> Decimal {
        self.0
    }
}

/// Best bid/ask quote.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Quote {
    /// Quoted instrument.
    pub instrument: Instrument,
    /// Best bid if available.
    pub bid: Option<Price>,
    /// Best ask if available.
    pub ask: Option<Price>,
    /// Event timestamp.
    pub timestamp: DateTime<Utc>,
}

/// Last-sale trade.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trade {
    /// Traded instrument.
    pub instrument: Instrument,
    /// Execution price.
    pub price: Price,
    /// Executed quantity.
    pub quantity: Quantity,
    /// Event timestamp.
    pub timestamp: DateTime<Utc>,
}

/// OHLCV bar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bar {
    /// Bar instrument.
    pub instrument: Instrument,
    /// Inclusive bar start timestamp.
    pub start: DateTime<Utc>,
    /// Open price.
    pub open: Price,
    /// High price.
    pub high: Price,
    /// Low price.
    pub low: Price,
    /// Close price.
    pub close: Price,
    /// Traded volume.
    pub volume: Quantity,
}

/// Order side.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Side {
    /// Buy order.
    Buy,
    /// Sell order.
    Sell,
}

/// Time-in-force policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TimeInForce {
    /// Day order.
    Day,
    /// Immediate-or-cancel.
    Ioc,
    /// Fill-or-kill.
    Fok,
    /// Good-till-cancelled in the paper OMS.
    Gtc,
}

/// Order type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OrderKind {
    /// Market order. The initial paper risk engine rejects unbounded market orders.
    Market,
    /// Limit order.
    Limit {
        /// Limit price.
        limit_price: Price,
    },
}

/// Client-generated paper order identifier.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ClientOrderId(String);

impl ClientOrderId {
    /// Creates a client order identifier.
    pub fn new(value: impl Into<String>) -> CoreResult<Self> {
        let identifier = value.into().trim().to_string();
        if identifier.is_empty() {
            return Err(CoreError::EmptyIdentifier {
                field: "client_order_id",
            });
        }
        Ok(Self(identifier))
    }

    /// Returns the identifier as a string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Display for ClientOrderId {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Paper order accepted by the strategy/OMS boundary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Order {
    /// Client order identifier.
    pub client_order_id: ClientOrderId,
    /// Instrument to trade.
    pub instrument: Instrument,
    /// Side.
    pub side: Side,
    /// Quantity.
    pub quantity: Quantity,
    /// Order kind.
    pub kind: OrderKind,
    /// Time-in-force.
    pub time_in_force: TimeInForce,
    /// Submission timestamp.
    pub submitted_at: DateTime<Utc>,
}

impl Order {
    /// Creates a limit order.
    #[allow(clippy::too_many_arguments)]
    #[must_use]
    pub fn limit(
        client_order_id: ClientOrderId,
        instrument: Instrument,
        side: Side,
        quantity: Quantity,
        limit_price: Price,
        time_in_force: TimeInForce,
        submitted_at: DateTime<Utc>,
    ) -> Self {
        Self {
            client_order_id,
            instrument,
            side,
            quantity,
            kind: OrderKind::Limit { limit_price },
            time_in_force,
            submitted_at,
        }
    }

    /// Creates a market order.
    #[must_use]
    pub fn market(
        client_order_id: ClientOrderId,
        instrument: Instrument,
        side: Side,
        quantity: Quantity,
        time_in_force: TimeInForce,
        submitted_at: DateTime<Utc>,
    ) -> Self {
        Self {
            client_order_id,
            instrument,
            side,
            quantity,
            kind: OrderKind::Market,
            time_in_force,
            submitted_at,
        }
    }

    /// Conservative notional estimate when a limit price is present.
    #[must_use]
    pub fn estimated_notional(&self) -> Option<Money> {
        match self.kind {
            OrderKind::Market => None,
            OrderKind::Limit { limit_price } => Some(Money::new(
                limit_price.value() * self.quantity.units(),
                limit_price.currency(),
            )),
        }
    }
}

/// Paper execution record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Execution {
    /// Related client order identifier.
    pub client_order_id: ClientOrderId,
    /// Execution price.
    pub price: Price,
    /// Execution quantity.
    pub quantity: Quantity,
    /// Execution timestamp.
    pub executed_at: DateTime<Utc>,
}

fn ensure_positive(field: &'static str, value: Decimal) -> CoreResult<()> {
    if value <= Decimal::ZERO {
        return Err(CoreError::NonPositiveDecimal { field, value });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_symbols() -> CoreResult<()> {
        let symbol = Symbol::new(" pql ")?;

        assert_eq!(symbol.as_str(), "PQL");
        Ok(())
    }

    #[test]
    fn estimates_limit_order_notional() -> CoreResult<()> {
        let instrument = Instrument::polish_equity(Symbol::new("pql")?, Venue::GpwMainMarket);
        let order = Order::limit(
            ClientOrderId::new("paper-1")?,
            instrument,
            Side::Buy,
            Quantity::new(Decimal::new(10, 0))?,
            Price::pln(Decimal::new(1250, 2))?,
            TimeInForce::Day,
            Utc::now(),
        );

        let notional = order.estimated_notional();
        assert_eq!(
            notional.map(|value| value.amount()),
            Some(Decimal::new(12500, 2))
        );
        Ok(())
    }
}
