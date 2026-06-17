//! Native binary gateway boundary.
//!
//! Real native binary packet encoding/decoding belongs here later after GPW WATS
//! specifications are available to the implementer.

use crate::{WatsError, WatsGatewayStatus, WatsResult, WatsSessionEvent, WatsSessionLifecycle};
use async_trait::async_trait;

/// Non-networking native gateway placeholder.
#[derive(Debug, Clone, Default)]
pub struct NativeGatewayBoundary;

#[async_trait]
impl WatsSessionLifecycle for NativeGatewayBoundary {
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
