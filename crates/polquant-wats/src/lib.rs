//! Adapter boundaries for future GPW WATS support.
//!
//! This crate deliberately contains no production WATS connectivity, no
//! proprietary credentials, and no protocol parsing. Real WATS specifications
//! should be implemented later inside the gateway modules behind the traits
//! defined here. The runnable code today is deterministic mock behavior only.

#![forbid(unsafe_code)]

pub mod drop_copy;
pub mod fix_gateway;
pub mod market_data;
pub mod mock;
pub mod native_gateway;
pub mod readiness;
pub mod reference_data;
pub mod risk_gateway;
pub mod session;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use polquant_core::{
    DataRegime, ExecutionReport, OrderId, OrderRequest, ReferenceDataSnapshot, SessionId, Venue,
};
use serde::{Deserialize, Serialize};

/// WATS-related result alias.
pub type WatsResult<T> = Result<T, WatsError>;

/// WATS readiness errors.
#[derive(Debug, thiserror::Error)]
pub enum WatsError {
    /// Live sessions are disabled in the current public scaffold.
    #[error("live WATS sessions are disabled in this scaffold")]
    LiveSessionsDisabled,

    /// WATS protocol support has not been implemented.
    #[error("WATS protocol support is not implemented")]
    NotImplemented,

    /// Real network connectivity is intentionally unavailable.
    #[error("real WATS network connectivity is not implemented in this scaffold")]
    NoNetworkConnectivity,

    /// Gateway is not running.
    #[error("gateway is not running")]
    GatewayNotRunning,

    /// A deterministic mock replay has no more events.
    #[error("mock replay has no more events")]
    EndOfReplay,

    /// Core domain validation failed.
    #[error(transparent)]
    Core(#[from] polquant_core::CoreError),

    /// Market-data engine rejected an event.
    #[error(transparent)]
    MarketData(#[from] polquant_md::MarketDataError),

    /// Paper OMS rejected a mock submission.
    #[error(transparent)]
    Oms(#[from] polquant_oms::OmsError),
}

/// Environment targeted by a WATS adapter.
///
/// `Prod` exists so code can represent production intent, but this crate does
/// not open production connections.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum WatsEnvironment {
    /// Deterministic local mock.
    Mock,
    /// External user acceptance testing.
    EUAT,
    /// Pre-production environment.
    PreProd,
    /// Production environment.
    Prod,
}

/// Protocol family expected behind a gateway boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum WatsProtocol {
    /// FIX 5.0 SP2 order-entry style boundary.
    Fix50Sp2,
    /// Native binary protocol boundary.
    NativeBinary,
    /// Market-data protocol boundary.
    MarketData,
    /// Drop-copy protocol boundary.
    DropCopy,
    /// Risk-control gateway boundary.
    Risk,
}

/// WATS-style technical and business session event.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum WatsSessionEvent {
    /// Technical session begins.
    StartOfTechnicalSession,
    /// Initial reference data download starts.
    InitialReferenceDataStart,
    /// Initial reference data download ends.
    InitialReferenceDataEnd,
    /// Next-session reference data download starts.
    NextSessionReferenceDataStart,
    /// Next-session reference data download ends.
    NextSessionReferenceDataEnd,
    /// Technical session ends.
    EndOfTechnicalSession,
    /// Business session begins.
    BusinessSessionStart,
    /// Business session ends.
    BusinessSessionEnd,
    /// Session restarts.
    SessionRestart,
}

/// Gateway lifecycle status.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum WatsGatewayStatus {
    /// Gateway is disconnected.
    Disconnected,
    /// Gateway is starting.
    Starting,
    /// Gateway is running.
    Running,
    /// Gateway is recovering state.
    Recovering,
    /// Gateway stopped cleanly.
    Stopped,
    /// Gateway failed.
    Failed {
        /// Failure reason.
        reason: String,
    },
}

/// Monotonic sequence number used by normalized WATS mock messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct WatsSequenceNumber(u64);

impl WatsSequenceNumber {
    /// Creates a non-zero sequence number.
    pub fn new(value: u64) -> WatsResult<Self> {
        if value == 0 {
            return Err(WatsError::Core(
                polquant_core::CoreError::InvalidIdentifier {
                    field: "wats_sequence_number",
                    value: value.to_string(),
                },
            ));
        }
        Ok(Self(value))
    }

    /// Returns the raw sequence value.
    #[must_use]
    pub fn value(self) -> u64 {
        self.0
    }
}

/// Public, non-secret connection intent.
///
/// This type intentionally has no credentials, hostnames, ports, certificates,
/// or undocumented protocol fields.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatsConnectionConfig {
    /// Environment intent.
    pub environment: WatsEnvironment,
    /// Protocol boundary.
    pub protocol: WatsProtocol,
    /// Venue scope.
    pub venue: Venue,
    /// Data regime carried through normalized events.
    pub data_regime: DataRegime,
    /// Optional session identifier.
    pub session_id: Option<SessionId>,
    /// Human-readable label for logs and mock fixtures.
    pub connection_label: String,
}

impl WatsConnectionConfig {
    /// Creates a deterministic mock config for a protocol.
    pub fn mock(protocol: WatsProtocol, data_regime: DataRegime) -> WatsResult<Self> {
        Ok(Self {
            environment: WatsEnvironment::Mock,
            protocol,
            venue: Venue::GPWMain,
            data_regime,
            session_id: Some(SessionId::new("WATS-MOCK-SESSION")?),
            connection_label: "mock-wats".to_string(),
        })
    }
}

/// Non-proprietary message envelope for mock and future adapter output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatsMessageEnvelope {
    /// Environment where the message was observed.
    pub environment: WatsEnvironment,
    /// Protocol boundary.
    pub protocol: WatsProtocol,
    /// Optional session identifier.
    pub session_id: Option<SessionId>,
    /// Optional sequence number.
    pub sequence_number: Option<WatsSequenceNumber>,
    /// Message type label.
    pub message_type: String,
    /// Data regime.
    pub data_regime: DataRegime,
    /// Observation timestamp.
    pub received_at: DateTime<Utc>,
    /// Safe mock payload description; never credentials or proprietary packets.
    pub payload: String,
}

/// Normalized reject reason for mock WATS gateways.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum WatsRejectReason {
    /// Message or request was invalid.
    InvalidRequest {
        /// Human-readable reason.
        reason: String,
    },
    /// Gateway session was not open.
    SessionClosed,
    /// Risk check failed.
    RiskRejected {
        /// Human-readable reason.
        reason: String,
    },
    /// Feature is outside this public scaffold.
    Unsupported {
        /// Human-readable reason.
        reason: String,
    },
    /// Unknown mock rejection.
    Unknown {
        /// Human-readable reason.
        reason: String,
    },
}

/// Future adapter boundary for WATS session lifecycle.
#[async_trait]
pub trait WatsSessionLifecycle {
    /// Starts a session and returns lifecycle events emitted by the gateway.
    async fn start_session(&mut self) -> WatsResult<Vec<WatsSessionEvent>>;

    /// Stops a session and returns lifecycle events emitted by the gateway.
    async fn stop_session(&mut self) -> WatsResult<Vec<WatsSessionEvent>>;

    /// Current gateway status.
    fn status(&self) -> WatsGatewayStatus;
}

/// Future adapter boundary for WATS market data.
#[async_trait]
pub trait WatsMarketDataGateway: WatsSessionLifecycle + Send {
    /// Returns reference data for the gateway's current session/regime.
    async fn reference_data(&self) -> WatsResult<ReferenceDataSnapshot>;

    /// Returns the next deterministic or adapter-normalized market-data event.
    async fn next_market_data_event(
        &mut self,
    ) -> WatsResult<Option<market_data::WatsMarketDataMessage>>;
}

/// Future adapter boundary for order entry.
#[async_trait]
pub trait WatsOrderGateway: WatsSessionLifecycle + Send {
    /// Submits an order request.
    async fn submit_order(
        &mut self,
        order: OrderRequest,
    ) -> WatsResult<mock::WatsOrderGatewayEvent>;

    /// Cancels an order request.
    async fn cancel_order(&mut self, order_id: &OrderId)
        -> WatsResult<mock::WatsOrderGatewayEvent>;
}

/// Future adapter boundary for drop-copy execution reports.
#[async_trait]
pub trait WatsDropCopyGateway: WatsSessionLifecycle + Send {
    /// Returns execution reports available from the gateway.
    async fn execution_reports(&mut self) -> WatsResult<Vec<ExecutionReport>>;
}

/// Future adapter boundary for exchange-side risk checks.
#[async_trait]
pub trait WatsRiskGateway: WatsSessionLifecycle + Send {
    /// Checks an order and returns a rejection reason if the request should fail.
    async fn check_order(&self, order: &OrderRequest) -> WatsResult<Option<WatsRejectReason>>;
}

/// Future adapter boundary for reference data.
#[async_trait]
pub trait WatsReferenceDataGateway: WatsSessionLifecycle + Send {
    /// Returns reference data for the gateway's current session/regime.
    async fn reference_data_snapshot(&self) -> WatsResult<ReferenceDataSnapshot>;
}

/// Configuration placeholder retained from the initial scaffold.
pub type WatsReadinessConfig = WatsConnectionConfig;

/// Future adapter boundary retained from the initial scaffold.
pub trait WatsAdapter {
    /// Attempts to start a WATS session.
    fn start_session(&self) -> Result<(), WatsError>;
}

/// Stub adapter that intentionally refuses live session startup.
#[derive(Debug, Clone)]
pub struct StubWatsAdapter {
    config: WatsConnectionConfig,
}

impl StubWatsAdapter {
    /// Creates a stub adapter from readiness config.
    #[must_use]
    pub fn new(config: WatsConnectionConfig) -> Self {
        Self { config }
    }
}

impl WatsAdapter for StubWatsAdapter {
    fn start_session(&self) -> Result<(), WatsError> {
        if self.config.environment != WatsEnvironment::Mock {
            return Err(WatsError::LiveSessionsDisabled);
        }
        Err(WatsError::NotImplemented)
    }
}

/// Public assumptions recorded by the initial scaffold.
#[must_use]
pub fn readiness_assumptions() -> &'static [&'static str] {
    &[
        "WATS credentials must be injected at runtime, never committed.",
        "Protocol handling belongs behind a dedicated adapter boundary.",
        "Paper trading must remain independent of WATS availability.",
        "The current crate contains deterministic mock gateways only.",
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::{MockWatsMarketDataGateway, MockWatsOrderGateway};
    use chrono::Utc;
    use polquant_core::{ClientOrderId, Order, Price, Quantity, Side, Symbol, TimeInForce};
    use polquant_md::{MarketDataEffect, MarketDataEngine};
    use polquant_oms::PaperOms;
    use polquant_risk::{RiskEngine, RiskLimits};
    use rust_decimal::Decimal;

    #[tokio::test]
    async fn mock_market_data_gateway_drives_md_engine() -> Result<(), Box<dyn std::error::Error>> {
        let gateway = MockWatsMarketDataGateway::standard_fixture()?;
        let mut engine = MarketDataEngine::new();
        let effects = gateway.replay_into_engine(&mut engine)?;

        assert!(effects
            .iter()
            .any(|effect| matches!(effect, MarketDataEffect::BarUpdated(_))));
        assert!(engine.bbo(&gateway.instrument_id()).is_ok());
        assert!(!engine.bars().is_empty());
        Ok(())
    }

    #[tokio::test]
    async fn mock_order_gateway_can_drive_paper_oms() -> Result<(), Box<dyn std::error::Error>> {
        let mut gateway = MockWatsOrderGateway::new(WatsConnectionConfig::mock(
            WatsProtocol::Fix50Sp2,
            DataRegime::WatsRehearsal,
        )?);
        gateway.start_session().await?;
        let risk = RiskEngine::new(RiskLimits::pln_single_order_limit(Decimal::new(10_000, 0)));
        let mut oms = PaperOms::new(risk);
        let instrument =
            polquant_core::Instrument::polish_equity(Symbol::new("PKO")?, Venue::GpwMainMarket);
        let order = Order::limit(
            ClientOrderId::new("mock-order-1")?,
            instrument,
            Side::Buy,
            Quantity::new(Decimal::new(10, 0))?,
            Price::pln(Decimal::new(100, 0))?,
            TimeInForce::Day,
            Utc::now(),
        );

        let (receipt, event) = gateway.submit_to_paper_oms(&mut oms, order)?;

        assert!(matches!(
            receipt.status,
            polquant_oms::OrderStatus::Accepted
        ));
        assert!(matches!(event, mock::WatsOrderGatewayEvent::Accepted(_)));
        assert_eq!(oms.orders().len(), 1);
        Ok(())
    }

    #[tokio::test]
    async fn mock_order_gateway_has_deterministic_lifecycle(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let mut gateway = MockWatsOrderGateway::new(WatsConnectionConfig::mock(
            WatsProtocol::Fix50Sp2,
            DataRegime::WatsRehearsal,
        )?);

        let events = gateway.start_session().await?;

        assert_eq!(
            events,
            vec![
                WatsSessionEvent::StartOfTechnicalSession,
                WatsSessionEvent::InitialReferenceDataStart,
                WatsSessionEvent::InitialReferenceDataEnd,
                WatsSessionEvent::BusinessSessionStart,
            ]
        );
        assert_eq!(gateway.status(), WatsGatewayStatus::Running);
        Ok(())
    }

    #[test]
    fn cutover_fixture_contains_required_scenarios() -> Result<(), Box<dyn std::error::Error>> {
        let fixture = mock::july_2026_migration_cutover_fixture()?;

        assert!(fixture
            .events()
            .iter()
            .any(|event| event.data_regime() == DataRegime::PreWats));
        assert!(fixture
            .events()
            .iter()
            .any(|event| event.data_regime() == DataRegime::WatsRehearsal));
        assert!(fixture
            .events()
            .iter()
            .any(|event| event.data_regime() == DataRegime::PostWats));
        assert!(fixture.has_session_restart());
        assert!(fixture.has_missing_incremental_scenario());
        Ok(())
    }
}
