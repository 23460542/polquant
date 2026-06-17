//! Session lifecycle helpers for mock WATS adapters.

use crate::WatsSessionEvent;
use serde::{Deserialize, Serialize};

/// Deterministic session timeline used by mock gateways.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatsSessionTimeline {
    events: Vec<WatsSessionEvent>,
}

impl WatsSessionTimeline {
    /// Standard mock startup sequence.
    #[must_use]
    pub fn standard_startup() -> Self {
        Self {
            events: vec![
                WatsSessionEvent::StartOfTechnicalSession,
                WatsSessionEvent::InitialReferenceDataStart,
                WatsSessionEvent::InitialReferenceDataEnd,
                WatsSessionEvent::BusinessSessionStart,
            ],
        }
    }

    /// Standard mock shutdown sequence.
    #[must_use]
    pub fn standard_shutdown() -> Self {
        Self {
            events: vec![
                WatsSessionEvent::BusinessSessionEnd,
                WatsSessionEvent::EndOfTechnicalSession,
            ],
        }
    }

    /// Exposes the ordered events.
    #[must_use]
    pub fn events(&self) -> &[WatsSessionEvent] {
        &self.events
    }
}
