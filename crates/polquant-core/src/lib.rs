//! Core domain types for the Polish-markets `polquant` workspace.
//!
//! This crate models instruments, reference data, market data, orders, execution
//! reports, portfolios, risk limits, and strategy signals without assuming a
//! broker, exchange session implementation, or data vendor. Polish/WSE-specific
//! concepts such as GPW venues, MICs, market segments, and the WATS transition
//! are represented as typed data so adapters can be added outside this crate.

#![forbid(unsafe_code)]

use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::fmt::{Display, Formatter};

/// Core domain errors shared by higher-level crates.
#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    /// An identifier-like field was empty after trimming.
    #[error("{field} cannot be empty")]
    EmptyIdentifier {
        /// Name of the invalid field.
        field: &'static str,
    },

    /// An identifier did not match the domain-specific format.
    #[error("{field} has invalid value `{value}`")]
    InvalidIdentifier {
        /// Name of the invalid field.
        field: &'static str,
        /// Invalid value.
        value: String,
    },

    /// An ISIN failed structure or checksum validation.
    #[error("invalid ISIN `{value}`")]
    InvalidIsin {
        /// Invalid ISIN value.
        value: String,
    },

    /// A decimal quantity was zero or negative.
    #[error("{field} must be positive, got {value}")]
    NonPositiveDecimal {
        /// Name of the invalid field.
        field: &'static str,
        /// Invalid value.
        value: Decimal,
    },

    /// Calendar date could not be constructed.
    #[error("invalid trading date {year:04}-{month:02}-{day:02}")]
    InvalidTradingDate {
        /// Year component.
        year: i32,
        /// Month component.
        month: u32,
        /// Day component.
        day: u32,
    },
}

/// Result alias for core operations.
pub type CoreResult<T> = Result<T, CoreError>;

macro_rules! string_id_type {
    ($name:ident, $field:literal, $doc:literal) => {
        #[doc = $doc]
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        pub struct $name(String);

        impl $name {
            /// Creates a non-empty identifier.
            pub fn new(value: impl Into<String>) -> CoreResult<Self> {
                let identifier = value.into().trim().to_string();
                if identifier.is_empty() {
                    return Err(CoreError::EmptyIdentifier { field: $field });
                }
                Ok(Self(identifier))
            }

            /// Returns the identifier as a string slice.
            #[must_use]
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl Display for $name {
            fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
                formatter.write_str(self.as_str())
            }
        }

        impl AsRef<str> for $name {
            fn as_ref(&self) -> &str {
                self.as_str()
            }
        }
    };
}

string_id_type!(
    InstrumentId,
    "instrument_id",
    "Stable provider-neutral instrument identifier used inside polquant."
);
string_id_type!(
    SessionId,
    "session_id",
    "Trading session identifier, independent of any broker or exchange connection."
);
string_id_type!(
    OrderId,
    "order_id",
    "Client-side order identifier used for paper and future adapter workflows."
);
string_id_type!(
    TradeId,
    "trade_id",
    "Trade identifier from normalized market data or paper execution flows."
);
string_id_type!(
    PortfolioId,
    "portfolio_id",
    "Portfolio identifier for paper books, backtests, and risk scopes."
);
string_id_type!(
    StrategyId,
    "strategy_id",
    "Strategy identifier used to attribute signals and order requests."
);

impl PortfolioId {
    /// Default paper portfolio identifier used by local-only OMS defaults.
    #[must_use]
    pub fn paper_default() -> Self {
        Self("paper-default".to_string())
    }
}

/// Backwards-compatible client order identifier name from the initial scaffold.
pub type ClientOrderId = OrderId;

/// Provider-neutral instrument symbol.
///
/// GPW symbols are venue-local identifiers, not data-provider namespaces. The
/// constructor normalizes to uppercase ASCII and allows common market-symbol
/// separators without accepting whitespace.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Symbol(String);

impl Symbol {
    /// Creates a normalized uppercase symbol.
    pub fn new(value: impl Into<String>) -> CoreResult<Self> {
        let symbol = value.into().trim().to_ascii_uppercase();
        if symbol.is_empty() {
            return Err(CoreError::EmptyIdentifier { field: "symbol" });
        }
        if symbol.len() > 32
            || !symbol.chars().all(|character| {
                character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | '_')
            })
        {
            return Err(CoreError::InvalidIdentifier {
                field: "symbol",
                value: symbol,
            });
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

impl AsRef<str> for Symbol {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

/// International Securities Identification Number.
///
/// ISINs are the canonical cross-market security identifiers used in reference
/// data. The constructor validates ISO 6166 shape and check digit so pre-WATS
/// and post-WATS reference records can be joined without relying on provider
/// symbols alone.
#[allow(clippy::upper_case_acronyms)]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ISIN(String);

impl ISIN {
    /// Creates an ISIN after uppercasing and checksum validation.
    pub fn new(value: impl Into<String>) -> CoreResult<Self> {
        let isin = value.into().trim().to_ascii_uppercase();
        if !is_valid_isin(&isin) {
            return Err(CoreError::InvalidIsin { value: isin });
        }
        Ok(Self(isin))
    }

    /// Returns the ISIN as a string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Display for ISIN {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl AsRef<str> for ISIN {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

/// Market Identifier Code.
///
/// MICs such as `XWAR` identify trading venues in ISO 10383 reference data.
/// They are modeled independently of `Venue` so future WATS, vendor, and
/// backtest adapters can preserve the raw venue code.
#[allow(clippy::upper_case_acronyms)]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct MIC(String);

impl MIC {
    /// Creates a four-character uppercase MIC.
    pub fn new(value: impl Into<String>) -> CoreResult<Self> {
        let mic = value.into().trim().to_ascii_uppercase();
        if mic.len() != 4
            || !mic
                .chars()
                .all(|character| character.is_ascii_alphanumeric())
        {
            return Err(CoreError::InvalidIdentifier {
                field: "mic",
                value: mic,
            });
        }
        Ok(Self(mic))
    }

    /// Returns the MIC as a string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Display for MIC {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl AsRef<str> for MIC {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

/// Polish market segment classification.
///
/// Segments are kept separate from venues because GPW family venues may host
/// multiple instrument groups and different trading models.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MarketSegment {
    /// GPW main-list cash equities and related instruments.
    MainMarket,
    /// NewConnect growth market.
    NewConnect,
    /// Catalyst debt market.
    Catalyst,
    /// BondSpot market.
    BondSpot,
    /// Derivatives segment.
    Derivatives,
    /// Index/reference segment.
    Indices,
    /// Segment is unavailable or not normalized yet.
    Unknown,
}

/// Exchange or market venue in the Polish-market scope.
#[allow(clippy::upper_case_acronyms)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Venue {
    /// Warsaw Stock Exchange main market.
    GPWMain,
    /// NewConnect alternative market.
    NewConnect,
    /// Catalyst bond market.
    Catalyst,
    /// BondSpot market.
    BondSpot,
    /// Unknown or not-yet-normalized venue.
    Unknown,
}

impl Venue {
    /// Legacy variant name retained for the initial scaffold's callers.
    #[allow(non_upper_case_globals)]
    pub const GpwMainMarket: Self = Self::GPWMain;

    /// Returns the default MIC normally associated with the venue.
    #[must_use]
    pub fn default_mic(self) -> MIC {
        let mic = match self {
            Self::GPWMain | Self::NewConnect | Self::Catalyst => "XWAR",
            Self::BondSpot => "BOSP",
            Self::Unknown => "XWAR",
        };
        MIC(mic.to_string())
    }
}

impl Display for Venue {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        let value = match self {
            Self::GPWMain => "GPW_MAIN",
            Self::NewConnect => "NEW_CONNECT",
            Self::Catalyst => "CATALYST",
            Self::BondSpot => "BOND_SPOT",
            Self::Unknown => "UNKNOWN",
        };
        formatter.write_str(value)
    }
}

/// Tradable instrument type.
#[allow(clippy::upper_case_acronyms)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum InstrumentType {
    /// Ordinary share or other equity.
    Equity,
    /// Exchange-traded fund.
    ETF,
    /// Exchange-traded commodity.
    ETC,
    /// Exchange-traded note.
    ETN,
    /// Futures contract.
    Future,
    /// Option contract.
    Option,
    /// Bond or other debt security.
    Bond,
    /// Index level or index-like reference instrument.
    Index,
    /// Warrant.
    Warrant,
    /// Certificate.
    Certificate,
    /// Unknown or not-yet-normalized instrument type.
    Unknown,
}

/// Trading phase for a Polish-market instrument or order book.
///
/// GPW trading days include auction and continuous phases. Capturing phase in
/// the core model lets strategies distinguish auction prints from continuous
/// trading without depending on a specific WATS or vendor feed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TradingPhase {
    /// Market is closed.
    Closed,
    /// Pre-open order collection.
    PreOpen,
    /// Opening auction.
    OpeningAuction,
    /// Continuous trading.
    Continuous,
    /// Closing auction.
    ClosingAuction,
    /// Post-trading phase.
    PostTrading,
    /// Trading halted.
    Halted,
    /// Instrument suspended.
    Suspended,
    /// Unknown or not-yet-normalized phase.
    Unknown,
}

/// Currency supported by Polish-market data and portfolios.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Currency {
    /// Polish zloty.
    Pln,
    /// Euro.
    Eur,
    /// US dollar.
    Usd,
    /// Swiss franc.
    Chf,
    /// British pound.
    Gbp,
    /// Unknown or not-yet-normalized currency.
    Unknown,
}

impl Display for Currency {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        let value = match self {
            Self::Pln => "PLN",
            Self::Eur => "EUR",
            Self::Usd => "USD",
            Self::Chf => "CHF",
            Self::Gbp => "GBP",
            Self::Unknown => "UNKNOWN",
        };
        formatter.write_str(value)
    }
}

/// Positive price with currency.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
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

/// Positive quantity used for order, trade, and order-book sizes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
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

/// Monetary amount in a currency.
///
/// Unlike prices and tradable quantities, money can be negative for cash,
/// realized PnL, or risk drawdown accounting.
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

/// Trading date in the venue's trading calendar.
///
/// This is intentionally distinct from UTC timestamps because WSE trading
/// sessions and corporate actions are usually keyed by local trading date.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct TradingDate(NaiveDate);

impl TradingDate {
    /// Creates a trading date from a `chrono` date.
    #[must_use]
    pub fn new(date: NaiveDate) -> Self {
        Self(date)
    }

    /// Creates a trading date from year, month, and day components.
    pub fn from_ymd(year: i32, month: u32, day: u32) -> CoreResult<Self> {
        let date = NaiveDate::from_ymd_opt(year, month, day)
            .ok_or(CoreError::InvalidTradingDate { year, month, day })?;
        Ok(Self(date))
    }

    /// Returns the underlying calendar date.
    #[must_use]
    pub fn as_naive_date(&self) -> NaiveDate {
        self.0
    }
}

impl Display for TradingDate {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        Display::fmt(&self.0, formatter)
    }
}

/// Order side.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Side {
    /// Buy order or buyer-initiated event.
    Buy,
    /// Sell order or seller-initiated event.
    Sell,
}

/// Order type requested by a strategy or user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum OrderType {
    /// Limit order with a bounded price.
    Limit,
    /// Market order.
    Market,
    /// Market-to-limit order.
    MarketToLimit,
    /// Stop order.
    Stop,
    /// Iceberg order with displayed quantity.
    Iceberg,
}

/// Backwards-compatible order kind name from the initial scaffold.
pub type OrderKind = OrderType;

/// Time-in-force policy.
#[allow(clippy::upper_case_acronyms)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TimeInForce {
    /// Valid for the trading day.
    Day,
    /// Good-till-date.
    GTD,
    /// Good-till-cancelled.
    GTC,
    /// Good-till-time.
    GTT,
    /// Immediate-or-cancel.
    IOC,
    /// Fill-or-kill.
    FOK,
    /// Valid for auction.
    VFA,
    /// Valid for closing auction.
    VFC,
}

impl TimeInForce {
    /// Legacy immediate-or-cancel variant name retained for existing callers.
    #[allow(non_upper_case_globals)]
    pub const Ioc: Self = Self::IOC;
    /// Legacy fill-or-kill variant name retained for existing callers.
    #[allow(non_upper_case_globals)]
    pub const Fok: Self = Self::FOK;
    /// Legacy good-till-cancelled variant name retained for existing callers.
    #[allow(non_upper_case_globals)]
    pub const Gtc: Self = Self::GTC;
}

/// Normalized order lifecycle status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum OrderStatus {
    /// Order request has been created but not acknowledged.
    PendingNew,
    /// Order has been accepted.
    New,
    /// Order has partially filled.
    PartiallyFilled,
    /// Order has fully filled.
    Filled,
    /// Cancellation is pending.
    PendingCancel,
    /// Order has been cancelled.
    Cancelled,
    /// Replacement is pending.
    PendingReplace,
    /// Order has been rejected.
    Rejected,
    /// Order expired.
    Expired,
    /// Order is suspended.
    Suspended,
    /// Unknown or not-yet-normalized status.
    Unknown,
}

/// Liquidity attribution for trades and execution reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LiquidityFlag {
    /// Added displayed liquidity.
    Added,
    /// Removed displayed liquidity.
    Removed,
    /// Auction or uncrossing liquidity.
    Auction,
    /// Cross or negotiated print.
    Cross,
    /// Unknown or unavailable attribution.
    Unknown,
}

/// Data regime for separating pre-WATS, rehearsal, and post-WATS datasets.
///
/// Keeping this flag on reference and market events prevents historical data
/// collected under pre-WATS conventions from being silently mixed with rehearsal
/// or post-WATS feeds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DataRegime {
    /// Data captured before production WATS assumptions apply.
    PreWats,
    /// WATS rehearsal, simulation, or certification data.
    WatsRehearsal,
    /// Data captured after WATS migration.
    PostWats,
    /// Unknown or not-yet-normalized regime.
    Unknown,
}

/// Tradable instrument metadata.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Instrument {
    /// Provider-neutral instrument identifier.
    pub id: InstrumentId,
    /// Exchange-local symbol.
    pub symbol: Symbol,
    /// Cross-market security identifier, when available.
    pub isin: Option<ISIN>,
    /// Market Identifier Code.
    pub mic: MIC,
    /// Venue where the instrument trades.
    pub venue: Venue,
    /// Polish market segment.
    pub segment: MarketSegment,
    /// Instrument type.
    pub instrument_type: InstrumentType,
    /// Trading currency.
    pub currency: Currency,
    /// Optional display name.
    pub name: Option<String>,
    /// Optional minimum order quantity.
    pub min_order_quantity: Option<Quantity>,
    /// Optional price tick.
    pub price_tick: Option<Price>,
}

impl Instrument {
    /// Creates an equity-like Polish-market instrument.
    #[must_use]
    pub fn polish_equity(symbol: Symbol, venue: Venue) -> Self {
        let id = InstrumentId(format!("{venue}:{}", symbol.as_str()));
        let segment = match venue {
            Venue::GPWMain => MarketSegment::MainMarket,
            Venue::NewConnect => MarketSegment::NewConnect,
            Venue::Catalyst => MarketSegment::Catalyst,
            Venue::BondSpot => MarketSegment::BondSpot,
            Venue::Unknown => MarketSegment::Unknown,
        };

        Self {
            id,
            symbol,
            isin: None,
            mic: venue.default_mic(),
            venue,
            segment,
            instrument_type: InstrumentType::Equity,
            currency: Currency::Pln,
            name: None,
            min_order_quantity: None,
            price_tick: None,
        }
    }
}

/// Reference data snapshot for a trading universe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReferenceDataSnapshot {
    /// Snapshot identifier.
    pub snapshot_id: String,
    /// Trading date the reference data applies to.
    pub trading_date: TradingDate,
    /// Timestamp when the snapshot was generated or captured.
    pub as_of: DateTime<Utc>,
    /// Data regime separating pre-WATS and WATS-era records.
    pub data_regime: DataRegime,
    /// Instruments included in the snapshot.
    pub instruments: Vec<Instrument>,
    /// Optional source label, such as `mock-fixture`.
    pub source: Option<String>,
}

/// Last-sale trade event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TradeEvent {
    /// Normalized trade identifier.
    pub trade_id: TradeId,
    /// Instrument identifier.
    pub instrument_id: InstrumentId,
    /// Venue-local symbol for display and joins.
    pub symbol: Symbol,
    /// Venue.
    pub venue: Venue,
    /// Optional session identifier.
    pub session_id: Option<SessionId>,
    /// Trading date.
    pub trading_date: TradingDate,
    /// Trade timestamp.
    pub traded_at: DateTime<Utc>,
    /// Trade price.
    pub price: Price,
    /// Trade quantity.
    pub quantity: Quantity,
    /// Optional aggressor side where available.
    pub aggressor_side: Option<Side>,
    /// Liquidity attribution.
    pub liquidity_flag: LiquidityFlag,
    /// Data regime for pre-WATS/post-WATS separation.
    pub data_regime: DataRegime,
}

/// One price level in an order-book snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrderBookLevel {
    /// Level price.
    pub price: Price,
    /// Aggregated displayed quantity.
    pub quantity: Quantity,
    /// Optional number of visible orders at this level.
    pub order_count: Option<u32>,
}

/// Normalized order-book snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrderBookSnapshot {
    /// Instrument identifier.
    pub instrument_id: InstrumentId,
    /// Venue-local symbol.
    pub symbol: Symbol,
    /// Venue.
    pub venue: Venue,
    /// Trading phase at capture time.
    pub trading_phase: TradingPhase,
    /// Bid levels, usually sorted best to worst by adapters.
    pub bids: Vec<OrderBookLevel>,
    /// Ask levels, usually sorted best to worst by adapters.
    pub asks: Vec<OrderBookLevel>,
    /// Capture timestamp.
    pub captured_at: DateTime<Utc>,
    /// Data regime for pre-WATS/post-WATS separation.
    pub data_regime: DataRegime,
}

/// Provider-neutral market-data event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MarketDataEvent {
    /// Trade print.
    Trade(TradeEvent),
    /// Order-book depth snapshot.
    OrderBook(OrderBookSnapshot),
    /// Trading phase update.
    TradingPhase {
        /// Instrument identifier.
        instrument_id: InstrumentId,
        /// Venue-local symbol.
        symbol: Symbol,
        /// New trading phase.
        phase: TradingPhase,
        /// Event timestamp.
        event_time: DateTime<Utc>,
        /// Data regime for pre-WATS/post-WATS separation.
        data_regime: DataRegime,
    },
    /// Reference data update.
    ReferenceData(ReferenceDataSnapshot),
}

impl MarketDataEvent {
    /// Returns the event data regime.
    #[must_use]
    pub fn data_regime(&self) -> DataRegime {
        match self {
            Self::Trade(event) => event.data_regime,
            Self::OrderBook(snapshot) => snapshot.data_regime,
            Self::TradingPhase { data_regime, .. } => *data_regime,
            Self::ReferenceData(snapshot) => snapshot.data_regime,
        }
    }
}

/// Order request emitted by a strategy, user interface, or paper workflow.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrderRequest {
    /// Client-side order identifier.
    pub order_id: OrderId,
    /// Portfolio that owns the order.
    pub portfolio_id: Option<PortfolioId>,
    /// Strategy that generated the order.
    pub strategy_id: Option<StrategyId>,
    /// Instrument to trade.
    pub instrument: Instrument,
    /// Side.
    pub side: Side,
    /// Order type.
    pub order_type: OrderType,
    /// Requested quantity.
    pub quantity: Quantity,
    /// Optional limit price.
    pub limit_price: Option<Price>,
    /// Optional stop trigger price.
    pub stop_price: Option<Price>,
    /// Optional displayed quantity for iceberg-style requests.
    pub display_quantity: Option<Quantity>,
    /// Time-in-force.
    pub time_in_force: TimeInForce,
    /// Optional expiry timestamp for GTD/GTT-style requests.
    pub expires_at: Option<DateTime<Utc>>,
    /// Optional trading session identifier.
    pub session_id: Option<SessionId>,
    /// Submission timestamp.
    pub submitted_at: DateTime<Utc>,
}

impl OrderRequest {
    /// Creates a limit order request.
    #[allow(clippy::too_many_arguments)]
    #[must_use]
    pub fn limit(
        order_id: OrderId,
        instrument: Instrument,
        side: Side,
        quantity: Quantity,
        limit_price: Price,
        time_in_force: TimeInForce,
        submitted_at: DateTime<Utc>,
    ) -> Self {
        Self {
            order_id,
            portfolio_id: None,
            strategy_id: None,
            instrument,
            side,
            order_type: OrderType::Limit,
            quantity,
            limit_price: Some(limit_price),
            stop_price: None,
            display_quantity: None,
            time_in_force,
            expires_at: None,
            session_id: None,
            submitted_at,
        }
    }

    /// Creates a market order request.
    #[must_use]
    pub fn market(
        order_id: OrderId,
        instrument: Instrument,
        side: Side,
        quantity: Quantity,
        time_in_force: TimeInForce,
        submitted_at: DateTime<Utc>,
    ) -> Self {
        Self {
            order_id,
            portfolio_id: None,
            strategy_id: None,
            instrument,
            side,
            order_type: OrderType::Market,
            quantity,
            limit_price: None,
            stop_price: None,
            display_quantity: None,
            time_in_force,
            expires_at: None,
            session_id: None,
            submitted_at,
        }
    }

    /// Conservative notional estimate when a limit price is present.
    #[must_use]
    pub fn estimated_notional(&self) -> Option<Money> {
        self.limit_price.map(|limit_price| {
            Money::new(
                limit_price.value() * self.quantity.units(),
                limit_price.currency(),
            )
        })
    }
}

/// Backwards-compatible order name from the initial scaffold.
pub type Order = OrderRequest;

/// Acknowledgement for an order request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrderAck {
    /// Client-side order identifier.
    pub order_id: OrderId,
    /// Accepted or rejected status.
    pub status: OrderStatus,
    /// Acknowledgement timestamp.
    pub acknowledged_at: DateTime<Utc>,
    /// Optional session identifier.
    pub session_id: Option<SessionId>,
    /// Optional status text.
    pub text: Option<String>,
}

/// Normalized execution report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecutionReport {
    /// Client-side order identifier.
    pub order_id: OrderId,
    /// Optional trade identifier for fill reports.
    pub trade_id: Option<TradeId>,
    /// Instrument identifier.
    pub instrument_id: InstrumentId,
    /// Side.
    pub side: Side,
    /// Current order status.
    pub status: OrderStatus,
    /// Last fill price.
    pub last_price: Option<Price>,
    /// Last fill quantity.
    pub last_quantity: Option<Quantity>,
    /// Cumulative filled quantity, if non-zero or known.
    pub cumulative_quantity: Option<Quantity>,
    /// Remaining quantity, if non-zero or known.
    pub leaves_quantity: Option<Quantity>,
    /// Liquidity attribution for fill reports.
    pub liquidity_flag: LiquidityFlag,
    /// Report timestamp.
    pub reported_at: DateTime<Utc>,
    /// Optional text from the paper or adapter layer.
    pub text: Option<String>,
}

/// Portfolio position.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Position {
    /// Portfolio identifier.
    pub portfolio_id: PortfolioId,
    /// Instrument identifier.
    pub instrument_id: InstrumentId,
    /// Venue-local symbol.
    pub symbol: Symbol,
    /// Signed net quantity. Positive is long; negative is short.
    pub net_quantity: Decimal,
    /// Average entry price when available.
    pub average_price: Option<Price>,
    /// Mark-to-market value.
    pub market_value: Option<Money>,
    /// Realized profit and loss.
    pub realized_pnl: Money,
    /// Unrealized profit and loss.
    pub unrealized_pnl: Money,
}

/// Portfolio snapshot at a point in time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortfolioSnapshot {
    /// Portfolio identifier.
    pub portfolio_id: PortfolioId,
    /// Trading date.
    pub trading_date: TradingDate,
    /// Cash balance.
    pub cash: Money,
    /// Total equity.
    pub equity: Money,
    /// Positions.
    pub positions: Vec<Position>,
    /// Snapshot timestamp.
    pub generated_at: DateTime<Utc>,
}

/// Paper/backtest risk limit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RiskLimit {
    /// Optional portfolio scope.
    pub portfolio_id: Option<PortfolioId>,
    /// Optional strategy scope.
    pub strategy_id: Option<StrategyId>,
    /// Optional instrument scope.
    pub instrument_id: Option<InstrumentId>,
    /// Maximum single-order notional.
    pub max_order_notional: Option<Money>,
    /// Maximum absolute position quantity.
    pub max_position_quantity: Option<Quantity>,
    /// Maximum daily loss.
    pub max_daily_loss: Option<Money>,
}

/// Strategy signal before order construction.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StrategySignal {
    /// Strategy that generated the signal.
    pub strategy_id: StrategyId,
    /// Instrument identifier.
    pub instrument_id: InstrumentId,
    /// Venue-local symbol.
    pub symbol: Symbol,
    /// Suggested side.
    pub side: Side,
    /// Suggested quantity.
    pub quantity: Option<Quantity>,
    /// Optional limit/reference price.
    pub price: Option<Price>,
    /// Confidence score or model strength.
    pub confidence: Option<Decimal>,
    /// Signal timestamp.
    pub generated_at: DateTime<Utc>,
    /// Data regime used by the signal inputs.
    pub data_regime: DataRegime,
    /// Human-readable explanation or model tag.
    pub reason: Option<String>,
}

/// Best bid/ask quote retained for simple examples and adapters.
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
    /// Data regime for pre-WATS/post-WATS separation.
    pub data_regime: DataRegime,
}

/// Last-sale trade retained for simple examples and adapters.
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
    /// Data regime for pre-WATS/post-WATS separation.
    pub data_regime: DataRegime,
}

/// OHLCV bar retained for simple examples and backtests.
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
    /// Data regime for pre-WATS/post-WATS separation.
    pub data_regime: DataRegime,
}

/// Paper execution record retained for simple OMS examples.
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

fn is_valid_isin(value: &str) -> bool {
    if value.len() != 12 {
        return false;
    }

    let mut characters = value.chars();
    let first_two_are_letters = characters
        .by_ref()
        .take(2)
        .all(|character| character.is_ascii_uppercase());
    if !first_two_are_letters {
        return false;
    }

    let body_is_alphanumeric = value
        .chars()
        .take(11)
        .all(|character| character.is_ascii_alphanumeric());
    let has_check_digit = value
        .chars()
        .last()
        .is_some_and(|character| character.is_ascii_digit());
    if !body_is_alphanumeric || !has_check_digit {
        return false;
    }

    let mut expanded = String::with_capacity(24);
    for character in value.chars() {
        if character.is_ascii_digit() {
            expanded.push(character);
        } else if character.is_ascii_uppercase() {
            let numeric = character as u32 - 'A' as u32 + 10;
            expanded.push_str(&numeric.to_string());
        } else {
            return false;
        }
    }

    let checksum: u32 = expanded
        .chars()
        .rev()
        .enumerate()
        .map(|(index, character)| {
            let Some(mut digit) = character.to_digit(10) else {
                return 0;
            };
            if index % 2 == 1 {
                digit *= 2;
            }
            (digit / 10) + (digit % 10)
        })
        .sum();

    checksum.is_multiple_of(10)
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
    fn rejects_invalid_symbols() {
        assert!(matches!(
            Symbol::new("PKO BP"),
            Err(CoreError::InvalidIdentifier { field, .. }) if field == "symbol"
        ));
    }

    #[test]
    fn validates_isin_checksum() -> CoreResult<()> {
        let isin = ISIN::new("PLPKO0000016")?;

        assert_eq!(isin.as_str(), "PLPKO0000016");
        Ok(())
    }

    #[test]
    fn rejects_invalid_isins() {
        for value in ["", "PLPKO0000017", "XX123", "1LPKO0000016", "PLPKO000001X"] {
            assert!(matches!(
                ISIN::new(value),
                Err(CoreError::InvalidIsin { .. })
            ));
        }
    }

    #[test]
    fn rejects_negative_prices() {
        assert!(matches!(
            Price::pln(Decimal::new(-1, 0)),
            Err(CoreError::NonPositiveDecimal { field, .. }) if field == "price"
        ));
    }

    #[test]
    fn rejects_invalid_quantities() {
        for value in [Decimal::ZERO, Decimal::new(-10, 0)] {
            assert!(matches!(
                Quantity::new(value),
                Err(CoreError::NonPositiveDecimal { field, .. }) if field == "quantity"
            ));
        }
    }

    #[test]
    fn estimates_limit_order_notional() -> CoreResult<()> {
        let instrument = Instrument::polish_equity(Symbol::new("pql")?, Venue::GPWMain);
        let order = OrderRequest::limit(
            OrderId::new("paper-1")?,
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

    #[test]
    fn market_events_expose_data_regime() -> CoreResult<()> {
        let event = MarketDataEvent::TradingPhase {
            instrument_id: InstrumentId::new("GPW_MAIN:PQL")?,
            symbol: Symbol::new("PQL")?,
            phase: TradingPhase::Continuous,
            event_time: Utc::now(),
            data_regime: DataRegime::PreWats,
        };

        assert_eq!(event.data_regime(), DataRegime::PreWats);
        Ok(())
    }
}
