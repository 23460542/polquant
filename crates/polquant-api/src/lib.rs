//! Shared API DTOs for `polquant` applications.

#![forbid(unsafe_code)]

pub mod research;

use chrono::{DateTime, Utc};
use polquant_core::{
    Bar, DataRegime, Instrument, OrderBookLevel, PortfolioSnapshot, Price, Quantity, Venue,
};
use polquant_observability::{AuditEvent, MetricsSnapshot};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Health/status response for user-facing apps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HealthResponse {
    /// Service status.
    pub status: String,
    /// Current trading mode.
    pub mode: String,
    /// Market scope.
    pub market_scope: Vec<Venue>,
    /// Whether live trading is enabled.
    pub live_trading_enabled: bool,
    /// Response timestamp.
    pub generated_at: DateTime<Utc>,
}

/// Builds the default health response.
#[must_use]
pub fn health_response() -> HealthResponse {
    HealthResponse {
        status: "ok".to_string(),
        mode: "paper".to_string(),
        market_scope: vec![Venue::GpwMainMarket, Venue::NewConnect, Venue::Catalyst],
        live_trading_enabled: false,
        generated_at: Utc::now(),
    }
}

/// Instruments response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstrumentsResponse {
    /// Loaded instruments.
    pub instruments: Vec<Instrument>,
}

/// Dashboard build and runtime metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DashboardBuildInfoResponse {
    /// Application version.
    pub version: String,
    /// Git commit SHA when available at build/runtime.
    pub git_sha: Option<String>,
    /// Active data mode.
    pub data_mode: String,
    /// Storage backend label.
    pub storage_backend: String,
    /// Dashboard asset build timestamp or bundled marker.
    pub dashboard_build: String,
}

/// Data-source provenance shown in the dashboard.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DataSourceSummary {
    /// Stable source identifier.
    pub source_id: String,
    /// Machine-readable source type.
    pub source_type: String,
    /// Reader-facing label.
    pub label: String,
    /// Source URL or documentation URL.
    pub provenance_url: Option<String>,
    /// Reader-facing data mode.
    pub data_mode: String,
    /// Number of normalized records.
    pub record_count: usize,
    /// Import or load timestamp.
    pub imported_at: DateTime<Utc>,
    /// Important limitations.
    pub notes: Option<String>,
}

/// Data sources response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DataSourcesResponse {
    /// Known sources, newest first.
    pub sources: Vec<DataSourceSummary>,
}

/// Stooq import request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StooqImportRequest {
    /// Venue-local symbols.
    pub symbols: Vec<String>,
    /// Optional inclusive start date as YYYY-MM-DD.
    pub from: Option<String>,
    /// Optional inclusive end date as YYYY-MM-DD.
    pub to: Option<String>,
    /// Optional map from venue-local symbol to Stooq provider ticker.
    #[serde(default)]
    pub symbol_map: Option<BTreeMap<String, String>>,
}

/// Stooq import response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StooqImportResponse {
    /// Imported source.
    pub source: DataSourceSummary,
    /// Number of instruments imported.
    pub instruments_imported: usize,
    /// Number of bars imported.
    pub bars_imported: usize,
    /// Non-fatal warnings.
    pub warnings: Vec<String>,
}

/// Bars response for one symbol.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BarsResponse {
    /// Requested symbol.
    pub symbol: String,
    /// Matching daily bars.
    pub bars: Vec<Bar>,
}

/// API order summary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OrderSummary {
    /// Client order id.
    pub order_id: String,
    /// Symbol.
    pub symbol: String,
    /// Side.
    pub side: String,
    /// Requested quantity.
    pub quantity: Quantity,
    /// Optional limit price.
    pub limit_price: Option<Price>,
    /// Current status.
    pub status: String,
    /// Filled quantity.
    pub filled_quantity: String,
    /// Last update timestamp.
    pub updated_at: DateTime<Utc>,
}

/// Orders response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OrdersResponse {
    /// Orders known to the dashboard server.
    pub orders: Vec<OrderSummary>,
}

/// API signal summary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SignalSummary {
    /// Strategy name.
    pub strategy_name: String,
    /// Symbol.
    pub symbol: String,
    /// Signal kind.
    pub kind: String,
    /// Numeric score as a string to preserve decimal precision.
    pub score: String,
    /// Optional rank.
    pub rank: Option<usize>,
    /// Optional sector.
    pub sector: Option<String>,
    /// Signal reason.
    pub reason: String,
    /// Generated timestamp.
    pub generated_at: DateTime<Utc>,
    /// Data regime.
    pub data_regime: DataRegime,
}

/// Signals response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SignalsResponse {
    /// Strategy and watchlist signals.
    pub signals: Vec<SignalSummary>,
}

/// Portfolio response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortfolioResponse {
    /// Portfolio snapshot.
    pub snapshot: PortfolioSnapshot,
    /// Risk mode shown in the dashboard.
    pub risk_mode: String,
    /// Whether the kill switch is enabled.
    pub kill_switch_enabled: bool,
}

/// Sample strategy names supported by the dashboard backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum SampleStrategy {
    /// WIG20-style long-only momentum.
    #[default]
    Wig20Momentum,
    /// Sector-neutral relative strength.
    SectorNeutralRelativeStrength,
    /// Event-volume breakout watchlist.
    EventVolumeBreakout,
}

/// Backtest run request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct BacktestRunRequest {
    /// Strategy to run.
    #[serde(default)]
    pub strategy: SampleStrategy,
}

/// Backtest run response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BacktestRunResponse {
    /// Backtest id.
    pub id: String,
    /// Selected strategy.
    pub strategy: SampleStrategy,
    /// Run status.
    pub status: String,
    /// Compact report summary.
    pub summary: BacktestSummary,
}

/// Compact backtest summary for dashboard cards.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BacktestSummary {
    /// Strategy name.
    pub strategy_name: String,
    /// Total return.
    pub total_return: f64,
    /// Max drawdown.
    pub max_drawdown: f64,
    /// Orders submitted.
    pub orders_submitted: usize,
    /// Orders filled.
    pub orders_filled: usize,
    /// Number of emitted strategy signals.
    pub signals: usize,
}

/// Stored backtest response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BacktestResultResponse {
    /// Backtest id.
    pub id: String,
    /// Selected strategy.
    pub strategy: SampleStrategy,
    /// Run status.
    pub status: String,
    /// Compact report summary.
    pub summary: BacktestSummary,
    /// Full serialized performance report.
    pub report: serde_json::Value,
    /// Completion timestamp.
    pub completed_at: DateTime<Utc>,
}

/// WATS readiness monitor response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatsReadinessResponse {
    /// Current data regime.
    pub current_data_regime: DataRegime,
    /// Session id.
    pub session_id: String,
    /// Reference data version.
    pub reference_data_version: String,
    /// Market data status.
    pub market_data_status: String,
    /// Order gateway status.
    pub order_gateway_status: String,
    /// Drop-copy status.
    pub drop_copy_status: String,
    /// Risk gateway status.
    pub risk_gateway_status: String,
    /// Last snapshot timestamp.
    pub last_snapshot_time: DateTime<Utc>,
    /// Last incremental event timestamp.
    pub last_incremental_event_time: DateTime<Utc>,
    /// Gap/recovery status.
    pub gap_recovery_status: String,
    /// Kill switch status.
    pub kill_switch_status: String,
}

/// Recent audit events response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AuditEventsResponse {
    /// Recent structured audit events.
    pub events: Vec<AuditEvent>,
}

/// Metrics response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MetricsResponse {
    /// Current metrics snapshot.
    pub metrics: MetricsSnapshot,
}

/// Order-book view for the dashboard.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrderBookResponse {
    /// Symbol.
    pub symbol: String,
    /// Bid levels.
    pub bids: Vec<OrderBookLevel>,
    /// Ask levels.
    pub asks: Vec<OrderBookLevel>,
    /// Generated timestamp.
    pub generated_at: DateTime<Utc>,
    /// Data regime.
    pub data_regime: DataRegime,
}

/// WebSocket market-data payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarketDataStreamMessage {
    /// Symbol.
    pub symbol: String,
    /// Last price.
    pub price: Price,
    /// Last quantity or bar volume.
    pub quantity: Quantity,
    /// Event timestamp.
    pub event_time: DateTime<Utc>,
    /// Data regime.
    pub data_regime: DataRegime,
}

/// WebSocket message wrapper.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StreamEnvelope<T> {
    /// Stream name.
    pub stream: String,
    /// Sequence number.
    pub sequence: u64,
    /// Payload.
    pub payload: T,
}

/// Generic API error response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorResponse {
    /// Stable error code.
    pub code: String,
    /// Human-readable error.
    pub error: String,
    /// Human-readable error, preferred by newer clients.
    pub message: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn health_response_is_paper_only() {
        let response = health_response();

        assert_eq!(response.status, "ok");
        assert!(!response.live_trading_enabled);
    }

    #[test]
    fn backtest_request_defaults_to_momentum() -> Result<(), Box<dyn std::error::Error>> {
        let request: BacktestRunRequest = serde_json::from_str("{}")?;

        assert_eq!(request.strategy, SampleStrategy::Wig20Momentum);
        Ok(())
    }
}
