//! Axum dashboard backend for `polquant`.

#![forbid(unsafe_code)]

use axum::body::Bytes;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{Duration, NaiveDate, TimeZone, Utc};
use polquant_api::research::{
    AIProvider, BacktestReportSummaryRequest, MarketBrief, NullAIProvider,
};
use polquant_api::{
    health_response, AuditEventsResponse, BacktestResultResponse, BacktestRunRequest,
    BacktestRunResponse, BacktestSummary, BarsResponse, DashboardBuildInfoResponse,
    DataSourceSummary, DataSourcesResponse, ErrorResponse, InstrumentsResponse,
    MarketDataStreamMessage, MetricsResponse, OrderBookResponse, OrderSummary, OrdersResponse,
    PortfolioResponse, SampleStrategy, SignalSummary, SignalsResponse, StooqImportRequest,
    StooqImportResponse, StreamEnvelope, WatsReadinessResponse,
};
use polquant_backtest::{
    BacktestConfig, BacktestEngine, CostModel, PerformanceReport, SlippageModel,
};
use polquant_core::{
    Bar, CoreError, DataRegime, Instrument, Money, OrderBookLevel, PortfolioId, PortfolioSnapshot,
    Price, Quantity, Symbol, TradingDate, Venue,
};
use polquant_data::storage::{LocalDuckDbStore, PersistedBacktest};
use polquant_data::{CsvDataLoader, DataMode, DataProvenance, InMemoryDataStore, PublicDataImport};
use polquant_observability::ObservabilityRecorder;
use polquant_oms::{AuditAction, AuditLogEntry, PaperOms, PaperOrderRecord};
use polquant_risk::{RiskEngine, RiskLimits};
use polquant_strategy::{
    EventVolumeBreakoutConfig, EventVolumeBreakoutStrategy, RebalanceSchedule,
    SectorNeutralRelativeStrengthConfig, SectorNeutralRelativeStrengthStrategy, Strategy,
    Wig20MomentumConfig, Wig20MomentumStrategy,
};
use rust_decimal::Decimal;
use std::collections::BTreeMap;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tokio::sync::Mutex;
use tracing::{error, info};
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    init_tracing();

    let state = AppState::load_sample()?;
    let app = build_router(state);
    let addr = server_addr()?;
    let listener = tokio::net::TcpListener::bind(addr).await?;

    info!(%addr, "polquant dashboard server listening");
    println!("polquant dashboard: http://{addr}");
    axum::serve(listener, app).await?;

    Ok(())
}

fn server_addr() -> anyhow::Result<SocketAddr> {
    let host = std::env::var("POLQUANT_SERVER_HOST").unwrap_or_else(|_| "127.0.0.1".to_string());
    let port = std::env::var("POLQUANT_SERVER_PORT")
        .map_or_else(|_| Ok(8080), |value| value.parse::<u16>())?;
    let ip = host.parse::<IpAddr>()?;
    Ok(SocketAddr::new(ip, port))
}

fn build_router(state: AppState) -> Router {
    Router::new()
        .route("/", get(dashboard))
        .route("/dashboard", get(dashboard))
        .route("/dashboard/", get(dashboard))
        .route("/dashboard/app.js", get(dashboard_app_js))
        .route("/dashboard/polquant-dashboard-ui.js", get(dashboard_app_js))
        .route(
            "/dashboard/polquant-dashboard-ui_bg.wasm",
            get(dashboard_wasm),
        )
        .route("/dashboard/styles.css", get(dashboard_styles_css))
        .route("/market", get(dashboard))
        .route("/instruments-page", get(dashboard))
        .route("/chart", get(dashboard))
        .route("/order-book", get(dashboard))
        .route("/strategy-lab", get(dashboard))
        .route("/backtests", get(dashboard))
        .route("/portfolio-risk", get(dashboard))
        .route("/wats", get(dashboard))
        .route("/settings", get(dashboard))
        .route("/health", get(health))
        .route("/dashboard/build-info", get(dashboard_build_info))
        .route("/data-sources", get(data_sources))
        .route("/data/import/stooq", post(import_stooq))
        .route("/instruments", get(instruments))
        .route("/bars/:symbol", get(bars))
        .route("/portfolio", get(portfolio))
        .route("/orders", get(orders))
        .route("/signals", get(signals))
        .route("/audit-events", get(audit_events))
        .route("/metrics", get(metrics))
        .route("/backtests/run", post(run_backtest))
        .route("/backtests/:id", get(backtest_result))
        .route(
            "/research/backtests/:id/summary",
            get(backtest_research_summary),
        )
        .route("/order-book/:symbol", get(order_book))
        .route("/wats-readiness", get(wats_readiness))
        .route("/ws/market-data", get(ws_market_data))
        .route("/ws/signals", get(ws_signals))
        .route("/ws/orders", get(ws_orders))
        .with_state(state)
}

#[derive(Debug, thiserror::Error)]
enum ServerError {
    #[error(transparent)]
    Data(#[from] polquant_data::DataError),
    #[error(transparent)]
    Core(#[from] CoreError),
    #[error(transparent)]
    Backtest(#[from] polquant_backtest::BacktestError),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    AI(#[from] polquant_api::research::AIError),
    #[error("bad request: {0}")]
    BadRequest(String),
    #[error("symbol `{0}` was not found")]
    UnknownSymbol(String),
    #[error("backtest `{0}` was not found")]
    BacktestNotFound(String),
}

impl IntoResponse for ServerError {
    fn into_response(self) -> Response {
        let status = match self {
            Self::BadRequest(_) => StatusCode::BAD_REQUEST,
            Self::UnknownSymbol(_) | Self::BacktestNotFound(_) => StatusCode::NOT_FOUND,
            Self::Data(_) | Self::Core(_) | Self::Backtest(_) | Self::Json(_) | Self::AI(_) => {
                StatusCode::INTERNAL_SERVER_ERROR
            }
        };
        let code = match self {
            Self::BadRequest(_) => "bad_request",
            Self::UnknownSymbol(_) => "unknown_symbol",
            Self::BacktestNotFound(_) => "backtest_not_found",
            Self::Data(_) => "data_error",
            Self::Core(_) => "domain_error",
            Self::Backtest(_) => "backtest_error",
            Self::Json(_) => "json_error",
            Self::AI(_) => "ai_error",
        };
        let message = self.to_string();
        let body = Json(ErrorResponse {
            code: code.to_string(),
            error: message.clone(),
            message,
        });
        (status, body).into_response()
    }
}

#[derive(Clone)]
struct AppState {
    store: Arc<Mutex<InMemoryDataStore>>,
    storage: Arc<LocalDuckDbStore>,
    backtests: Arc<Mutex<BTreeMap<String, BacktestResultResponse>>>,
    orders: Arc<Mutex<Vec<OrderSummary>>>,
    signals: Arc<Mutex<Vec<SignalSummary>>>,
    portfolio: Arc<Mutex<PortfolioResponse>>,
    wats: Arc<Mutex<WatsReadinessResponse>>,
    observability: Arc<Mutex<ObservabilityRecorder>>,
    ai: Arc<dyn AIProvider>,
    next_backtest_id: Arc<AtomicU64>,
}

impl AppState {
    fn load_sample() -> Result<Self, ServerError> {
        Self::load_with_paths(sample_data_dir(), local_duckdb_path())
    }

    fn load_with_paths(sample_dir: PathBuf, duckdb_path: PathBuf) -> Result<Self, ServerError> {
        let storage = LocalDuckDbStore::new(duckdb_path)?;
        let sample_store = CsvDataLoader::synthetic_sample().load_dir(sample_dir)?;
        let store = storage
            .load_latest_imported_store()?
            .unwrap_or(sample_store.clone());
        let trading_date = TradingDate::from_ymd(2026, 1, 5)?;
        let default_portfolio = PortfolioResponse {
            snapshot: PortfolioSnapshot {
                portfolio_id: PortfolioId::paper_default(),
                trading_date,
                cash: Money::pln(Decimal::new(1_000_000, 0)),
                equity: Money::pln(Decimal::new(1_000_000, 0)),
                positions: Vec::new(),
                generated_at: Utc::now(),
            },
            risk_mode: "paper".to_string(),
            kill_switch_enabled: false,
        };
        let portfolio =
            load_snapshot::<PortfolioResponse>(&storage, "portfolio")?.unwrap_or(default_portfolio);
        let now = Utc::now();
        let wats = WatsReadinessResponse {
            current_data_regime: DataRegime::PreWats,
            session_id: "SIM-XWAR-20260105".to_string(),
            reference_data_version: "synthetic-sample-v1".to_string(),
            market_data_status: "mock-streaming".to_string(),
            order_gateway_status: "paper-ready".to_string(),
            drop_copy_status: "mock-ready".to_string(),
            risk_gateway_status: "paper-risk-ready".to_string(),
            last_snapshot_time: now,
            last_incremental_event_time: now,
            gap_recovery_status: "no-gap".to_string(),
            kill_switch_status: "off".to_string(),
        };
        let mut observability = ObservabilityRecorder::new();
        observability.record_event_audit(
            "polquant-server",
            "dashboard",
            "started",
            BTreeMap::from([("mode".to_string(), "paper".to_string())]),
        );
        let orders = load_snapshot::<OrdersResponse>(&storage, "orders")?
            .map_or_else(Vec::new, |value| value.orders);
        let signals = load_snapshot::<SignalsResponse>(&storage, "signals")?
            .map_or_else(Vec::new, |value| value.signals);
        let persisted_backtests = load_persisted_backtests(&storage)?;
        let next_id = next_backtest_counter(&persisted_backtests);

        Ok(Self {
            store: Arc::new(Mutex::new(store)),
            storage: Arc::new(storage),
            backtests: Arc::new(Mutex::new(persisted_backtests)),
            orders: Arc::new(Mutex::new(orders)),
            signals: Arc::new(Mutex::new(signals)),
            portfolio: Arc::new(Mutex::new(portfolio)),
            wats: Arc::new(Mutex::new(wats)),
            observability: Arc::new(Mutex::new(observability)),
            ai: Arc::new(NullAIProvider),
            next_backtest_id: Arc::new(AtomicU64::new(next_id)),
        })
    }
}

fn load_snapshot<T>(storage: &LocalDuckDbStore, kind: &str) -> Result<Option<T>, ServerError>
where
    T: for<'de> serde::Deserialize<'de>,
{
    storage
        .load_snapshot(kind)?
        .map(|payload| serde_json::from_str(&payload))
        .transpose()
        .map_err(ServerError::Json)
}

fn load_persisted_backtests(
    storage: &LocalDuckDbStore,
) -> Result<BTreeMap<String, BacktestResultResponse>, ServerError> {
    let mut backtests = BTreeMap::new();
    for row in storage.load_backtests()? {
        let summary = serde_json::from_str::<BacktestSummary>(&row.summary_json)?;
        let report = serde_json::from_str::<serde_json::Value>(&row.report_json)?;
        backtests.insert(
            row.id.clone(),
            BacktestResultResponse {
                id: row.id,
                strategy: sample_strategy_from_storage(&row.strategy),
                status: row.status,
                summary,
                report,
                completed_at: row.completed_at,
            },
        );
    }
    Ok(backtests)
}

fn sample_strategy_from_storage(value: &str) -> SampleStrategy {
    match value {
        "SectorNeutralRelativeStrength" => SampleStrategy::SectorNeutralRelativeStrength,
        "EventVolumeBreakout" => SampleStrategy::EventVolumeBreakout,
        _ => SampleStrategy::Wig20Momentum,
    }
}

fn next_backtest_counter(backtests: &BTreeMap<String, BacktestResultResponse>) -> u64 {
    backtests
        .keys()
        .filter_map(|id| id.strip_prefix("bt-"))
        .filter_map(|number| number.parse::<u64>().ok())
        .max()
        .unwrap_or(0)
        + 1
}

async fn dashboard() -> Html<&'static str> {
    Html(include_str!("../../dashboard-ui/dist/index.html"))
}

async fn dashboard_app_js() -> Response {
    static_response(
        include_str!("../../dashboard-ui/dist/polquant-dashboard-ui.js"),
        "application/javascript; charset=utf-8",
    )
}

async fn dashboard_wasm() -> Response {
    static_bytes_response(
        include_bytes!("../../dashboard-ui/dist/polquant-dashboard-ui_bg.wasm"),
        "application/wasm",
    )
}

async fn dashboard_styles_css() -> Response {
    static_response(
        include_str!("../../dashboard-ui/dist/styles.css"),
        "text/css; charset=utf-8",
    )
}

fn static_response(body: &'static str, content_type: &'static str) -> Response {
    let mut response = body.into_response();
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    response
}

fn static_bytes_response(body: &'static [u8], content_type: &'static str) -> Response {
    let mut response = Bytes::from_static(body).into_response();
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    response
}

async fn health() -> Json<polquant_api::HealthResponse> {
    Json(health_response())
}

async fn dashboard_build_info(State(state): State<AppState>) -> Json<DashboardBuildInfoResponse> {
    let data_mode = state
        .storage
        .data_sources()
        .ok()
        .and_then(|sources| sources.into_iter().next())
        .map_or_else(
            || "SyntheticSample".to_string(),
            |source| data_mode_label(source.data_mode),
        );
    Json(DashboardBuildInfoResponse {
        version: env!("CARGO_PKG_VERSION").to_string(),
        git_sha: option_env!("GIT_SHA").map(ToString::to_string),
        data_mode,
        storage_backend: format!("duckdb:{}", state.storage.path().display()),
        dashboard_build: option_env!("DASHBOARD_BUILD")
            .unwrap_or("bundled-assets")
            .to_string(),
    })
}

async fn data_sources(
    State(state): State<AppState>,
) -> Result<Json<DataSourcesResponse>, ServerError> {
    let mut sources = state.storage.data_sources()?;
    if sources.is_empty() {
        let store = state.store.lock().await;
        sources.push(DataProvenance::synthetic_sample(
            store.instruments().len() + store.daily_bar_records().len(),
        ));
    }
    Ok(Json(DataSourcesResponse {
        sources: sources.into_iter().map(data_source_summary).collect(),
    }))
}

async fn import_stooq(
    State(state): State<AppState>,
    body: Bytes,
) -> Result<Json<StooqImportResponse>, ServerError> {
    let request = parse_body::<StooqImportRequest>(&body)?;
    let symbols = request
        .symbols
        .into_iter()
        .map(|symbol| symbol.trim().to_ascii_uppercase())
        .filter(|symbol| !symbol.is_empty())
        .collect::<Vec<_>>();
    if symbols.is_empty() {
        return Err(ServerError::BadRequest(
            "symbols must contain at least one symbol".to_string(),
        ));
    }
    let from = parse_optional_date(request.from.as_deref(), "from")?;
    let to = parse_optional_date(request.to.as_deref(), "to")?;
    let symbol_map = request.symbol_map.unwrap_or_default();
    let client = polquant_data::stooq::StooqClient::new()?;
    let import = client
        .import(polquant_data::stooq::StooqImportRequest::with_symbol_map(
            symbols, from, to, symbol_map,
        ))
        .await?;
    persist_import_and_swap_store(&state, &import).await?;
    let source = data_source_summary(import.source.clone());
    Ok(Json(StooqImportResponse {
        source,
        instruments_imported: import.instruments.len(),
        bars_imported: import.daily_bars.len(),
        warnings: import.warnings,
    }))
}

async fn instruments(State(state): State<AppState>) -> Json<InstrumentsResponse> {
    let store = state.store.lock().await;
    Json(InstrumentsResponse {
        instruments: store.instruments().to_vec(),
    })
}

async fn bars(
    State(state): State<AppState>,
    Path(symbol): Path<String>,
) -> Result<Json<BarsResponse>, ServerError> {
    let symbol = symbol.to_ascii_uppercase();
    let store = state.store.lock().await;
    ensure_symbol_exists(&store, &symbol)?;
    let bars = store
        .daily_bar_records()
        .iter()
        .filter(|bar| bar.instrument.symbol.as_str() == symbol)
        .cloned()
        .collect();
    Ok(Json(BarsResponse { symbol, bars }))
}

async fn portfolio(State(state): State<AppState>) -> Json<PortfolioResponse> {
    Json(state.portfolio.lock().await.clone())
}

async fn orders(State(state): State<AppState>) -> Json<OrdersResponse> {
    Json(OrdersResponse {
        orders: state.orders.lock().await.clone(),
    })
}

async fn signals(State(state): State<AppState>) -> Json<SignalsResponse> {
    Json(SignalsResponse {
        signals: state.signals.lock().await.clone(),
    })
}

async fn audit_events(State(state): State<AppState>) -> Json<AuditEventsResponse> {
    Json(AuditEventsResponse {
        events: state.observability.lock().await.recent_audit_events(50),
    })
}

async fn metrics(State(state): State<AppState>) -> Json<MetricsResponse> {
    Json(MetricsResponse {
        metrics: state.observability.lock().await.metrics().clone(),
    })
}

async fn run_backtest(
    State(state): State<AppState>,
    body: Bytes,
) -> Result<Json<BacktestRunResponse>, ServerError> {
    let request = if body.is_empty() {
        BacktestRunRequest::default()
    } else {
        parse_body::<BacktestRunRequest>(&body)?
    };
    let id = format!(
        "bt-{:06}",
        state.next_backtest_id.fetch_add(1, Ordering::SeqCst)
    );
    let store = state.store.lock().await.clone();
    let (report, order_summaries, oms_audit_log) = run_sample_backtest(&store, request.strategy)?;
    let summary = BacktestSummary {
        strategy_name: report.strategy_name.clone(),
        total_return: report.total_return,
        max_drawdown: report.max_drawdown,
        orders_submitted: report.orders_submitted,
        orders_filled: report.orders_filled,
        signals: report.strategy_signals.len(),
    };
    let result = BacktestResultResponse {
        id: id.clone(),
        strategy: request.strategy,
        status: "completed".to_string(),
        summary: summary.clone(),
        report: serde_json::to_value(&report)?,
        completed_at: Utc::now(),
    };
    let result_for_storage = result.clone();
    let signal_summaries = report
        .strategy_signals
        .iter()
        .map(signal_summary)
        .collect::<Vec<_>>();

    {
        let mut backtests = state.backtests.lock().await;
        backtests.insert(id.clone(), result);
    }
    {
        let mut orders = state.orders.lock().await;
        *orders = order_summaries;
    }
    {
        let mut signals = state.signals.lock().await;
        *signals = signal_summaries;
    }
    {
        let mut observability = state.observability.lock().await;
        observability.record_event_audit(
            "polquant-backtest",
            id.clone(),
            "completed",
            BTreeMap::from([
                ("strategy".to_string(), report.strategy_name.clone()),
                (
                    "orders_submitted".to_string(),
                    report.orders_submitted.to_string(),
                ),
                (
                    "orders_filled".to_string(),
                    report.orders_filled.to_string(),
                ),
            ]),
        );
        observability.add_strategy_signal_count(report.strategy_signals.len());
        observability.set_event_rate(report.bars_processed + report.events_processed, 1_000);
        for entry in &oms_audit_log {
            observability.record_order_audit(entry);
            match entry.action {
                AuditAction::RiskRejected => {
                    observability.record_risk_decision(
                        entry
                            .order_id
                            .as_ref()
                            .map_or_else(|| "unknown-order".to_string(), ToString::to_string),
                        false,
                        Some(entry.message.clone()),
                        1.0,
                        None,
                    );
                }
                AuditAction::Accepted => {
                    observability.record_risk_decision(
                        entry
                            .order_id
                            .as_ref()
                            .map_or_else(|| "unknown-order".to_string(), ToString::to_string),
                        true,
                        None,
                        0.0,
                        None,
                    );
                }
                _ => {}
            }
        }
    }
    {
        let mut portfolio = state.portfolio.lock().await;
        portfolio.snapshot.equity = report.ending_equity;
        portfolio.snapshot.cash = report.ending_equity;
        portfolio.snapshot.generated_at = Utc::now();
    }
    persist_runtime_state(&state, &result_for_storage).await?;

    Ok(Json(BacktestRunResponse {
        id,
        strategy: request.strategy,
        status: "completed".to_string(),
        summary,
    }))
}

async fn backtest_result(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<BacktestResultResponse>, ServerError> {
    let backtests = state.backtests.lock().await;
    let result = backtests
        .get(&id)
        .cloned()
        .ok_or_else(|| ServerError::BacktestNotFound(id.clone()))?;
    Ok(Json(result))
}

async fn backtest_research_summary(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<MarketBrief>, ServerError> {
    let result = {
        let backtests = state.backtests.lock().await;
        backtests
            .get(&id)
            .cloned()
            .ok_or_else(|| ServerError::BacktestNotFound(id.clone()))?
    };
    let brief = state
        .ai
        .summarize_backtest_report(BacktestReportSummaryRequest {
            backtest_id: id,
            strategy_name: result.summary.strategy_name.clone(),
            summary: result.summary,
            report: result.report,
        })
        .await?;
    Ok(Json(brief))
}

async fn order_book(
    State(state): State<AppState>,
    Path(symbol): Path<String>,
) -> Result<Json<OrderBookResponse>, ServerError> {
    let symbol = symbol.to_ascii_uppercase();
    let store = state.store.lock().await;
    ensure_symbol_exists(&store, &symbol)?;
    let bar = store
        .daily_bar_records()
        .iter()
        .rev()
        .find(|bar| bar.instrument.symbol.as_str() == symbol)
        .ok_or_else(|| ServerError::UnknownSymbol(symbol.clone()))?;
    let price = bar.close;
    Ok(Json(OrderBookResponse {
        symbol,
        bids: order_book_side(price, false)?,
        asks: order_book_side(price, true)?,
        generated_at: Utc::now(),
        data_regime: DataRegime::PreWats,
    }))
}

async fn wats_readiness(State(state): State<AppState>) -> Json<WatsReadinessResponse> {
    Json(state.wats.lock().await.clone())
}

async fn ws_market_data(ws: WebSocketUpgrade, State(state): State<AppState>) -> impl IntoResponse {
    ws.on_upgrade(move |socket| stream_market_data(socket, state))
}

async fn ws_signals(ws: WebSocketUpgrade, State(state): State<AppState>) -> impl IntoResponse {
    ws.on_upgrade(move |socket| stream_signals(socket, state))
}

async fn ws_orders(ws: WebSocketUpgrade, State(state): State<AppState>) -> impl IntoResponse {
    ws.on_upgrade(move |socket| stream_orders(socket, state))
}

async fn stream_market_data(mut socket: WebSocket, state: AppState) {
    let bars = state.store.lock().await.daily_bar_records().to_vec();
    if bars.is_empty() {
        return;
    }
    let mut sequence = 1_u64;
    let mut index = 0_usize;
    let mut interval = tokio::time::interval(std::time::Duration::from_secs(1));
    loop {
        interval.tick().await;
        let bar = &bars[index % bars.len()];
        let envelope = StreamEnvelope {
            stream: "market-data".to_string(),
            sequence,
            payload: MarketDataStreamMessage {
                symbol: bar.instrument.symbol.as_str().to_string(),
                price: bar.close,
                quantity: bar.volume,
                event_time: Utc::now(),
                data_regime: bar.data_regime,
            },
        };
        if send_json(&mut socket, &envelope).await.is_err() {
            break;
        }
        index += 1;
        sequence += 1;
    }
}

async fn stream_signals(mut socket: WebSocket, state: AppState) {
    let mut sequence = 1_u64;
    let mut interval = tokio::time::interval(std::time::Duration::from_secs(2));
    loop {
        interval.tick().await;
        let signals = state.signals.lock().await.clone();
        let envelope = StreamEnvelope {
            stream: "signals".to_string(),
            sequence,
            payload: SignalsResponse { signals },
        };
        if send_json(&mut socket, &envelope).await.is_err() {
            break;
        }
        sequence += 1;
    }
}

async fn stream_orders(mut socket: WebSocket, state: AppState) {
    let mut sequence = 1_u64;
    let mut interval = tokio::time::interval(std::time::Duration::from_secs(2));
    loop {
        interval.tick().await;
        let orders = state.orders.lock().await.clone();
        let envelope = StreamEnvelope {
            stream: "orders".to_string(),
            sequence,
            payload: OrdersResponse { orders },
        };
        if send_json(&mut socket, &envelope).await.is_err() {
            break;
        }
        sequence += 1;
    }
}

async fn send_json<T>(socket: &mut WebSocket, value: &T) -> Result<(), axum::Error>
where
    T: serde::Serialize,
{
    let text = match serde_json::to_string(value) {
        Ok(text) => text,
        Err(error) => {
            error!(%error, "failed to serialize websocket message");
            return Ok(());
        }
    };
    socket.send(Message::Text(text)).await
}

fn run_sample_backtest(
    store: &InMemoryDataStore,
    strategy: SampleStrategy,
) -> Result<(PerformanceReport, Vec<OrderSummary>, Vec<AuditLogEntry>), ServerError> {
    match strategy {
        SampleStrategy::Wig20Momentum => {
            let strategy = Wig20MomentumStrategy::new(Wig20MomentumConfig {
                lookback_3m_bars: 1,
                lookback_12m_bars: 2,
                target_names: 5,
                max_weight_per_name: Decimal::new(5, 2),
                rebalance_schedule: RebalanceSchedule::Daily,
            });
            run_engine(strategy, &sample_backtest_bars(store)?)
        }
        SampleStrategy::SectorNeutralRelativeStrength => {
            let sector_by_symbol = store
                .sector_mappings()
                .iter()
                .map(|mapping| (mapping.symbol.as_str().to_string(), mapping.sector.clone()))
                .collect();
            let strategy =
                SectorNeutralRelativeStrengthStrategy::new(SectorNeutralRelativeStrengthConfig {
                    lookback_bars: 1,
                    names_per_sector: 1,
                    max_weight_per_name: Decimal::new(5, 2),
                    max_sector_weight: Decimal::new(15, 2),
                    rebalance_schedule: RebalanceSchedule::Daily,
                    sector_by_symbol,
                });
            run_engine(strategy, &sample_backtest_bars(store)?)
        }
        SampleStrategy::EventVolumeBreakout => {
            let strategy = EventVolumeBreakoutStrategy::new(EventVolumeBreakoutConfig {
                rolling_volume_window: 3,
                volume_multiple: Decimal::new(3, 0),
                min_absolute_volume: None,
            });
            run_engine(strategy, &sample_volume_breakout_bars(store)?)
        }
    }
}

fn run_engine<S>(
    strategy: S,
    bars: &[Bar],
) -> Result<(PerformanceReport, Vec<OrderSummary>, Vec<AuditLogEntry>), ServerError>
where
    S: Strategy,
{
    let oms = PaperOms::new(RiskEngine::new(RiskLimits::pln_single_order_limit(
        Decimal::new(10_000_000, 0),
    )));
    let config = BacktestConfig {
        cost_model: CostModel::zero(),
        slippage_model: SlippageModel::zero(),
        ..BacktestConfig::default()
    };
    let mut engine = BacktestEngine::with_config(strategy, oms, config);
    let report = engine.run_daily_bars(bars)?;
    let orders = engine
        .oms()
        .orders()
        .iter()
        .map(order_summary)
        .collect::<Vec<_>>();
    let audit_log = engine.oms().audit_log().to_vec();
    Ok((report, orders, audit_log))
}

fn sample_backtest_bars(store: &InMemoryDataStore) -> Result<Vec<Bar>, CoreError> {
    let mut bars = Vec::new();
    for day in 0..6 {
        for (index, instrument) in store.instruments().iter().enumerate() {
            let base = Decimal::new(50 + index as i64 * 7, 0);
            let slope = Decimal::new(1 + (index % 5) as i64, 0);
            let open = base + slope * Decimal::from(day as u32);
            let close = open + slope;
            bars.push(build_bar(
                instrument.clone(),
                day,
                open,
                close,
                Decimal::new(100_000 + index as i64 * 10_000, 0),
            )?);
        }
    }
    Ok(bars)
}

fn sample_volume_breakout_bars(store: &InMemoryDataStore) -> Result<Vec<Bar>, CoreError> {
    let instrument = store.instruments().first().cloned().map_or_else(
        || Symbol::new("PKO").map(|symbol| Instrument::polish_equity(symbol, Venue::GpwMainMarket)),
        Ok,
    )?;
    let mut bars = Vec::new();
    for day in 0..4 {
        let volume = if day == 3 {
            Decimal::new(1_000_000, 0)
        } else {
            Decimal::new(100_000, 0)
        };
        bars.push(build_bar(
            instrument.clone(),
            day,
            Decimal::new(100, 0),
            Decimal::new(100 + day as i64, 0),
            volume,
        )?);
    }
    Ok(bars)
}

fn build_bar(
    instrument: Instrument,
    day_offset: usize,
    open: Decimal,
    close: Decimal,
    volume: Decimal,
) -> Result<Bar, CoreError> {
    let timestamp = Utc.with_ymd_and_hms(2026, 1, 2, 8, 0, 0).single().ok_or(
        CoreError::InvalidTradingDate {
            year: 2026,
            month: 1,
            day: 2,
        },
    )? + Duration::days(day_offset as i64);
    Ok(Bar {
        instrument,
        start: timestamp,
        open: Price::pln(open)?,
        high: Price::pln(open.max(close) + Decimal::ONE)?,
        low: Price::pln(open.min(close) - Decimal::ONE)?,
        close: Price::pln(close)?,
        volume: Quantity::new(volume)?,
        data_regime: DataRegime::PreWats,
    })
}

fn order_summary(record: &PaperOrderRecord) -> OrderSummary {
    let updated_at = record
        .fills
        .last()
        .map_or(record.order.submitted_at, |fill| fill.filled_at);
    OrderSummary {
        order_id: record.order.order_id.as_str().to_string(),
        symbol: record.order.instrument.symbol.as_str().to_string(),
        side: format!("{:?}", record.order.side),
        quantity: record.order.quantity,
        limit_price: record.order.limit_price,
        status: format!("{:?}", record.status),
        filled_quantity: record.filled_quantity.to_string(),
        updated_at,
    }
}

fn signal_summary(signal: &polquant_strategy::StrategySignal) -> SignalSummary {
    SignalSummary {
        strategy_name: signal.strategy_name.clone(),
        symbol: signal.symbol.as_str().to_string(),
        kind: format!("{:?}", signal.kind),
        score: signal.score.to_string(),
        rank: signal.rank,
        sector: signal.sector.clone(),
        reason: signal.reason.clone(),
        generated_at: signal.generated_at,
        data_regime: signal.data_regime,
    }
}

fn order_book_side(price: Price, ask: bool) -> Result<Vec<OrderBookLevel>, CoreError> {
    (1..=5)
        .map(|level| {
            let offset = Decimal::new(level, 2);
            let level_price = if ask {
                price.value() + offset
            } else {
                price.value() - offset
            };
            Ok(OrderBookLevel {
                price: Price::pln(level_price)?,
                quantity: Quantity::new(Decimal::new(2_000 - level * 200, 0))?,
                order_count: Some(level as u32 + 1),
            })
        })
        .collect()
}

fn parse_body<T>(body: &Bytes) -> Result<T, ServerError>
where
    T: for<'de> serde::Deserialize<'de>,
{
    serde_json::from_slice::<T>(body).map_err(|error| ServerError::BadRequest(error.to_string()))
}

fn ensure_symbol_exists(store: &InMemoryDataStore, symbol: &str) -> Result<(), ServerError> {
    if store
        .instruments()
        .iter()
        .any(|instrument| instrument.symbol.as_str() == symbol)
    {
        Ok(())
    } else {
        Err(ServerError::UnknownSymbol(symbol.to_string()))
    }
}

fn parse_optional_date(
    value: Option<&str>,
    field: &'static str,
) -> Result<Option<TradingDate>, ServerError> {
    value
        .filter(|text| !text.trim().is_empty())
        .map(|text| {
            NaiveDate::parse_from_str(text.trim(), "%Y-%m-%d")
                .map(TradingDate::new)
                .map_err(|error| {
                    ServerError::BadRequest(format!("{field} must be YYYY-MM-DD: {error}"))
                })
        })
        .transpose()
}

fn data_source_summary(source: DataProvenance) -> DataSourceSummary {
    DataSourceSummary {
        source_id: source.source_id,
        source_type: source.source_type,
        label: source.label,
        provenance_url: source.provenance_url,
        data_mode: data_mode_label(source.data_mode),
        record_count: source.record_count,
        imported_at: source.imported_at,
        notes: source.notes,
    }
}

fn data_mode_label(mode: DataMode) -> String {
    match mode {
        DataMode::SyntheticSample => "SyntheticSample",
        DataMode::PublicStooq => "PublicStooq",
    }
    .to_string()
}

async fn persist_import_and_swap_store(
    state: &AppState,
    import: &PublicDataImport,
) -> Result<(), ServerError> {
    state.storage.persist_import(import)?;
    let imported_store = state.storage.load_latest_imported_store()?.ok_or_else(|| {
        ServerError::Data(polquant_data::DataError::Storage {
            message: "import persisted but no imported store could be loaded".to_string(),
        })
    })?;
    let mut store = state.store.lock().await;
    *store = imported_store;
    Ok(())
}

async fn persist_runtime_state(
    state: &AppState,
    result: &BacktestResultResponse,
) -> Result<(), ServerError> {
    state.storage.persist_backtest(&PersistedBacktest {
        id: result.id.clone(),
        strategy: format!("{:?}", result.strategy),
        status: result.status.clone(),
        summary_json: serde_json::to_string(&result.summary)?,
        report_json: serde_json::to_string(&result.report)?,
        completed_at: result.completed_at,
    })?;

    let orders = OrdersResponse {
        orders: state.orders.lock().await.clone(),
    };
    let signals = SignalsResponse {
        signals: state.signals.lock().await.clone(),
    };
    let portfolio = state.portfolio.lock().await.clone();
    let observability = state.observability.lock().await;
    let audit_events = observability.recent_audit_events(50);
    let metrics = observability.metrics().clone();
    drop(observability);

    state
        .storage
        .persist_snapshot("orders", &serde_json::to_string(&orders)?)?;
    state
        .storage
        .persist_snapshot("signals", &serde_json::to_string(&signals)?)?;
    state
        .storage
        .persist_snapshot("portfolio", &serde_json::to_string(&portfolio)?)?;
    for event in audit_events {
        state
            .storage
            .persist_audit_event(event.sequence, &serde_json::to_string(&event)?)?;
    }
    state
        .storage
        .persist_metrics_snapshot(&serde_json::to_string(&metrics)?)?;
    Ok(())
}

fn sample_data_dir() -> PathBuf {
    std::env::var_os("POLQUANT_SAMPLE_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let manifest_sample_dir =
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data/sample");
            if manifest_sample_dir.exists() {
                manifest_sample_dir
            } else {
                PathBuf::from("data/sample")
            }
        })
}

fn local_duckdb_path() -> PathBuf {
    std::env::var_os("POLQUANT_LOCAL_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("data/local"))
        .join("duckdb")
        .join("polquant.duckdb")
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

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::{to_bytes, Body};
    use axum::http::{Method, Request};
    use serde_json::Value;
    use tower::ServiceExt;

    fn test_app() -> Result<Router, ServerError> {
        let dir = tempfile::tempdir().map_err(|source| {
            ServerError::Data(polquant_data::DataError::Storage {
                message: source.to_string(),
            })
        })?;
        let db_path = dir.keep().join("polquant.duckdb");
        let state = AppState::load_with_paths(sample_data_dir(), db_path)?;
        Ok(build_router(state))
    }

    async fn body_json(response: Response) -> Result<Value, Box<dyn std::error::Error>> {
        let bytes = to_bytes(response.into_body(), usize::MAX).await?;
        Ok(serde_json::from_slice(&bytes)?)
    }

    #[tokio::test]
    async fn health_route_returns_paper_mode() -> Result<(), Box<dyn std::error::Error>> {
        let app = test_app()?;
        let response = app
            .oneshot(Request::builder().uri("/health").body(Body::empty())?)
            .await?;

        assert_eq!(response.status(), StatusCode::OK);
        let body = body_json(response).await?;
        assert_eq!(body["mode"], "paper");
        assert_eq!(body["live_trading_enabled"], false);
        Ok(())
    }

    #[tokio::test]
    async fn dashboard_static_assets_are_served() -> Result<(), Box<dyn std::error::Error>> {
        let app = test_app()?;
        let assets = [
            ("/dashboard", "text/html"),
            (
                "/dashboard/polquant-dashboard-ui.js",
                "application/javascript",
            ),
            ("/dashboard/styles.css", "text/css"),
            (
                "/dashboard/polquant-dashboard-ui_bg.wasm",
                "application/wasm",
            ),
        ];

        for (uri, expected_content_type) in assets {
            let response = app
                .clone()
                .oneshot(Request::builder().uri(uri).body(Body::empty())?)
                .await?;
            assert_eq!(response.status(), StatusCode::OK);
            let content_type = response
                .headers()
                .get(header::CONTENT_TYPE)
                .ok_or("content-type should be present")?
                .to_str()?;
            assert!(content_type.starts_with(expected_content_type));
            let body = to_bytes(response.into_body(), usize::MAX).await?;
            assert!(!body.is_empty());
        }
        Ok(())
    }

    #[tokio::test]
    async fn instruments_and_bars_routes_return_sample_data(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let app = test_app()?;
        let instruments = app
            .clone()
            .oneshot(Request::builder().uri("/instruments").body(Body::empty())?)
            .await?;
        assert_eq!(instruments.status(), StatusCode::OK);
        let body = body_json(instruments).await?;
        let instruments = body["instruments"]
            .as_array()
            .ok_or("instruments should be an array")?;
        assert_eq!(instruments.len(), 10);

        let bars = app
            .oneshot(Request::builder().uri("/bars/PKO").body(Body::empty())?)
            .await?;
        assert_eq!(bars.status(), StatusCode::OK);
        let body = body_json(bars).await?;
        let bars = body["bars"].as_array().ok_or("bars should be an array")?;
        assert_eq!(bars.len(), 2);
        Ok(())
    }

    #[tokio::test]
    async fn order_book_rejects_unknown_symbol() -> Result<(), Box<dyn std::error::Error>> {
        let app = test_app()?;
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/order-book/NOPE")
                    .body(Body::empty())?,
            )
            .await?;

        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert_eq!(body_json(response).await?["code"], "unknown_symbol");
        Ok(())
    }

    #[tokio::test]
    async fn malformed_backtest_request_returns_bad_request(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let app = test_app()?;
        let response = app
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/backtests/run")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from("{bad-json"))?,
            )
            .await?;

        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert_eq!(body_json(response).await?["code"], "bad_request");
        Ok(())
    }

    #[tokio::test]
    async fn backtest_run_is_stored_and_readable() -> Result<(), Box<dyn std::error::Error>> {
        let app = test_app()?;
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/backtests/run")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"strategy":"Wig20Momentum"}"#))?,
            )
            .await?;
        assert_eq!(response.status(), StatusCode::OK);
        let body = body_json(response).await?;
        let id = body["id"].as_str().ok_or("backtest id should be present")?;

        let result = app
            .oneshot(
                Request::builder()
                    .uri(format!("/backtests/{id}"))
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(result.status(), StatusCode::OK);
        assert_eq!(body_json(result).await?["id"], id);
        Ok(())
    }

    #[tokio::test]
    async fn metadata_and_wats_routes_are_available() -> Result<(), Box<dyn std::error::Error>> {
        let app = test_app()?;
        let build = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/dashboard/build-info")
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(build.status(), StatusCode::OK);
        let body = body_json(build).await?;
        let backend = body["storage_backend"]
            .as_str()
            .ok_or("storage backend should be present")?;
        assert!(backend.starts_with("duckdb:"));

        let sources = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/data-sources")
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(sources.status(), StatusCode::OK);
        let body = body_json(sources).await?;
        let sources = body["sources"]
            .as_array()
            .ok_or("sources should be an array")?;
        assert!(!sources.is_empty());

        let wats = app
            .oneshot(
                Request::builder()
                    .uri("/wats-readiness")
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(wats.status(), StatusCode::OK);
        assert_eq!(
            body_json(wats).await?["market_data_status"],
            "mock-streaming"
        );
        Ok(())
    }
}
