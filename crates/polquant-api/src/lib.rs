//! Shared API DTOs for `polquant` applications.

#![forbid(unsafe_code)]

use chrono::{DateTime, Utc};
use polquant_core::Venue;
use serde::{Deserialize, Serialize};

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn health_response_is_paper_only() {
        let response = health_response();

        assert_eq!(response.status, "ok");
        assert!(!response.live_trading_enabled);
    }
}
