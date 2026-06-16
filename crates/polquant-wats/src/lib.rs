//! GPW WATS readiness stubs.

#![forbid(unsafe_code)]

use polquant_core::Venue;

/// WATS readiness errors.
#[derive(Debug, thiserror::Error)]
pub enum WatsError {
    /// Live sessions are disabled in the current public scaffold.
    #[error("live WATS sessions are disabled in this scaffold")]
    LiveSessionsDisabled,
    /// WATS protocol support has not been implemented.
    #[error("WATS protocol support is not implemented")]
    NotImplemented,
}

/// Configuration placeholder for future WATS adapters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WatsReadinessConfig {
    /// Target Polish venue.
    pub venue: Venue,
    /// Explicit live-session switch. It is false by default.
    pub enable_live_sessions: bool,
}

impl WatsReadinessConfig {
    /// Paper-only readiness configuration.
    #[must_use]
    pub fn paper_only() -> Self {
        Self {
            venue: Venue::GpwMainMarket,
            enable_live_sessions: false,
        }
    }
}

/// Future adapter boundary for WATS sessions.
pub trait WatsAdapter {
    /// Attempts to start a WATS session.
    fn start_session(&self) -> Result<(), WatsError>;
}

/// Stub adapter that intentionally refuses live session startup.
#[derive(Debug, Clone, Copy)]
pub struct StubWatsAdapter {
    config: WatsReadinessConfig,
}

impl StubWatsAdapter {
    /// Creates a stub adapter from readiness config.
    #[must_use]
    pub fn new(config: WatsReadinessConfig) -> Self {
        Self { config }
    }
}

impl WatsAdapter for StubWatsAdapter {
    fn start_session(&self) -> Result<(), WatsError> {
        if !self.config.enable_live_sessions {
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
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stub_refuses_live_startup_by_default() {
        let adapter = StubWatsAdapter::new(WatsReadinessConfig::paper_only());

        assert!(matches!(
            adapter.start_session(),
            Err(WatsError::LiveSessionsDisabled)
        ));
    }
}
