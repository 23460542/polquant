//! Provider-neutral data traits and fabricated mock data for `polquant`.

#![forbid(unsafe_code)]

use async_trait::async_trait;
use chrono::{DateTime, Duration, TimeZone, Utc};
use polquant_core::{Bar, CoreError, Instrument, Price, Quantity, Symbol, Venue};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use tracing::debug;

/// Data access errors.
#[derive(Debug, thiserror::Error)]
pub enum DataError {
    /// The requested time interval is invalid.
    #[error("history request start must be earlier than end")]
    InvalidInterval,

    /// A synthetic fixture could not be constructed.
    #[error("invalid fixture timestamp")]
    InvalidFixtureTimestamp,

    /// Core domain validation failed.
    #[error(transparent)]
    Core(#[from] CoreError),
}

/// Historical bar request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryRequest {
    /// Requested instrument.
    pub instrument: Instrument,
    /// Inclusive UTC start.
    pub start: DateTime<Utc>,
    /// Exclusive UTC end.
    pub end: DateTime<Utc>,
}

impl HistoryRequest {
    /// Creates a historical bar request.
    pub fn new(
        instrument: Instrument,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
    ) -> Result<Self, DataError> {
        if start >= end {
            return Err(DataError::InvalidInterval);
        }
        Ok(Self {
            instrument,
            start,
            end,
        })
    }
}

/// Provider-neutral historical data access.
#[async_trait]
pub trait MarketDataProvider: Send + Sync {
    /// Human-readable provider name.
    fn name(&self) -> &'static str;

    /// Returns historical bars for the request.
    async fn historical_bars(&self, request: HistoryRequest) -> Result<Vec<Bar>, DataError>;
}

/// In-memory mock data provider backed by fabricated bars.
#[derive(Debug, Clone)]
pub struct MockDataProvider {
    bars: Vec<Bar>,
}

impl MockDataProvider {
    /// Creates a provider from explicit bars.
    #[must_use]
    pub fn new(bars: Vec<Bar>) -> Self {
        Self { bars }
    }

    /// Empty mock provider.
    #[must_use]
    pub fn empty() -> Self {
        Self::new(Vec::new())
    }

    /// Fabricated GPW-scope sample, safe for public repositories.
    pub fn gpw_equities_sample() -> Result<Self, DataError> {
        let instrument = Instrument::polish_equity(Symbol::new("PQL")?, Venue::GpwMainMarket);
        let start = Utc
            .with_ymd_and_hms(2026, 1, 2, 8, 0, 0)
            .single()
            .ok_or(DataError::InvalidFixtureTimestamp)?;

        let bars = vec![
            build_bar(
                instrument.clone(),
                start,
                Decimal::new(10_000, 2),
                Decimal::new(10_120, 2),
                Decimal::new(9_940, 2),
                Decimal::new(10_080, 2),
                Decimal::new(12_000, 0),
            )?,
            build_bar(
                instrument,
                start + Duration::days(1),
                Decimal::new(10_080, 2),
                Decimal::new(10_210, 2),
                Decimal::new(10_010, 2),
                Decimal::new(10_170, 2),
                Decimal::new(15_000, 0),
            )?,
        ];

        Ok(Self::new(bars))
    }
}

#[async_trait]
impl MarketDataProvider for MockDataProvider {
    fn name(&self) -> &'static str {
        "mock"
    }

    async fn historical_bars(&self, request: HistoryRequest) -> Result<Vec<Bar>, DataError> {
        debug!(
            provider = self.name(),
            symbol = %request.instrument.symbol,
            "serving mock historical bars"
        );

        let bars = self
            .bars
            .iter()
            .filter(|bar| {
                bar.instrument == request.instrument
                    && bar.start >= request.start
                    && bar.start < request.end
            })
            .cloned()
            .collect();

        Ok(bars)
    }
}

fn build_bar(
    instrument: Instrument,
    start: DateTime<Utc>,
    open: Decimal,
    high: Decimal,
    low: Decimal,
    close: Decimal,
    volume: Decimal,
) -> Result<Bar, CoreError> {
    Ok(Bar {
        instrument,
        start,
        open: Price::pln(open)?,
        high: Price::pln(high)?,
        low: Price::pln(low)?,
        close: Price::pln(close)?,
        volume: Quantity::new(volume)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn mock_provider_filters_bars() -> Result<(), DataError> {
        let provider = MockDataProvider::gpw_equities_sample()?;
        let instrument = Instrument::polish_equity(Symbol::new("PQL")?, Venue::GpwMainMarket);
        let start = Utc
            .with_ymd_and_hms(2026, 1, 2, 0, 0, 0)
            .single()
            .ok_or(DataError::InvalidFixtureTimestamp)?;
        let end = start + Duration::days(1);
        let request = HistoryRequest::new(instrument, start, end)?;

        let bars = provider.historical_bars(request).await?;

        assert_eq!(bars.len(), 1);
        assert_eq!(bars[0].instrument.symbol.as_str(), "PQL");
        Ok(())
    }
}
