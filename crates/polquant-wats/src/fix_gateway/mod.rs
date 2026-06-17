//! FIX gateway boundary.
//!
//! Real FIX 5.0 SP2 message mapping belongs here later, behind the public traits
//! in `polquant-wats`. The current scaffold intentionally opens no connections.

use crate::{WatsError, WatsGatewayStatus, WatsResult, WatsSessionEvent, WatsSessionLifecycle};
use async_trait::async_trait;

/// Non-networking FIX boundary placeholder.
#[derive(Debug, Clone, Default)]
pub struct FixGatewayBoundary;

#[async_trait]
impl WatsSessionLifecycle for FixGatewayBoundary {
    async fn start_session(&mut self) -> WatsResult<Vec<WatsSessionEvent>> {
        Err(WatsError::NoNetworkConnectivity)
    }

    async fn stop_session(&mut self) -> WatsResult<Vec<WatsSessionEvent>> {
        Ok(Vec::new())
    }

    fn status(&self) -> WatsGatewayStatus {
        WatsGatewayStatus::Disconnected
    }
}
