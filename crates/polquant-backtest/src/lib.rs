//! Simple backtest engine for normalized bars, strategies, risk, and paper OMS.

#![forbid(unsafe_code)]

use polquant_core::Bar;
use polquant_oms::{OmsError, PaperOms};
use polquant_strategy::{Strategy, StrategyDecision, StrategyError};

/// Backtest errors.
#[derive(Debug, thiserror::Error)]
pub enum BacktestError {
    /// Strategy evaluation failed.
    #[error(transparent)]
    Strategy(#[from] StrategyError),
    /// Paper OMS submission failed.
    #[error(transparent)]
    Oms(#[from] OmsError),
}

/// Backtest summary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BacktestSummary {
    /// Number of bars processed.
    pub bars_processed: usize,
    /// Number of paper orders submitted.
    pub orders_submitted: usize,
}

/// Backtest engine wiring one strategy to one paper OMS.
#[derive(Debug, Clone)]
pub struct BacktestEngine<S> {
    strategy: S,
    oms: PaperOms,
}

impl<S> BacktestEngine<S>
where
    S: Strategy,
{
    /// Creates a backtest engine.
    #[must_use]
    pub fn new(strategy: S, oms: PaperOms) -> Self {
        Self { strategy, oms }
    }

    /// Runs the strategy over completed bars.
    pub fn run_bars(&mut self, bars: &[Bar]) -> Result<BacktestSummary, BacktestError> {
        let mut orders_submitted = 0;

        for bar in bars {
            for decision in self.strategy.on_bar(bar)? {
                match decision {
                    StrategyDecision::SubmitOrder(order) => {
                        self.oms.submit(order)?;
                        orders_submitted += 1;
                    }
                }
            }
        }

        Ok(BacktestSummary {
            bars_processed: bars.len(),
            orders_submitted,
        })
    }

    /// Returns the paper OMS after a run.
    #[must_use]
    pub fn oms(&self) -> &PaperOms {
        &self.oms
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, TimeZone, Utc};
    use polquant_data::{HistoryRequest, MarketDataProvider, MockDataProvider};
    use polquant_risk::{RiskEngine, RiskLimits};
    use polquant_strategy::BuyAndHoldStrategy;
    use rust_decimal::Decimal;

    #[tokio::test]
    async fn runs_buy_and_hold_backtest() -> Result<(), Box<dyn std::error::Error>> {
        let provider = MockDataProvider::gpw_equities_sample()?;
        let instrument = polquant_core::Instrument::polish_equity(
            polquant_core::Symbol::new("PQL")?,
            polquant_core::Venue::GpwMainMarket,
        );
        let start = Utc
            .with_ymd_and_hms(2026, 1, 2, 0, 0, 0)
            .single()
            .ok_or("invalid test timestamp")?;
        let bars = provider
            .historical_bars(HistoryRequest::new(
                instrument,
                start,
                start + Duration::days(5),
            )?)
            .await?;
        let strategy = BuyAndHoldStrategy::new(polquant_core::Quantity::new(Decimal::new(1, 0))?);
        let risk = RiskEngine::new(RiskLimits::pln_single_order_limit(Decimal::new(10_000, 0)));
        let oms = PaperOms::new(risk);
        let mut engine = BacktestEngine::new(strategy, oms);

        let summary = engine.run_bars(&bars)?;

        assert_eq!(summary.bars_processed, 2);
        assert_eq!(summary.orders_submitted, 1);
        assert_eq!(engine.oms().orders().len(), 1);
        Ok(())
    }
}
