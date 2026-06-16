//! Server placeholder for `polquant`.

#![forbid(unsafe_code)]

use tracing::info;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    init_tracing();

    let response = polquant_api::health_response();
    info!("server placeholder started in paper mode");
    println!("{}", serde_json::to_string_pretty(&response)?);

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
