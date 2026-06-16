//! Terminal entry point for `polquant`.

#![forbid(unsafe_code)]

use anyhow::{bail, Context};
use chrono::{Duration, TimeZone, Utc};
use polquant_core::{Instrument, Symbol, Venue};
use polquant_data::{HistoryRequest, MarketDataProvider, MockDataProvider};
use tracing::info;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    init_tracing();

    let command = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "sample-bars".to_string());

    match command.as_str() {
        "health" => print_health()?,
        "sample-bars" | "demo" => print_sample_bars().await?,
        "--help" | "-h" => print_help(),
        other => bail!("unknown command `{other}`; run `polquant-cli --help`"),
    }

    Ok(())
}

fn init_tracing() {
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("polquant=info"));
    let _result = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .without_time()
        .try_init();
}

fn print_health() -> anyhow::Result<()> {
    let response = polquant_api::health_response();
    println!("{}", serde_json::to_string_pretty(&response)?);
    Ok(())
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
    println!("  health       print paper-mode health status");
    println!("  sample-bars  print fabricated GPW-scope sample bars");
}
