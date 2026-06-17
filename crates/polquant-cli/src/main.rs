//! Terminal entry point for `polquant`.

#![forbid(unsafe_code)]

use anyhow::{bail, Context};
use chrono::{Duration, NaiveDate, TimeZone, Utc};
use polquant_core::{
    ClientOrderId, Instrument, Price, Quantity, Side, Symbol, TimeInForce, TradeId, TradingDate,
    Venue,
};
use polquant_data::{
    load_synthetic_sample, DataSource, HistoricalBarQuery, HistoricalBarSource, HistoryRequest,
    MarketDataProvider, MockDataProvider,
};
use polquant_md::MarketDataEngine;
use polquant_observability::{
    AuditEvent, InMemoryReplayEventStore, MetricsSnapshot, ObservabilityRecorder, ReplayEvent,
    ReplayEventStore, ReplayStream, ReplaySummary,
};
use polquant_oms::{OmsReplayEvent, PaperFill, PaperOms};
use polquant_risk::{RiskEngine, RiskLimits};
use polquant_wats::mock::july_2026_migration_cutover_fixture;
use rust_decimal::Decimal;
use serde::Serialize;
use serde_json::json;
use std::collections::BTreeMap;
use tracing::info;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    init_tracing();

    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let command = args.first().map_or("sample-bars", String::as_str);

    match command {
        "health" => print_health()?,
        "ingest" => handle_ingest(&args[1..]).await?,
        "inspect" => handle_inspect(&args[1..]).await?,
        "replay" => handle_replay(&args[1..])?,
        "wats" => handle_wats(&args[1..])?,
        "sample-bars" | "demo" => print_sample_bars().await?,
        "--help" | "-h" => print_help(),
        other => bail!("unknown command `{other}`; run `polquant-cli --help`"),
    }

    Ok(())
}

fn init_tracing() {
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("polquant=info"));
    let json_logs = std::env::var("POLQUANT_LOG_FORMAT")
        .map(|value| value.eq_ignore_ascii_case("json"))
        .unwrap_or(false);
    if json_logs {
        let _result = tracing_subscriber::fmt()
            .with_writer(std::io::stderr)
            .json()
            .with_env_filter(filter)
            .try_init();
    } else {
        let _result = tracing_subscriber::fmt()
            .with_writer(std::io::stderr)
            .with_env_filter(filter)
            .without_time()
            .try_init();
    }
}

fn print_health() -> anyhow::Result<()> {
    let response = polquant_api::health_response();
    println!("{}", serde_json::to_string_pretty(&response)?);
    Ok(())
}

async fn handle_ingest(args: &[String]) -> anyhow::Result<()> {
    match args.first().map(String::as_str) {
        Some("sample") => ingest_sample(),
        Some("stooq") => ingest_stooq(&args[1..]).await,
        Some(other) => bail!("unknown ingest target `{other}`; run `polquant-cli --help`"),
        None => bail!("missing ingest target; run `polquant ingest sample`"),
    }
}

async fn handle_inspect(args: &[String]) -> anyhow::Result<()> {
    match args.first().map(String::as_str) {
        Some("instruments") => inspect_instruments(),
        Some("bars") => inspect_bars(&args[1..]).await,
        Some(other) => bail!("unknown inspect target `{other}`; run `polquant-cli --help`"),
        None => bail!("missing inspect target; run `polquant inspect instruments`"),
    }
}

fn handle_replay(args: &[String]) -> anyhow::Result<()> {
    let replay_target = args
        .first()
        .map(String::as_str)
        .context("missing replay target; expected market-data, orders, or all")?;
    let fixture = parse_fixture_flag(&args[1..])?;
    let output = match replay_target {
        "market-data" => replay_market_data(&fixture)?,
        "orders" => replay_orders(&fixture)?,
        "all" => replay_all(&fixture)?,
        other => bail!("unknown replay target `{other}`; expected market-data, orders, or all"),
    };
    println!("{}", serde_json::to_string_pretty(&output)?);
    Ok(())
}

fn handle_wats(args: &[String]) -> anyhow::Result<()> {
    match args.first().map(String::as_str) {
        Some("readiness-report") => print_wats_readiness_report(),
        Some(other) => bail!("unknown wats command `{other}`; run `polquant-cli --help`"),
        None => bail!("missing wats command; run `polquant wats readiness-report`"),
    }
}

fn print_wats_readiness_report() -> anyhow::Result<()> {
    let report = polquant_wats::readiness::WatsReadinessReport::mock_readiness();
    println!("{}", report.to_json_pretty()?);
    Ok(())
}

fn ingest_sample() -> anyhow::Result<()> {
    let store = load_synthetic_sample()?;
    let summary = json!({
        "source": store.source_name(),
        "data_regime": store.data_regime(),
        "synthetic": true,
        "instruments": store.instruments().len(),
        "daily_bars": store.daily_bar_records().len(),
        "corporate_actions": store.corporate_action_records().len(),
        "index_memberships": store.index_memberships().len(),
        "sector_mappings": store.sector_mappings().len()
    });
    println!("{}", serde_json::to_string_pretty(&summary)?);
    Ok(())
}

async fn ingest_stooq(args: &[String]) -> anyhow::Result<()> {
    let symbols = parse_symbols_flag(args)?;
    let from = parse_date_flag(args, "--from")?;
    let to = parse_date_flag(args, "--to")?;
    let symbol_map = parse_symbol_map_flag(args)?;
    let client = polquant_data::stooq::StooqClient::new()?;
    let import = client
        .import(polquant_data::stooq::StooqImportRequest::with_symbol_map(
            symbols, from, to, symbol_map,
        ))
        .await?;
    let summary = json!({
        "source": import.source,
        "instruments": import.instruments.len(),
        "daily_bars": import.daily_bars.len(),
        "warnings": import.warnings,
    });
    println!("{}", serde_json::to_string_pretty(&summary)?);
    Ok(())
}

fn inspect_instruments() -> anyhow::Result<()> {
    let store = load_synthetic_sample()?;
    println!("{}", serde_json::to_string_pretty(store.instruments())?);
    Ok(())
}

async fn inspect_bars(args: &[String]) -> anyhow::Result<()> {
    let symbol = parse_symbol_flag(args)?;
    let store = load_synthetic_sample()?;
    let bars = store
        .daily_bars(HistoricalBarQuery::for_symbol(symbol))
        .await?;
    println!("{}", serde_json::to_string_pretty(&bars)?);
    Ok(())
}

fn parse_fixture_flag(args: &[String]) -> anyhow::Result<String> {
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == "--fixture" {
            return iter
                .next()
                .cloned()
                .context("missing value after --fixture");
        }
    }
    bail!("missing --fixture FIXTURE")
}

fn parse_symbol_flag(args: &[String]) -> anyhow::Result<Symbol> {
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == "--symbol" {
            let value = iter
                .next()
                .context("missing value after --symbol; expected e.g. --symbol PKO")?;
            return Ok(Symbol::new(value)?);
        }
    }
    bail!("missing --symbol SYMBOL")
}

fn parse_symbols_flag(args: &[String]) -> anyhow::Result<Vec<String>> {
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == "--symbols" {
            let value = iter
                .next()
                .context("missing value after --symbols; expected e.g. --symbols PKO,KGH")?;
            let symbols = value
                .split(',')
                .map(str::trim)
                .filter(|symbol| !symbol.is_empty())
                .map(str::to_ascii_uppercase)
                .collect::<Vec<_>>();
            if symbols.is_empty() {
                bail!("--symbols must include at least one symbol");
            }
            return Ok(symbols);
        }
    }
    bail!("missing --symbols SYMBOLS")
}

fn parse_date_flag(args: &[String], flag: &'static str) -> anyhow::Result<Option<TradingDate>> {
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == flag {
            let value = iter
                .next()
                .with_context(|| format!("missing value after {flag}; expected YYYY-MM-DD"))?;
            let date = NaiveDate::parse_from_str(value, "%Y-%m-%d")
                .with_context(|| format!("{flag} must use YYYY-MM-DD"))?;
            return Ok(Some(TradingDate::new(date)));
        }
    }
    Ok(None)
}

fn parse_symbol_map_flag(args: &[String]) -> anyhow::Result<BTreeMap<String, String>> {
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == "--map" {
            let value = iter
                .next()
                .context("missing value after --map; expected e.g. --map PKO=pko.pl,KGH=kgh.pl")?;
            let mut symbol_map = BTreeMap::new();
            for pair in value
                .split(',')
                .map(str::trim)
                .filter(|pair| !pair.is_empty())
            {
                let Some((venue_symbol, provider_symbol)) = pair.split_once('=') else {
                    bail!("--map entries must use VENUE=PROVIDER, got `{pair}`");
                };
                let venue_symbol = venue_symbol.trim().to_ascii_uppercase();
                let provider_symbol = provider_symbol.trim().to_string();
                if venue_symbol.is_empty() || provider_symbol.is_empty() {
                    bail!("--map entries cannot contain empty symbols");
                }
                symbol_map.insert(venue_symbol, provider_symbol);
            }
            return Ok(symbol_map);
        }
    }
    Ok(BTreeMap::new())
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct ReplayCliOutput {
    summary: ReplaySummary,
    metrics: MetricsSnapshot,
    audit_events: Vec<AuditEvent>,
    stored_events: Vec<ReplayEvent>,
}

fn replay_market_data(fixture: &str) -> anyhow::Result<ReplayCliOutput> {
    if fixture != "wats_launch_day" {
        bail!("unknown market-data fixture `{fixture}`; expected wats_launch_day");
    }
    let mut recorder = ObservabilityRecorder::deterministic_wats_launch();
    let mut store = InMemoryReplayEventStore::new();
    let events = replay_market_data_into(fixture, &mut recorder, &mut store)?;
    recorder.set_event_rate(events, 1_000);
    Ok(replay_output(
        "market-data",
        fixture,
        events,
        0,
        recorder,
        store,
    ))
}

fn replay_orders(fixture: &str) -> anyhow::Result<ReplayCliOutput> {
    if fixture != "paper_session" {
        bail!("unknown orders fixture `{fixture}`; expected paper_session");
    }
    let mut recorder = ObservabilityRecorder::deterministic_wats_launch();
    let mut store = InMemoryReplayEventStore::new();
    let events = replay_orders_into(fixture, &mut recorder, &mut store)?;
    recorder.set_event_rate(events, 1_000);
    Ok(replay_output(
        "orders", fixture, events, events, recorder, store,
    ))
}

fn replay_all(fixture: &str) -> anyhow::Result<ReplayCliOutput> {
    if fixture != "session_restart" {
        bail!("unknown all fixture `{fixture}`; expected session_restart");
    }
    let mut recorder = ObservabilityRecorder::deterministic_wats_launch();
    let mut store = InMemoryReplayEventStore::new();
    let market_events = replay_market_data_into(fixture, &mut recorder, &mut store)?;
    let order_events = replay_orders_into(fixture, &mut recorder, &mut store)?;
    let events = market_events + order_events;
    recorder.set_event_rate(events, 1_000);
    Ok(replay_output(
        "all",
        fixture,
        events,
        order_events,
        recorder,
        store,
    ))
}

fn replay_market_data_into(
    fixture: &str,
    recorder: &mut ObservabilityRecorder,
    store: &mut InMemoryReplayEventStore,
) -> anyhow::Result<usize> {
    let fixture_data = july_2026_migration_cutover_fixture()?;
    let mut engine = MarketDataEngine::new();
    for event in fixture_data.events() {
        recorder.append_replay_event(
            store,
            fixture,
            ReplayStream::MarketData,
            "wats_market_data_message",
            serde_json::to_value(event)?,
        );
    }
    let effects = fixture_data.replay_into_engine(&mut engine)?;
    recorder.record_market_data_effects(&effects);
    recorder.set_market_data_lag_ms(0);
    recorder.record_event_audit(
        "polquant-md",
        fixture,
        "replayed",
        BTreeMap::from([
            (
                "fixture_source".to_string(),
                fixture_data.name().to_string(),
            ),
            ("effects".to_string(), effects.len().to_string()),
            ("gaps".to_string(), engine.gaps().len().to_string()),
        ]),
    );
    Ok(fixture_data.events().len())
}

fn replay_orders_into(
    fixture: &str,
    recorder: &mut ObservabilityRecorder,
    store: &mut InMemoryReplayEventStore,
) -> anyhow::Result<usize> {
    let mut oms = PaperOms::new(RiskEngine::new(RiskLimits::pln_single_order_limit(
        Decimal::new(100_000, 0),
    )));
    let events = paper_session_order_events()?;
    for event in &events {
        recorder.append_replay_event(
            store,
            fixture,
            ReplayStream::Orders,
            "oms_replay_event",
            serde_json::to_value(event)?,
        );
    }
    let receipts = oms.replay(&events)?;
    for entry in oms.audit_log() {
        recorder.record_order_audit(entry);
        match entry.action {
            polquant_oms::AuditAction::Accepted => {
                recorder.record_risk_decision(
                    entry
                        .order_id
                        .as_ref()
                        .map_or_else(|| "unknown-order".to_string(), ToString::to_string),
                    true,
                    None,
                    0.002,
                    Some(polquant_core::DataRegime::PreWats),
                );
            }
            polquant_oms::AuditAction::RiskRejected => {
                recorder.record_risk_decision(
                    entry
                        .order_id
                        .as_ref()
                        .map_or_else(|| "unknown-order".to_string(), ToString::to_string),
                    false,
                    Some(entry.message.clone()),
                    2.0,
                    Some(polquant_core::DataRegime::PreWats),
                );
            }
            _ => {}
        }
    }
    recorder.observe_order_round_trip_latency_ms(5);
    recorder.record_event_audit(
        "polquant-oms",
        fixture,
        "replayed",
        BTreeMap::from([
            ("events".to_string(), events.len().to_string()),
            ("receipts".to_string(), receipts.len().to_string()),
        ]),
    );
    Ok(events.len())
}

fn paper_session_order_events() -> anyhow::Result<Vec<OmsReplayEvent>> {
    let submitted_at = Utc
        .with_ymd_and_hms(2026, 7, 6, 8, 0, 0)
        .single()
        .context("invalid paper session timestamp")?;
    let instrument = Instrument::polish_equity(Symbol::new("PQL")?, Venue::GpwMainMarket);
    let accepted_order = polquant_core::Order::limit(
        ClientOrderId::new("paper-session-accepted")?,
        instrument.clone(),
        Side::Buy,
        Quantity::new(Decimal::new(2, 0))?,
        Price::pln(Decimal::new(100, 0))?,
        TimeInForce::Day,
        submitted_at,
    );
    let rejected_order = polquant_core::Order::limit(
        ClientOrderId::new("paper-session-rejected")?,
        instrument,
        Side::Buy,
        Quantity::new(Decimal::new(2_000, 0))?,
        Price::pln(Decimal::new(100, 0))?,
        TimeInForce::Day,
        submitted_at,
    );
    Ok(vec![
        OmsReplayEvent::Submit(Box::new(accepted_order)),
        OmsReplayEvent::Fill(PaperFill {
            order_id: ClientOrderId::new("paper-session-accepted")?,
            trade_id: Some(TradeId::new("paper-session-fill")?),
            price: Price::pln(Decimal::new(100, 0))?,
            quantity: Quantity::new(Decimal::new(2, 0))?,
            filled_at: submitted_at + Duration::milliseconds(5),
        }),
        OmsReplayEvent::Submit(Box::new(rejected_order)),
    ])
}

fn replay_output(
    replay: &str,
    fixture: &str,
    events: usize,
    order_events: usize,
    recorder: ObservabilityRecorder,
    store: InMemoryReplayEventStore,
) -> ReplayCliOutput {
    let summary = ReplaySummary::new(
        replay,
        fixture,
        events,
        recorder.audit_events().len(),
        recorder.metrics(),
        order_events,
    );
    ReplayCliOutput {
        summary,
        metrics: recorder.metrics().clone(),
        audit_events: recorder.audit_events().to_vec(),
        stored_events: store.events().to_vec(),
    }
}

async fn print_sample_bars() -> anyhow::Result<()> {
    let provider = MockDataProvider::gpw_equities_sample()?;
    let instrument = Instrument::polish_equity(Symbol::new("PQL")?, Venue::GpwMainMarket);
    let start = Utc
        .with_ymd_and_hms(2026, 1, 2, 0, 0, 0)
        .single()
        .context("invalid sample start timestamp")?;
    let request = HistoryRequest::new(instrument, start, start + Duration::days(7))?;
    let bars = provider.historical_bars(request).await?;

    info!(
        count = bars.len(),
        provider = provider.name(),
        "loaded sample bars"
    );
    println!("{}", serde_json::to_string_pretty(&bars)?);
    Ok(())
}

fn print_help() {
    println!("polquant-cli commands:");
    println!("  health                       print paper-mode health status");
    println!("  ingest sample                load synthetic CSV sample data");
    println!("  ingest stooq --symbols PKO,KGH --from YYYY-MM-DD --to YYYY-MM-DD [--map PKO=pko.pl,KGH=kgh.pl]");
    println!("  inspect instruments          print synthetic sample instruments");
    println!("  inspect bars --symbol PKO    print synthetic sample bars for a symbol");
    println!("  replay market-data --fixture wats_launch_day");
    println!("  replay orders --fixture paper_session");
    println!("  replay all --fixture session_restart");
    println!("  wats readiness-report       print conservative mock WATS readiness JSON");
    println!("  sample-bars                  print legacy fabricated GPW-scope sample bars");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn market_data_replay_is_deterministic() -> anyhow::Result<()> {
        let first = replay_market_data("wats_launch_day")?;
        let second = replay_market_data("wats_launch_day")?;

        assert_eq!(first, second);
        assert_eq!(first.summary.replay, "market-data");
        assert_eq!(first.summary.fixture, "wats_launch_day");
        assert!(first.summary.events_replayed > 0);
        assert_eq!(first.metrics.market_data_lag_ms, 0);
        Ok(())
    }

    #[test]
    fn order_replay_is_deterministic() -> anyhow::Result<()> {
        let first = replay_orders("paper_session")?;
        let second = replay_orders("paper_session")?;

        assert_eq!(first, second);
        assert_eq!(first.summary.replay, "orders");
        assert_eq!(first.summary.fixture, "paper_session");
        assert_eq!(first.summary.order_events, 3);
        assert_eq!(first.metrics.order_round_trip_mock_latency_ms, 5);
        assert_eq!(
            first
                .metrics
                .rejected_orders_by_reason
                .values()
                .sum::<u64>(),
            1
        );
        assert!(first
            .metrics
            .rejected_orders_by_reason
            .keys()
            .any(|reason| reason.contains("200000 PLN") && reason.contains("100000 PLN")));
        Ok(())
    }

    #[test]
    fn combined_replay_is_deterministic() -> anyhow::Result<()> {
        let first = replay_all("session_restart")?;
        let second = replay_all("session_restart")?;

        assert_eq!(first, second);
        assert_eq!(first.summary.replay, "all");
        assert_eq!(first.summary.fixture, "session_restart");
        assert!(first.summary.events_replayed > first.summary.order_events);
        assert!(first.metrics.missing_sequence_count > 0);
        assert!(first.metrics.recovery_count > 0);
        Ok(())
    }

    #[test]
    fn wats_readiness_report_is_readable_json() -> anyhow::Result<()> {
        let report = polquant_wats::readiness::WatsReadinessReport::mock_readiness();
        let json = report.to_json_pretty()?;

        assert!(json.contains("\"status\": \"Red\""));
        assert!(json.contains("\"passing_tests\""));
        assert!(json.contains("\"missing_production_credentials\""));
        assert!(report.failing_tests.is_empty());
        Ok(())
    }
}
