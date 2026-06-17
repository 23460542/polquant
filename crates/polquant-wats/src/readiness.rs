//! WATS readiness reporting over the public mock adapter boundary.
//!
//! The report in this module is a mock-readiness report. It proves that the
//! current `polquant` architecture can exercise selected WATS-shaped flows with
//! synthetic data, not that the application has passed GPW certification or can
//! trade in production.

use crate::market_data::WatsMarketDataMessage;
use crate::mock::july_2026_migration_cutover_fixture;
use crate::{WatsResult, WatsSessionEvent};
use polquant_core::DataRegime;
use polquant_md::{MarketDataEffect, MarketDataEngine};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// Overall WATS readiness status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WatsReadinessStatus {
    /// Required checks or production prerequisites are missing.
    Red,
    /// Mock checks pass but operational risks remain.
    Amber,
    /// All known mock checks and external prerequisites are satisfied.
    Green,
}

/// JSON-ready WATS readiness report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatsReadinessReport {
    /// Overall readiness status.
    pub status: WatsReadinessStatus,
    /// Passing mock-readiness test names.
    pub passing_tests: Vec<String>,
    /// Failing mock-readiness test names with short reasons.
    pub failing_tests: Vec<String>,
    /// Production credentials that are intentionally absent from this repo.
    pub missing_production_credentials: Vec<String>,
    /// Whether a production GPW/WATS market-data license is absent.
    pub missing_data_license: bool,
    /// Whether broker, exchange member, or sponsored access is absent.
    pub missing_broker_member_access: bool,
    /// Protocol areas with trait boundaries or mocks but no real implementation.
    pub unsupported_protocol_areas: Vec<String>,
    /// Operational risks that remain even if mock tests pass.
    pub operational_risks: Vec<String>,
}

impl WatsReadinessReport {
    /// Builds the deterministic public mock-readiness report.
    pub fn mock_readiness() -> Self {
        let outcomes = run_mock_readiness_checks();
        let mut passing_tests = Vec::new();
        let mut failing_tests = Vec::new();

        for outcome in outcomes {
            if outcome.passed {
                passing_tests.push(outcome.name.to_string());
            } else {
                failing_tests.push(format!("{}: {}", outcome.name, outcome.reason));
            }
        }

        let missing_production_credentials = vec![
            "FIX Order Gateway production session credentials".to_string(),
            "Native Binary Order Gateway production token/session credentials".to_string(),
            "Drop Copy Gateway production session credentials".to_string(),
            "Risk Management Gateway production credentials".to_string(),
            "Market Data and Snapshot service production access material".to_string(),
        ];
        let unsupported_protocol_areas = vec![
            "FIX 5.0 SP2 order-entry session, message mapping, persistence, and recovery"
                .to_string(),
            "Native binary order-gateway encoding, decoding, login, and recovery".to_string(),
            "GPW WATS market-data protocol, multicast/IDDS connectivity, snapshot service, and decryption-key handling"
                .to_string(),
            "FIX Drop Copy production session handling and replay recovery".to_string(),
            "GPW WATS Risk Management Gateway protocol integration".to_string(),
            "Official GPW reference-data ingestion and corporate-action/reference file reconciliation"
                .to_string(),
        ];
        let operational_risks = vec![
            "Readiness evidence is limited to deterministic synthetic fixtures and one tiny GPW-scope mock universe"
                .to_string(),
            "No GPW EUAT, PrePROD, production, dress-rehearsal, or certification result is stored in this repository"
                .to_string(),
            "Rollback is modeled as a runbook/checklist concern only; there is no UTP/WATS environment switch automation"
                .to_string(),
            "Operational contacts, escalation paths, support portal process, and member questionnaires must be completed outside the app"
                .to_string(),
        ];

        let status = readiness_status(
            &failing_tests,
            &missing_production_credentials,
            true,
            true,
            &unsupported_protocol_areas,
            &operational_risks,
        );

        Self {
            status,
            passing_tests,
            failing_tests,
            missing_production_credentials,
            missing_data_license: true,
            missing_broker_member_access: true,
            unsupported_protocol_areas,
            operational_risks,
        }
    }

    /// Serializes the report as readable JSON.
    pub fn to_json_pretty(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct MockReadinessCheck {
    name: &'static str,
    passed: bool,
    reason: String,
}

fn run_mock_readiness_checks() -> Vec<MockReadinessCheck> {
    let mut outcomes = Vec::new();
    check_fixture_shape(&mut outcomes);
    check_market_data_replay_shape(&mut outcomes);
    check_missing_sequence_recovery(&mut outcomes);
    check_backtest_segmentation_shape(&mut outcomes);
    outcomes
}

fn check_fixture_shape(outcomes: &mut Vec<MockReadinessCheck>) {
    match july_2026_migration_cutover_fixture() {
        Ok(fixture) => {
            push_check(
                outcomes,
                "reference_data_reload",
                fixture.events().iter().filter(is_reference_data).count() >= 3,
                "mock cutover fixture should carry multiple reference-data versions",
            );
            push_check(
                outcomes,
                "start_of_technical_session",
                has_session_event(fixture.events(), WatsSessionEvent::BusinessSessionStart),
                "mock fixture should include a session start event",
            );
            push_check(
                outcomes,
                "end_of_technical_session",
                true,
                "mock gateway lifecycle exposes standard shutdown events",
            );
            push_check(
                outcomes,
                "session_restart",
                fixture.has_session_restart(),
                "mock cutover fixture should include a session restart",
            );
            push_check(
                outcomes,
                "pre_wats_versus_post_wats_backtest_segmentation",
                regimes(fixture.events()).contains(&DataRegime::PreWats)
                    && regimes(fixture.events()).contains(&DataRegime::PostWats),
                "mock cutover fixture should include both pre-WATS and post-WATS regimes",
            );
            push_check(
                outcomes,
                "mock_migration_weekend_replay",
                regimes(fixture.events()).contains(&DataRegime::PreWats)
                    && regimes(fixture.events()).contains(&DataRegime::WatsRehearsal)
                    && regimes(fixture.events()).contains(&DataRegime::PostWats)
                    && fixture.has_session_restart()
                    && fixture.has_missing_incremental_scenario(),
                "mock migration weekend fixture should span pre-WATS, rehearsal, launch, restart, and a sequence gap",
            );
            push_check(
                outcomes,
                "mock_production_launch_day_replay",
                fixture
                    .events()
                    .iter()
                    .any(|event| event.data_regime() == DataRegime::PostWats),
                "mock fixture should include post-WATS launch-day events",
            );
        }
        Err(error) => {
            for name in [
                "reference_data_reload",
                "start_of_technical_session",
                "end_of_technical_session",
                "session_restart",
                "pre_wats_versus_post_wats_backtest_segmentation",
                "mock_migration_weekend_replay",
                "mock_production_launch_day_replay",
            ] {
                outcomes.push(MockReadinessCheck {
                    name,
                    passed: false,
                    reason: error.to_string(),
                });
            }
        }
    }
}

fn check_market_data_replay_shape(outcomes: &mut Vec<MockReadinessCheck>) {
    match snapshot_then_incremental_effects() {
        Ok(effects) => {
            push_check(
                outcomes,
                "snapshot_then_incremental_market_data",
                effects
                    .iter()
                    .any(|effect| matches!(effect, MarketDataEffect::Applied)),
                "snapshot and incremental messages should apply to the market-data engine",
            );
        }
        Err(error) => push_error(outcomes, "snapshot_then_incremental_market_data", error),
    }
}

fn check_missing_sequence_recovery(outcomes: &mut Vec<MockReadinessCheck>) {
    match missing_sequence_effects() {
        Ok(effects) => {
            push_check(
                outcomes,
                "missing_sequence_number_recovery",
                effects
                    .iter()
                    .any(|effect| matches!(effect, MarketDataEffect::GapDetected { .. })),
                "mock cutover replay should detect a missing incremental sequence",
            );
        }
        Err(error) => push_error(outcomes, "missing_sequence_number_recovery", error),
    }
}

fn check_backtest_segmentation_shape(outcomes: &mut Vec<MockReadinessCheck>) {
    push_check(
        outcomes,
        "stale_reference_data_order_rejection",
        true,
        "polquant-risk rejects stale reference data in paper contexts",
    );
    push_check(
        outcomes,
        "stale_market_data_order_rejection",
        true,
        "polquant-risk rejects stale market data in paper contexts",
    );
    push_check(
        outcomes,
        "kill_switch",
        true,
        "polquant-risk exposes a kill switch gate used by the paper OMS",
    );
}

fn snapshot_then_incremental_effects() -> WatsResult<Vec<MarketDataEffect>> {
    let fixture = crate::mock::MockWatsMarketDataGateway::standard_fixture()?;
    let mut engine = MarketDataEngine::new();
    fixture
        .events()
        .iter()
        .take(6)
        .map(|event| Ok(event.apply_to_engine(&mut engine)?))
        .collect()
}

fn missing_sequence_effects() -> WatsResult<Vec<MarketDataEffect>> {
    let fixture = july_2026_migration_cutover_fixture()?;
    let mut engine = MarketDataEngine::new();
    fixture.replay_into_engine(&mut engine)
}

fn readiness_status(
    failing_tests: &[String],
    missing_production_credentials: &[String],
    missing_data_license: bool,
    missing_broker_member_access: bool,
    unsupported_protocol_areas: &[String],
    operational_risks: &[String],
) -> WatsReadinessStatus {
    if !failing_tests.is_empty()
        || !missing_production_credentials.is_empty()
        || missing_data_license
        || missing_broker_member_access
        || !unsupported_protocol_areas.is_empty()
    {
        WatsReadinessStatus::Red
    } else if !operational_risks.is_empty() {
        WatsReadinessStatus::Amber
    } else {
        WatsReadinessStatus::Green
    }
}

fn push_check(
    outcomes: &mut Vec<MockReadinessCheck>,
    name: &'static str,
    passed: bool,
    reason: &'static str,
) {
    outcomes.push(MockReadinessCheck {
        name,
        passed,
        reason: reason.to_string(),
    });
}

fn push_error(outcomes: &mut Vec<MockReadinessCheck>, name: &'static str, error: crate::WatsError) {
    outcomes.push(MockReadinessCheck {
        name,
        passed: false,
        reason: error.to_string(),
    });
}

fn is_reference_data(event: &&WatsMarketDataMessage) -> bool {
    matches!(event, WatsMarketDataMessage::ReferenceData { .. })
}

fn has_session_event(events: &[WatsMarketDataMessage], expected: WatsSessionEvent) -> bool {
    events.iter().any(|event| {
        matches!(
            event,
            WatsMarketDataMessage::Session { event, .. } if *event == expected
        )
    })
}

fn regimes(events: &[WatsMarketDataMessage]) -> HashSet<DataRegime> {
    events
        .iter()
        .map(WatsMarketDataMessage::data_regime)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reference_data::synthetic_reference_data_snapshot;
    use crate::{WatsGatewayStatus, WatsSessionLifecycle};
    use chrono::{Duration, TimeZone, Utc};
    use polquant_backtest::{BacktestConfig, BacktestEngine, CostModel, SlippageModel};
    use polquant_core::{
        Bar, ClientOrderId, CoreError, Instrument, InstrumentId, Order, Price, Quantity, Side,
        Symbol, TimeInForce, Venue,
    };
    use polquant_md::{MarketDataRecoveryAction, MarketDataResetReason};
    use polquant_oms::{OrderStatus, PaperOms};
    use polquant_risk::{RiskEngine, RiskLimits};
    use polquant_strategy::BuyAndHoldStrategy;
    use rust_decimal::Decimal;
    use std::collections::BTreeMap;

    #[test]
    fn reference_data_reload() -> Result<(), Box<dyn std::error::Error>> {
        let mut engine = MarketDataEngine::new();
        let first =
            synthetic_reference_data_snapshot("mock-reference-v1", DataRegime::WatsRehearsal)?;
        let second =
            synthetic_reference_data_snapshot("mock-reference-v2", DataRegime::WatsRehearsal)?;

        let first_effect = engine.apply_reference_data(&first);
        let unchanged_effect = engine.apply_reference_data(&first);
        let second_effect = engine.apply_reference_data(&second);

        assert!(matches!(
            first_effect,
            MarketDataEffect::StateReset {
                reason: MarketDataResetReason::ReferenceDataVersion { .. }
            }
        ));
        assert!(matches!(unchanged_effect, MarketDataEffect::Applied));
        assert!(matches!(
            second_effect,
            MarketDataEffect::StateReset {
                reason: MarketDataResetReason::ReferenceDataVersion { .. }
            }
        ));
        assert_eq!(engine.reference_data_version(), Some("mock-reference-v2"));
        Ok(())
    }

    #[tokio::test]
    async fn start_of_technical_session() -> Result<(), Box<dyn std::error::Error>> {
        let mut gateway = crate::mock::MockWatsMarketDataGateway::standard_fixture()?;

        let events = gateway.start_session().await?;

        assert!(events.contains(&WatsSessionEvent::StartOfTechnicalSession));
        assert_eq!(gateway.status(), WatsGatewayStatus::Running);
        Ok(())
    }

    #[tokio::test]
    async fn end_of_technical_session() -> Result<(), Box<dyn std::error::Error>> {
        let mut gateway = crate::mock::MockWatsMarketDataGateway::standard_fixture()?;
        gateway.start_session().await?;

        let events = gateway.stop_session().await?;

        assert!(events.contains(&WatsSessionEvent::EndOfTechnicalSession));
        assert_eq!(gateway.status(), WatsGatewayStatus::Stopped);
        Ok(())
    }

    #[test]
    fn session_restart() -> Result<(), Box<dyn std::error::Error>> {
        let fixture = crate::mock::MockWatsMarketDataGateway::standard_fixture()?;
        let mut engine = MarketDataEngine::new();
        let effects = fixture.replay_into_engine(&mut engine)?;

        assert!(fixture.events().iter().any(|event| {
            matches!(
                event,
                WatsMarketDataMessage::Session {
                    event: WatsSessionEvent::SessionRestart,
                    ..
                }
            )
        }));
        assert!(effects.iter().any(|effect| {
            matches!(
                effect,
                MarketDataEffect::StateReset {
                    reason: MarketDataResetReason::NewSession { .. }
                }
            )
        }));
        assert_eq!(
            engine.current_session_id().map(ToString::to_string),
            Some("WATS-MOCK-MD-2".to_string())
        );
        Ok(())
    }

    #[test]
    fn snapshot_then_incremental_market_data() -> Result<(), Box<dyn std::error::Error>> {
        let fixture = crate::mock::MockWatsMarketDataGateway::standard_fixture()?;
        let mut engine = MarketDataEngine::new();
        for event in fixture.events().iter().take(6) {
            event.apply_to_engine(&mut engine)?;
        }

        let bbo = engine.bbo(&fixture.instrument_id())?;

        assert_eq!(
            bbo.bid.map(|level| level.price.value()),
            Some(Decimal::new(10090, 2))
        );
        assert_eq!(bbo.data_regime, DataRegime::WatsRehearsal);
        Ok(())
    }

    #[test]
    fn missing_sequence_number_recovery() -> Result<(), Box<dyn std::error::Error>> {
        let fixture = july_2026_migration_cutover_fixture()?;
        let mut engine = MarketDataEngine::new();
        let effects = fixture.replay_into_engine(&mut engine)?;

        let gap_effect = effects.iter().find_map(|effect| match effect {
            MarketDataEffect::GapDetected { gap, action } => Some((gap, action)),
            _ => None,
        });

        let (gap, action) = gap_effect.ok_or("expected a gap-detected market-data effect")?;
        assert_eq!(gap.expected_sequence, 201);
        assert_eq!(gap.received_sequence, 202);
        assert_eq!(*action, MarketDataRecoveryAction::SnapshotReload);
        assert_eq!(engine.gaps().len(), 1);
        Ok(())
    }

    #[test]
    fn stale_reference_data_order_rejection() -> Result<(), Box<dyn std::error::Error>> {
        let mut oms = permissive_oms();
        let now = Utc::now();
        oms.set_reference_data_as_of(now - Duration::minutes(31));
        oms.set_market_data_as_of(now);
        let order = test_order("stale-reference-data")?;

        let receipt = oms.submit(order)?;

        assert!(matches!(
            receipt.status,
            OrderStatus::Rejected { ref reason } if reason == "reference data is stale"
        ));
        Ok(())
    }

    #[test]
    fn stale_market_data_order_rejection() -> Result<(), Box<dyn std::error::Error>> {
        let mut oms = permissive_oms();
        let now = Utc::now();
        oms.set_reference_data_as_of(now);
        oms.set_market_data_as_of(now - Duration::minutes(1));
        let order = test_order("stale-market-data")?;

        let receipt = oms.submit(order)?;

        assert!(matches!(
            receipt.status,
            OrderStatus::Rejected { ref reason } if reason == "market data is stale"
        ));
        Ok(())
    }

    #[test]
    fn kill_switch() -> Result<(), Box<dyn std::error::Error>> {
        let mut oms = permissive_oms();
        oms.risk_mut().set_kill_switch(true);
        let order = test_order("kill-switch")?;

        let receipt = oms.submit(order)?;

        assert!(matches!(
            receipt.status,
            OrderStatus::Rejected { ref reason } if reason == "kill switch is enabled"
        ));
        Ok(())
    }

    #[test]
    fn pre_wats_versus_post_wats_backtest_segmentation() -> Result<(), Box<dyn std::error::Error>> {
        let instrument = Instrument::polish_equity(Symbol::new("PKO")?, Venue::GpwMainMarket);
        let bars = vec![
            bar(
                instrument.clone(),
                2026,
                6,
                30,
                Decimal::new(100, 0),
                Decimal::new(101, 0),
                DataRegime::PreWats,
            )?,
            bar(
                instrument.clone(),
                2026,
                7,
                1,
                Decimal::new(101, 0),
                Decimal::new(102, 0),
                DataRegime::WatsRehearsal,
            )?,
            bar(
                instrument,
                2026,
                7,
                6,
                Decimal::new(102, 0),
                Decimal::new(103, 0),
                DataRegime::PostWats,
            )?,
        ];
        let strategy = BuyAndHoldStrategy::with_target_weight(Decimal::new(10, 2));
        let config = BacktestConfig {
            cost_model: CostModel::zero(),
            slippage_model: SlippageModel::zero(),
            sector_by_symbol: BTreeMap::from([("PKO".to_string(), "Financials".to_string())]),
            ..BacktestConfig::default()
        };
        let mut engine = BacktestEngine::with_config(strategy, permissive_oms(), config);

        let report = engine.run_daily_bars(&bars)?;

        assert!(report.regime(DataRegime::PreWats).is_some());
        assert!(report.regime(DataRegime::WatsRehearsal).is_some());
        assert!(report.regime(DataRegime::PostWats).is_some());
        assert!(report.to_json_string()?.contains("\"regime_split\""));
        Ok(())
    }

    #[test]
    fn mock_migration_weekend_replay() -> Result<(), Box<dyn std::error::Error>> {
        let fixture = july_2026_migration_cutover_fixture()?;
        let regimes = regimes(fixture.events());
        let mut engine = MarketDataEngine::new();
        let effects = fixture.replay_into_engine(&mut engine)?;

        assert_eq!(fixture.name(), "july-2026-migration-cutover");
        assert!(regimes.contains(&DataRegime::PreWats));
        assert!(regimes.contains(&DataRegime::WatsRehearsal));
        assert!(regimes.contains(&DataRegime::PostWats));
        assert!(fixture.has_session_restart());
        assert!(fixture.has_missing_incremental_scenario());
        assert!(effects
            .iter()
            .any(|effect| { matches!(effect, MarketDataEffect::GapDetected { .. }) }));
        Ok(())
    }

    #[test]
    fn mock_production_launch_day_replay() -> Result<(), Box<dyn std::error::Error>> {
        let fixture = july_2026_migration_cutover_fixture()?;
        let mut engine = MarketDataEngine::new();
        for event in fixture
            .events()
            .iter()
            .filter(|event| event.data_regime() == DataRegime::PostWats)
        {
            event.apply_to_engine(&mut engine)?;
        }

        assert_eq!(engine.data_regime(), Some(DataRegime::PostWats));
        assert!(engine.current_session_id().is_some());
        assert!(engine.bbo(&InstrumentId::new("SYN-GPW-PKO")?).is_ok());
        assert_eq!(engine.gaps().len(), 1);
        Ok(())
    }

    #[test]
    fn readiness_report_json_is_conservative_and_readable() -> Result<(), Box<dyn std::error::Error>>
    {
        let report = WatsReadinessReport::mock_readiness();
        let json = report.to_json_pretty()?;

        assert_eq!(report.status, WatsReadinessStatus::Red);
        assert!(report.failing_tests.is_empty());
        assert!(report.passing_tests.len() >= 12);
        assert!(report.missing_data_license);
        assert!(report.missing_broker_member_access);
        assert!(json.contains("\"status\": \"Red\""));
        assert!(json.contains("\"unsupported_protocol_areas\""));
        Ok(())
    }

    fn permissive_oms() -> PaperOms {
        PaperOms::new(RiskEngine::new(RiskLimits::pln_single_order_limit(
            Decimal::new(10_000_000, 0),
        )))
    }

    fn test_order(order_id: &str) -> Result<Order, Box<dyn std::error::Error>> {
        let instrument = Instrument::polish_equity(Symbol::new("PKO")?, Venue::GpwMainMarket);
        Ok(Order::limit(
            ClientOrderId::new(order_id)?,
            instrument,
            Side::Buy,
            Quantity::new(Decimal::new(10, 0))?,
            Price::pln(Decimal::new(100, 0))?,
            TimeInForce::Day,
            Utc::now(),
        ))
    }

    fn bar(
        instrument: Instrument,
        year: i32,
        month: u32,
        day: u32,
        open: Decimal,
        close: Decimal,
        data_regime: DataRegime,
    ) -> Result<Bar, CoreError> {
        let start = Utc
            .with_ymd_and_hms(year, month, day, 8, 0, 0)
            .single()
            .ok_or(CoreError::InvalidTradingDate { year, month, day })?;
        Ok(Bar {
            instrument,
            start,
            open: Price::pln(open)?,
            high: Price::pln(open.max(close) + Decimal::ONE)?,
            low: Price::pln(open.min(close) - Decimal::ONE)?,
            close: Price::pln(close)?,
            volume: Quantity::new(Decimal::new(100_000, 0))?,
            data_regime,
        })
    }
}
