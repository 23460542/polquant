#![forbid(unsafe_code)]

#[cfg(target_arch = "wasm32")]
mod client {
    use chrono::{DateTime, Utc};
    use gloo_net::http::Request;
    use leptos::prelude::*;
    use polquant_core::{
        Bar, DataRegime, Instrument, Money, OrderBookLevel, PortfolioSnapshot, Price, Quantity,
        Venue,
    };
    use serde::{de::DeserializeOwned, Deserialize, Serialize};
    use serde_json::Value;
    use std::cell::RefCell;
    use wasm_bindgen::{closure::Closure, JsCast};
    use wasm_bindgen_futures::spawn_local;
    use web_sys::{
        Event, HtmlInputElement, HtmlSelectElement, KeyboardEvent, MessageEvent, WebSocket,
    };

    thread_local! {
        static MARKET_SOCKET: RefCell<Option<WebSocket>> = RefCell::new(None);
        static ORDER_SOCKET: RefCell<Option<WebSocket>> = RefCell::new(None);
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Module {
        Market,
        Strategy,
        Risk,
        Wats,
        Settings,
    }

    impl Module {
        const ALL: [Self; 5] = [
            Self::Market,
            Self::Strategy,
            Self::Risk,
            Self::Wats,
            Self::Settings,
        ];

        fn label(self) -> &'static str {
            match self {
                Self::Market => "MARKET",
                Self::Strategy => "STRATEGY",
                Self::Risk => "RISK",
                Self::Wats => "WATS",
                Self::Settings => "SETTINGS",
            }
        }

        fn subtitle(self) -> &'static str {
            match self {
                Self::Market => "XWAR tape, depth, and bars",
                Self::Strategy => "Research runs and signal review",
                Self::Risk => "Paper portfolio, orders, and controls",
                Self::Wats => "Readiness assumptions and session state",
                Self::Settings => "Data sources and public import",
            }
        }
    }

    #[derive(Clone, Default)]
    struct EquityPoint {
        label: String,
        value: f64,
    }

    #[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
    struct HealthResponse {
        status: String,
        mode: String,
        market_scope: Vec<Venue>,
        live_trading_enabled: bool,
        generated_at: DateTime<Utc>,
    }

    #[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
    struct DashboardBuildInfoResponse {
        version: String,
        git_sha: Option<String>,
        data_mode: String,
        storage_backend: String,
        dashboard_build: String,
    }

    #[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
    struct DataSourceSummary {
        source_id: String,
        source_type: String,
        label: String,
        provenance_url: Option<String>,
        data_mode: String,
        record_count: usize,
        imported_at: DateTime<Utc>,
        notes: Option<String>,
    }

    #[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
    struct DataSourcesResponse {
        sources: Vec<DataSourceSummary>,
    }

    #[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
    struct StooqImportRequest {
        symbols: Vec<String>,
        from: Option<String>,
        to: Option<String>,
        symbol_map: Option<std::collections::BTreeMap<String, String>>,
    }

    #[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
    struct StooqImportResponse {
        source: DataSourceSummary,
        instruments_imported: usize,
        bars_imported: usize,
        warnings: Vec<String>,
    }

    #[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
    struct InstrumentsResponse {
        instruments: Vec<Instrument>,
    }

    #[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
    struct BarsResponse {
        symbol: String,
        bars: Vec<Bar>,
    }

    #[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
    struct OrderBookResponse {
        symbol: String,
        bids: Vec<OrderBookLevel>,
        asks: Vec<OrderBookLevel>,
        generated_at: DateTime<Utc>,
        data_regime: DataRegime,
    }

    #[derive(Clone, PartialEq, Serialize, Deserialize)]
    struct OrderSummary {
        order_id: String,
        symbol: String,
        side: String,
        quantity: Quantity,
        limit_price: Option<Price>,
        status: String,
        filled_quantity: String,
        updated_at: DateTime<Utc>,
    }

    #[derive(Clone, PartialEq, Serialize, Deserialize)]
    struct OrdersResponse {
        orders: Vec<OrderSummary>,
    }

    #[derive(Clone, PartialEq, Serialize, Deserialize)]
    struct SignalSummary {
        strategy_name: String,
        symbol: String,
        kind: String,
        score: String,
        rank: Option<usize>,
        sector: Option<String>,
        reason: String,
        generated_at: DateTime<Utc>,
        data_regime: DataRegime,
    }

    #[derive(Clone, PartialEq, Serialize, Deserialize)]
    struct SignalsResponse {
        signals: Vec<SignalSummary>,
    }

    #[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
    struct PortfolioResponse {
        snapshot: PortfolioSnapshot,
        risk_mode: String,
        kill_switch_enabled: bool,
    }

    #[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
    enum SampleStrategy {
        Wig20Momentum,
        SectorNeutralRelativeStrength,
        EventVolumeBreakout,
    }

    #[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
    struct BacktestRunRequest {
        strategy: SampleStrategy,
    }

    #[derive(Clone, PartialEq, Serialize, Deserialize)]
    struct BacktestRunResponse {
        id: String,
        strategy: SampleStrategy,
        status: String,
        summary: BacktestSummary,
    }

    #[derive(Clone, PartialEq, Serialize, Deserialize)]
    struct BacktestSummary {
        strategy_name: String,
        total_return: f64,
        max_drawdown: f64,
        orders_submitted: usize,
        orders_filled: usize,
        signals: usize,
    }

    #[derive(Clone, PartialEq, Serialize, Deserialize)]
    struct BacktestResultResponse {
        id: String,
        strategy: SampleStrategy,
        status: String,
        summary: BacktestSummary,
        report: Value,
        completed_at: DateTime<Utc>,
    }

    #[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
    struct WatsReadinessResponse {
        current_data_regime: DataRegime,
        session_id: String,
        reference_data_version: String,
        market_data_status: String,
        order_gateway_status: String,
        drop_copy_status: String,
        risk_gateway_status: String,
        last_snapshot_time: DateTime<Utc>,
        last_incremental_event_time: DateTime<Utc>,
        gap_recovery_status: String,
        kill_switch_status: String,
    }

    #[derive(Clone, PartialEq, Serialize, Deserialize, Default)]
    struct MetricsSnapshot {
        events_per_second: f64,
        market_data_lag_ms: i64,
        order_round_trip_mock_latency_ms: u64,
        rejected_orders_by_reason: std::collections::BTreeMap<String, u64>,
        strategy_signal_count: u64,
        risk_limit_utilization: f64,
        missing_sequence_count: u64,
        recovery_count: u64,
    }

    #[derive(Clone, PartialEq, Serialize, Deserialize)]
    struct MetricsResponse {
        metrics: MetricsSnapshot,
    }

    #[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
    struct AuditEvent {
        sequence: u64,
        kind: String,
        source: String,
        subject: String,
        outcome: String,
        reason: Option<String>,
        data_regime: Option<DataRegime>,
        timestamp: DateTime<Utc>,
        fields: std::collections::BTreeMap<String, String>,
    }

    #[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
    struct AuditEventsResponse {
        events: Vec<AuditEvent>,
    }

    #[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
    struct MarketDataStreamMessage {
        symbol: String,
        price: Price,
        quantity: Quantity,
        event_time: DateTime<Utc>,
        data_regime: DataRegime,
    }

    #[derive(Clone, PartialEq, Serialize, Deserialize)]
    struct StreamEnvelope<T> {
        stream: String,
        sequence: u64,
        payload: T,
    }

    #[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
    struct ErrorResponse {
        code: String,
        error: String,
        message: String,
    }

    pub fn main() {
        mount_to_body(App);
    }

    #[component]
    fn App() -> impl IntoView {
        let (active_module, set_active_module) = signal(Module::Market);
        let (build_info, set_build_info) = signal(None::<DashboardBuildInfoResponse>);
        let (health, set_health) = signal(None::<HealthResponse>);
        let (data_sources, set_data_sources) = signal(Vec::new());
        let (instruments, set_instruments) = signal(Vec::<Instrument>::new());
        let (symbol_filter, set_symbol_filter) = signal(String::new());
        let (selected_symbol, set_selected_symbol) = signal(String::from("PKO"));
        let (bars, set_bars) = signal(Vec::<Bar>::new());
        let (order_book, set_order_book) = signal(None::<OrderBookResponse>);
        let (portfolio, set_portfolio) = signal(None::<PortfolioResponse>);
        let (orders, set_orders) = signal(Vec::new());
        let (signals, set_signals) = signal(Vec::new());
        let (audit_events, set_audit_events) = signal(Vec::new());
        let (metrics, set_metrics) = signal(None::<MetricsResponse>);
        let (wats, set_wats) = signal(None::<WatsReadinessResponse>);
        let (active_backtest, set_active_backtest) = signal(None::<BacktestResultResponse>);
        let (backtest_status, set_backtest_status) = signal(String::from("READY"));
        let (selected_strategy, set_selected_strategy) = signal(SampleStrategy::Wig20Momentum);
        let (command, set_command) = signal(String::new());
        let (toast, set_toast) = signal(None::<String>);
        let (market_stream, set_market_stream) = signal(String::from("CONNECTING"));
        let (order_stream, set_order_stream) = signal(String::from("CONNECTING"));
        let (market_tick, set_market_tick) = signal(None::<MarketDataStreamMessage>);
        let (import_symbols, set_import_symbols) = signal(String::from("PKO,KGH"));
        let (import_from, set_import_from) = signal(String::from("2026-06-01"));
        let (import_to, set_import_to) = signal(String::from("2026-06-10"));
        let (import_status, set_import_status) = signal(String::from("IDLE"));

        load_build_info(set_build_info, set_toast);
        load_health(set_health, set_toast);
        load_data_sources(set_data_sources, set_toast);
        load_instruments(
            set_instruments,
            set_selected_symbol,
            set_bars,
            set_order_book,
            set_toast,
        );
        load_portfolio(set_portfolio, set_toast);
        load_orders(set_orders, set_toast);
        load_signals(set_signals, set_toast);
        load_wats(set_wats, set_toast);
        load_observability(set_metrics, set_audit_events, set_toast);
        connect_market_stream(set_market_stream, set_market_tick, 0);
        connect_order_stream(set_order_stream, set_orders, 0);

        view! {
            <main class="terminal-shell" data-testid="terminal-shell">
                <header class="top-chrome">
                    <div class="brand-block">
                        <span class="brand-kicker">"POLQUANT"</span>
                        <h1>"Terminal"</h1>
                    </div>
                    <div class="command-wrap">
                        <label class="sr-only" for="terminal-command">"Command"</label>
                        <input
                            id="terminal-command"
                            class="command-input"
                            data-testid="command-input"
                            placeholder="Symbol or module command"
                            prop:value=move || command.get()
                            on:input=move |event| set_command.set(input_value(&event))
                            on:keydown=move |event: KeyboardEvent| {
                                if event.key() == "Enter" {
                                    run_command(
                                        command.get(),
                                        instruments.get(),
                                        set_selected_symbol,
                                        set_active_module,
                                        set_bars,
                                        set_order_book,
                                        set_toast,
                                    );
                                    set_command.set(String::new());
                                }
                            }
                        />
                    </div>
                    <div class="status-strip" aria-label="Runtime status">
                        <StatusDatum
                            label="HEALTH"
                            value=move || health.get().map_or_else(|| "LOADING".to_string(), |value| format!("{} / {}", value.status.to_uppercase(), value.mode.to_uppercase()))
                            tone="good"
                        />
                        <StatusDatum
                            label="DATA"
                            value=move || build_info.get().map_or_else(|| "SYNTHETIC".to_string(), |value| value.data_mode.to_uppercase())
                            tone="warn"
                        />
                        <StatusDatum
                            label="MD"
                            value=move || market_stream.get()
                            tone="info"
                        />
                        <StatusDatum
                            label="OMS"
                            value=move || order_stream.get()
                            tone="info"
                        />
                    </div>
                </header>

                <nav class="module-tabs" aria-label="Terminal modules">
                    {move || Module::ALL.into_iter().map(|module| {
                        view! {
                            <button
                                type="button"
                                class=move || if active_module.get() == module { "module-tab active" } else { "module-tab" }
                                aria-pressed=move || active_module.get() == module
                                on:click=move |_| set_active_module.set(module)
                            >
                                <span>{module.label()}</span>
                                <small>{module.subtitle()}</small>
                            </button>
                        }
                    }).collect_view()}
                </nav>

                <section class="terminal-grid">
                    <aside class="left-rail panel" aria-label="Instrument watchlist">
                        <div class="panel-head">
                            <div>
                                <span class="eyebrow">"WATCHLIST"</span>
                                <h2>"XWAR Universe"</h2>
                            </div>
                            <span class="count-pill">{move || instruments.get().len()}</span>
                        </div>
                        <label class="sr-only" for="instrument-filter">"Filter instruments"</label>
                        <input
                            id="instrument-filter"
                            data-testid="instrument-filter"
                            class="rail-filter"
                            placeholder="Filter symbol/name"
                            prop:value=move || symbol_filter.get()
                            on:input=move |event| set_symbol_filter.set(input_value(&event))
                        />
                        <div class="watchlist-table" tabindex="0" aria-label="Scrollable instrument watchlist">
                            <table>
                                <thead>
                                    <tr>
                                        <th>"Symbol"</th>
                                        <th>"Last"</th>
                                        <th>"Venue"</th>
                                    </tr>
                                </thead>
                                <tbody data-testid="instrument-table">
                                    {move || {
                                        let filter = symbol_filter.get().trim().to_ascii_uppercase();
                                        let selected = selected_symbol.get();
                                        instruments
                                            .get()
                                            .into_iter()
                                            .filter(|instrument| {
                                                let haystack = format!(
                                                    "{} {}",
                                                    instrument.symbol.as_str(),
                                                    instrument.name.clone().unwrap_or_default()
                                                )
                                                .to_ascii_uppercase();
                                                filter.is_empty() || haystack.contains(&filter)
                                            })
                                            .map(|instrument| {
                                                let symbol = instrument.symbol.as_str().to_string();
                                                let is_selected = symbol == selected;
                                                let price = latest_close_for_symbol(&bars.get(), &symbol)
                                                    .map_or_else(|| "--".to_string(), fmt_price);
                                                view! {
                                                    <tr
                                                        class=if is_selected { "selected-row" } else { "" }
                                                        on:click={
                                                            let symbol = symbol.clone();
                                                            move |_| {
                                                                set_selected_symbol.set(symbol.clone());
                                                                load_bars_for_symbol(symbol.clone(), set_bars, set_toast);
                                                                load_order_book_for_symbol(symbol.clone(), set_order_book, set_toast);
                                                            }
                                                        }
                                                    >
                                                        <td class="symbol-cell">{symbol.clone()}</td>
                                                        <td class="mono">{price}</td>
                                                        <td>{instrument.venue.to_string()}</td>
                                                    </tr>
                                                }
                                            })
                                            .collect_view()
                                    }}
                                </tbody>
                            </table>
                        </div>
                    </aside>

                    <section class="workspace" aria-label="Active workspace">
                        <div class="workspace-head">
                            <div>
                                <span class="eyebrow">{move || active_module.get().label()}</span>
                                <h2>{move || selected_symbol.get()}</h2>
                            </div>
                            <div class="workspace-actions">
                                <button
                                    type="button"
                                    class="ghost-button"
                                    on:click=move |_| {
                                        let symbol = selected_symbol.get();
                                        load_bars_for_symbol(symbol.clone(), set_bars, set_toast);
                                        load_order_book_for_symbol(symbol, set_order_book, set_toast);
                                    }
                                >
                                    "Refresh"
                                </button>
                                <button
                                    type="button"
                                    class="primary-button"
                                    data-testid="run-backtest"
                                    on:click=move |_| {
                                        run_backtest(
                                            selected_strategy.get(),
                                            set_backtest_status,
                                            set_active_backtest,
                                            set_orders,
                                            set_portfolio,
                                            set_metrics,
                                            set_audit_events,
                                            set_signals,
                                            set_toast,
                                        );
                                        set_active_module.set(Module::Strategy);
                                    }
                                >
                                    "Run Backtest"
                                </button>
                            </div>
                        </div>

                        {move || match active_module.get() {
                            Module::Market => view! {
                                <MarketModule
                                    bars=bars
                                    order_book=order_book
                                    market_tick=market_tick
                                    selected_symbol=selected_symbol
                                />
                            }.into_any(),
                            Module::Strategy => view! {
                                <StrategyModule
                                    active_backtest=active_backtest
                                    backtest_status=backtest_status
                                    selected_strategy=selected_strategy
                                    set_selected_strategy=set_selected_strategy
                                    signals=signals
                                    set_backtest_status=set_backtest_status
                                    set_active_backtest=set_active_backtest
                                    set_orders=set_orders
                                    set_portfolio=set_portfolio
                                    set_metrics=set_metrics
                                    set_audit_events=set_audit_events
                                    set_signals=set_signals
                                    set_toast=set_toast
                                />
                            }.into_any(),
                            Module::Risk => view! {
                                <RiskModule portfolio=portfolio orders=orders metrics=metrics />
                            }.into_any(),
                            Module::Wats => view! {
                                <WatsModule wats=wats />
                            }.into_any(),
                            Module::Settings => view! {
                                <SettingsModule
                                    data_sources=data_sources
                                    import_symbols=import_symbols
                                    import_from=import_from
                                    import_to=import_to
                                    import_status=import_status
                                    set_import_symbols=set_import_symbols
                                    set_import_from=set_import_from
                                    set_import_to=set_import_to
                                    set_import_status=set_import_status
                                    set_data_sources=set_data_sources
                                    set_instruments=set_instruments
                                    set_selected_symbol=set_selected_symbol
                                    set_bars=set_bars
                                    set_order_book=set_order_book
                                    set_toast=set_toast
                                />
                            }.into_any(),
                        }}
                    </section>

                    <aside class="right-rail">
                        <section class="panel">
                            <div class="panel-head compact">
                                <div>
                                    <span class="eyebrow">"RISK"</span>
                                    <h2>"Paper Controls"</h2>
                                </div>
                                <span class="mode-pill">"PAPER"</span>
                            </div>
                            <div class="metric-stack">
                                <MiniMetric label="Equity" value=move || portfolio.get().map_or_else(|| "--".to_string(), |value| fmt_money(value.snapshot.equity)) />
                                <MiniMetric label="Cash" value=move || portfolio.get().map_or_else(|| "--".to_string(), |value| fmt_money(value.snapshot.cash)) />
                                <MiniMetric label="Kill" value=move || portfolio.get().map_or_else(|| "--".to_string(), |value| if value.kill_switch_enabled { "ON".to_string() } else { "OFF".to_string() }) />
                                <MiniMetric label="Util" value=move || metrics.get().map_or_else(|| "--".to_string(), |value| format_percent(value.metrics.risk_limit_utilization)) />
                            </div>
                        </section>
                        <section class="panel">
                            <div class="panel-head compact">
                                <div>
                                    <span class="eyebrow">"PROVENANCE"</span>
                                    <h2>"Data Source"</h2>
                                </div>
                            </div>
                            <div class="source-list" data-testid="source-list">
                                {move || {
                                    let sources = data_sources.get();
                                    if sources.is_empty() {
                                        view! { <p class="empty-state">"NO SOURCE METADATA"</p> }.into_any()
                                    } else {
                                        sources
                                            .into_iter()
                                            .take(4)
                                            .map(|source| {
                                                view! {
                                                    <article class="source-row">
                                                        <strong>{source.label}</strong>
                                                        <span>{source.data_mode}</span>
                                                        <span class="mono">{format!("{} records", source.record_count)}</span>
                                                    </article>
                                                }
                                            })
                                            .collect_view()
                                            .into_any()
                                    }
                                }}
                            </div>
                        </section>
                    </aside>

                    <section class="bottom-blotter panel" aria-label="Orders and audit events">
                        <div class="panel-head compact">
                            <div>
                                <span class="eyebrow">"BLOTTER"</span>
                                <h2>"Orders / Audit"</h2>
                            </div>
                            <span class="mode-pill">{move || format!("{} ORDERS", orders.get().len())}</span>
                        </div>
                        <div class="blotter-grid">
                            <div class="dense-table" tabindex="0" aria-label="Scrollable recent orders">
                                <table>
                                    <thead>
                                        <tr>
                                            <th>"Order"</th>
                                            <th>"Symbol"</th>
                                            <th>"Side"</th>
                                            <th>"Status"</th>
                                            <th>"Filled"</th>
                                        </tr>
                                    </thead>
                                    <tbody data-testid="orders-table">
                                        {move || {
                                            let rows = orders.get();
                                            if rows.is_empty() {
                                                view! { <tr><td colspan="5" class="empty-cell">"NO ORDERS"</td></tr> }.into_any()
                                            } else {
                                                rows.into_iter()
                                                    .take(8)
                                                    .map(|order| view! {
                                                        <tr>
                                                            <td class="mono">{order.order_id}</td>
                                                            <td class="symbol-cell">{order.symbol}</td>
                                                            <td>{order.side}</td>
                                                            <td>{order.status}</td>
                                                            <td class="mono">{order.filled_quantity}</td>
                                                        </tr>
                                                    })
                                                    .collect_view()
                                                    .into_any()
                                            }
                                        }}
                                    </tbody>
                                </table>
                            </div>
                            <div class="dense-table" tabindex="0" aria-label="Scrollable recent audit events">
                                <table>
                                    <thead>
                                        <tr>
                                            <th>"Seq"</th>
                                            <th>"Kind"</th>
                                            <th>"Subject"</th>
                                            <th>"Outcome"</th>
                                        </tr>
                                    </thead>
                                    <tbody data-testid="audit-table">
                                        {move || {
                                            let rows = audit_events.get();
                                            if rows.is_empty() {
                                                view! { <tr><td colspan="4" class="empty-cell">"NO AUDIT EVENTS"</td></tr> }.into_any()
                                            } else {
                                                rows.into_iter()
                                                    .take(8)
                                                    .map(|event| view! {
                                                        <tr>
                                                            <td class="mono">{event.sequence}</td>
                                                            <td>{format!("{:?}", event.kind)}</td>
                                                            <td>{event.subject}</td>
                                                            <td>{event.outcome}</td>
                                                        </tr>
                                                    })
                                                    .collect_view()
                                                    .into_any()
                                            }
                                        }}
                                    </tbody>
                                </table>
                            </div>
                        </div>
                    </section>
                </section>
                {move || toast.get().map(|message| view! { <div class="toast" role="status">{message}</div> })}
            </main>
        }
    }

    #[component]
    fn StatusDatum(
        label: &'static str,
        value: impl Fn() -> String + Send + Sync + 'static,
        tone: &'static str,
    ) -> impl IntoView {
        view! {
            <div class=format!("status-datum {tone}")>
                <span>{label}</span>
                <strong data-testid=move || format!("status-{}", label.to_ascii_lowercase())>{value}</strong>
            </div>
        }
    }

    #[component]
    fn MiniMetric(
        label: &'static str,
        value: impl Fn() -> String + Send + Sync + 'static,
    ) -> impl IntoView {
        view! {
            <article class="mini-metric">
                <span>{label}</span>
                <strong class="mono">{value}</strong>
            </article>
        }
    }

    #[component]
    fn MarketModule(
        bars: ReadSignal<Vec<Bar>>,
        order_book: ReadSignal<Option<OrderBookResponse>>,
        market_tick: ReadSignal<Option<MarketDataStreamMessage>>,
        selected_symbol: ReadSignal<String>,
    ) -> impl IntoView {
        view! {
            <div class="market-layout">
                <section class="panel chart-panel">
                    <div class="panel-head">
                        <div>
                            <span class="eyebrow">"PRICE"</span>
                            <h3>{move || format!("{} Daily Close", selected_symbol.get())}</h3>
                        </div>
                        <span class="mode-pill" data-testid="market-tick">
                            {move || market_tick.get().map_or_else(
                                || "WAITING FOR TAPE".to_string(),
                                |tick| format!("{} {}", tick.symbol, fmt_price(tick.price)),
                            )}
                        </span>
                    </div>
                    <LineChart bars=bars />
                </section>

                <section class="panel">
                    <div class="panel-head compact">
                        <div>
                            <span class="eyebrow">"DEPTH"</span>
                            <h3>"Synthetic BBO Ladder"</h3>
                        </div>
                        <span class="mode-pill">{move || order_book.get().map_or_else(|| "NO BOOK".to_string(), |book| format!("{:?}", book.data_regime))}</span>
                    </div>
                    <div class="book-grid" data-testid="order-book">
                        <BookSide title="BID" rows=move || order_book.get().map_or_else(Vec::new, |book| book.bids) side="bid" />
                        <BookSide title="ASK" rows=move || order_book.get().map_or_else(Vec::new, |book| book.asks) side="ask" />
                    </div>
                </section>

                <section class="panel span-2">
                    <div class="panel-head compact">
                        <div>
                            <span class="eyebrow">"BARS"</span>
                            <h3>"OHLCV"</h3>
                        </div>
                    </div>
                    <div class="dense-table scroll-table" tabindex="0" aria-label="Scrollable OHLCV bars">
                        <table>
                            <thead>
                                <tr>
                                    <th>"Date"</th>
                                    <th>"Open"</th>
                                    <th>"High"</th>
                                    <th>"Low"</th>
                                    <th>"Close"</th>
                                    <th>"Volume"</th>
                                </tr>
                            </thead>
                            <tbody data-testid="bars-table">
                                {move || {
                                    let rows = bars.get();
                                    if rows.is_empty() {
                                        view! { <tr><td colspan="6" class="empty-cell">"NO BARS"</td></tr> }.into_any()
                                    } else {
                                        rows.into_iter()
                                            .rev()
                                            .map(|bar| view! {
                                                <tr>
                                                    <td class="mono">{bar.start.format("%Y-%m-%d").to_string()}</td>
                                                    <td class="mono">{fmt_price(bar.open)}</td>
                                                    <td class="mono">{fmt_price(bar.high)}</td>
                                                    <td class="mono">{fmt_price(bar.low)}</td>
                                                    <td class="mono">{fmt_price(bar.close)}</td>
                                                    <td class="mono">{fmt_qty(bar.volume)}</td>
                                                </tr>
                                            })
                                            .collect_view()
                                            .into_any()
                                    }
                                }}
                            </tbody>
                        </table>
                    </div>
                </section>
            </div>
        }
    }

    #[component]
    fn LineChart(bars: ReadSignal<Vec<Bar>>) -> impl IntoView {
        view! {
            <svg class="terminal-chart" data-testid="close-chart" viewBox="0 0 720 260" role="img" aria-label="Close price chart">
                {move || {
                    let rows = bars.get();
                    if rows.is_empty() {
                        view! {
                            <text x="28" y="46" class="chart-muted">"NO DATA"</text>
                        }.into_any()
                    } else {
                        let points = rows
                            .iter()
                            .map(|bar| decimal_to_f64(bar.close.value()))
                            .collect::<Vec<_>>();
                        let line = chart_polyline(&points, 720.0, 260.0, 34.0);
                        let min = points.iter().copied().fold(f64::INFINITY, f64::min);
                        let max = points.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                        let last_label = rows
                            .last()
                            .map_or_else(|| String::from("--"), |bar| bar.start.format("%Y-%m-%d").to_string());
                        view! {
                            <g>
                                <line x1="34" y1="226" x2="686" y2="226" class="chart-axis" />
                                <line x1="34" y1="34" x2="34" y2="226" class="chart-axis" />
                                <line x1="34" y1="82" x2="686" y2="82" class="chart-gridline" />
                                <line x1="34" y1="146" x2="686" y2="146" class="chart-gridline" />
                                <polyline class="price-line" points=line />
                                <text x="44" y="24" class="chart-label">{last_label}</text>
                                <text x="560" y="24" class="chart-label">{format!("{max:.4}")}</text>
                                <text x="44" y="250" class="chart-label">{format!("{min:.4}")}</text>
                            </g>
                        }.into_any()
                    }
                }}
            </svg>
        }
    }

    #[component]
    fn BookSide(
        title: &'static str,
        rows: impl Fn() -> Vec<OrderBookLevel> + Send + Sync + 'static,
        side: &'static str,
    ) -> impl IntoView {
        view! {
            <div class=format!("book-side {side}")>
                <h4>{title}</h4>
                <table>
                    <thead>
                        <tr>
                            <th>"Price"</th>
                            <th>"Qty"</th>
                            <th>"Cnt"</th>
                        </tr>
                    </thead>
                    <tbody>
                        {move || {
                            let levels = rows();
                            if levels.is_empty() {
                                view! { <tr><td colspan="3" class="empty-cell">"EMPTY"</td></tr> }.into_any()
                            } else {
                                levels.into_iter()
                                    .map(|level| view! {
                                        <tr>
                                            <td class="mono">{fmt_price(level.price)}</td>
                                            <td class="mono">{fmt_qty(level.quantity)}</td>
                                            <td class="mono">{level.order_count.map_or_else(|| "--".to_string(), |count| count.to_string())}</td>
                                        </tr>
                                    })
                                    .collect_view()
                                    .into_any()
                            }
                        }}
                    </tbody>
                </table>
            </div>
        }
    }

    #[component]
    fn StrategyModule(
        active_backtest: ReadSignal<Option<BacktestResultResponse>>,
        backtest_status: ReadSignal<String>,
        selected_strategy: ReadSignal<SampleStrategy>,
        set_selected_strategy: WriteSignal<SampleStrategy>,
        signals: ReadSignal<Vec<SignalSummary>>,
        set_backtest_status: WriteSignal<String>,
        set_active_backtest: WriteSignal<Option<BacktestResultResponse>>,
        set_orders: WriteSignal<Vec<OrderSummary>>,
        set_portfolio: WriteSignal<Option<PortfolioResponse>>,
        set_metrics: WriteSignal<Option<MetricsResponse>>,
        set_audit_events: WriteSignal<Vec<AuditEvent>>,
        set_signals: WriteSignal<Vec<SignalSummary>>,
        set_toast: WriteSignal<Option<String>>,
    ) -> impl IntoView {
        view! {
            <div class="strategy-layout">
                <section class="panel">
                    <div class="panel-head">
                        <div>
                            <span class="eyebrow">"RESEARCH"</span>
                            <h3>"Backtest Lab"</h3>
                        </div>
                        <span class="mode-pill" data-testid="backtest-status">{move || backtest_status.get()}</span>
                    </div>
                    <div class="control-row">
                        <label class="sr-only" for="strategy-select">"Strategy"</label>
                        <select
                            id="strategy-select"
                            data-testid="strategy-select"
                            prop:value=move || strategy_value(selected_strategy.get()).to_string()
                            on:change=move |event| set_selected_strategy.set(strategy_from_value(&select_value(&event)))
                        >
                            <option value="Wig20Momentum">"WIG20 momentum"</option>
                            <option value="SectorNeutralRelativeStrength">"Sector-neutral relative strength"</option>
                            <option value="EventVolumeBreakout">"Event-volume breakout"</option>
                        </select>
                        <button
                            type="button"
                            class="primary-button"
                            on:click=move |_| run_backtest(
                                selected_strategy.get(),
                                set_backtest_status,
                                set_active_backtest,
                                set_orders,
                                set_portfolio,
                                set_metrics,
                                set_audit_events,
                                set_signals,
                                set_toast,
                            )
                        >
                            "Run Backtest"
                        </button>
                    </div>
                    <div class="metric-grid">
                        <MiniMetric label="Return" value=move || active_backtest.get().map_or_else(|| "--".to_string(), |bt| format_percent(bt.summary.total_return)) />
                        <MiniMetric label="Drawdown" value=move || active_backtest.get().map_or_else(|| "--".to_string(), |bt| format_percent(bt.summary.max_drawdown)) />
                        <MiniMetric label="Filled" value=move || active_backtest.get().map_or_else(|| "--".to_string(), |bt| format!("{}/{}", bt.summary.orders_filled, bt.summary.orders_submitted)) />
                        <MiniMetric label="Signals" value=move || active_backtest.get().map_or_else(|| "--".to_string(), |bt| bt.summary.signals.to_string()) />
                    </div>
                </section>

                <section class="panel">
                    <div class="panel-head compact">
                        <div>
                            <span class="eyebrow">"EQUITY"</span>
                            <h3>{move || active_backtest.get().map_or_else(|| "No active run".to_string(), |bt| bt.id)}</h3>
                        </div>
                    </div>
                    <EquityChart active_backtest=active_backtest />
                </section>

                <section class="panel span-2">
                    <div class="panel-head compact">
                        <div>
                            <span class="eyebrow">"SIGNALS"</span>
                            <h3>"Latest Strategy Output"</h3>
                        </div>
                    </div>
                    <div class="dense-table scroll-table" tabindex="0" aria-label="Scrollable strategy signals">
                        <table>
                            <thead>
                                <tr>
                                    <th>"Strategy"</th>
                                    <th>"Symbol"</th>
                                    <th>"Kind"</th>
                                    <th>"Score"</th>
                                    <th>"Reason"</th>
                                </tr>
                            </thead>
                            <tbody data-testid="signals-table">
                                {move || {
                                    let rows = signals.get();
                                    if rows.is_empty() {
                                        view! { <tr><td colspan="5" class="empty-cell">"NO SIGNALS"</td></tr> }.into_any()
                                    } else {
                                        rows.into_iter()
                                            .take(12)
                                            .map(|signal| view! {
                                                <tr>
                                                    <td>{signal.strategy_name}</td>
                                                    <td class="symbol-cell">{signal.symbol}</td>
                                                    <td>{signal.kind}</td>
                                                    <td class="mono">{signal.score}</td>
                                                    <td>{signal.reason}</td>
                                                </tr>
                                            })
                                            .collect_view()
                                            .into_any()
                                    }
                                }}
                            </tbody>
                        </table>
                    </div>
                </section>
            </div>
        }
    }

    #[component]
    fn EquityChart(active_backtest: ReadSignal<Option<BacktestResultResponse>>) -> impl IntoView {
        view! {
            <svg class="terminal-chart" data-testid="equity-chart" viewBox="0 0 720 260" role="img" aria-label="Equity curve">
                {move || {
                    let points = active_backtest
                        .get()
                        .as_ref()
                        .map(equity_points)
                        .unwrap_or_default();
                    if points.is_empty() {
                        view! { <text x="28" y="46" class="chart-muted">"NO RUN"</text> }.into_any()
                    } else {
                        let values = points.iter().map(|point| point.value).collect::<Vec<_>>();
                        let line = chart_polyline(&values, 720.0, 260.0, 34.0);
                        let min = values.iter().copied().fold(f64::INFINITY, f64::min);
                        let max = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                        let label = points.last().map_or_else(|| "--".to_string(), |point| point.label.clone());
                        view! {
                            <g>
                                <line x1="34" y1="226" x2="686" y2="226" class="chart-axis" />
                                <line x1="34" y1="34" x2="34" y2="226" class="chart-axis" />
                                <polyline class="equity-line" points=line />
                                <text x="44" y="24" class="chart-label">{label}</text>
                                <text x="560" y="24" class="chart-label">{format!("{max:.2}")}</text>
                                <text x="44" y="250" class="chart-label">{format!("{min:.2}")}</text>
                            </g>
                        }.into_any()
                    }
                }}
            </svg>
        }
    }

    #[component]
    fn RiskModule(
        portfolio: ReadSignal<Option<PortfolioResponse>>,
        orders: ReadSignal<Vec<OrderSummary>>,
        metrics: ReadSignal<Option<MetricsResponse>>,
    ) -> impl IntoView {
        view! {
            <div class="risk-layout">
                <section class="panel">
                    <div class="panel-head">
                        <div>
                            <span class="eyebrow">"PORTFOLIO"</span>
                            <h3>"Paper Snapshot"</h3>
                        </div>
                        <span class="mode-pill">"NO LIVE ROUTING"</span>
                    </div>
                    <div class="metric-grid">
                        <MiniMetric label="Equity" value=move || portfolio.get().map_or_else(|| "--".to_string(), |value| fmt_money(value.snapshot.equity)) />
                        <MiniMetric label="Cash" value=move || portfolio.get().map_or_else(|| "--".to_string(), |value| fmt_money(value.snapshot.cash)) />
                        <MiniMetric label="Risk Mode" value=move || portfolio.get().map_or_else(|| "--".to_string(), |value| value.risk_mode.to_uppercase()) />
                        <MiniMetric label="Kill Switch" value=move || portfolio.get().map_or_else(|| "--".to_string(), |value| if value.kill_switch_enabled { "ON".to_string() } else { "OFF".to_string() }) />
                    </div>
                </section>
                <section class="panel">
                    <div class="panel-head">
                        <div>
                            <span class="eyebrow">"OBSERVABILITY"</span>
                            <h3>"Risk Metrics"</h3>
                        </div>
                    </div>
                    <div class="metric-grid">
                        <MiniMetric label="Events/s" value=move || metrics.get().map_or_else(|| "--".to_string(), |value| format!("{:.2}", value.metrics.events_per_second)) />
                        <MiniMetric label="Lag ms" value=move || metrics.get().map_or_else(|| "--".to_string(), |value| value.metrics.market_data_lag_ms.to_string()) />
                        <MiniMetric label="Missing Seq" value=move || metrics.get().map_or_else(|| "--".to_string(), |value| value.metrics.missing_sequence_count.to_string()) />
                        <MiniMetric label="Recoveries" value=move || metrics.get().map_or_else(|| "--".to_string(), |value| value.metrics.recovery_count.to_string()) />
                    </div>
                </section>
                <section class="panel span-2">
                    <div class="panel-head compact">
                        <div>
                            <span class="eyebrow">"ORDER STATE"</span>
                            <h3>"Paper OMS"</h3>
                        </div>
                    </div>
                    <div class="dense-table scroll-table" tabindex="0" aria-label="Scrollable order state">
                        <table>
                            <thead>
                                <tr>
                                    <th>"Order"</th>
                                    <th>"Symbol"</th>
                                    <th>"Side"</th>
                                    <th>"Qty"</th>
                                    <th>"Limit"</th>
                                    <th>"Status"</th>
                                    <th>"Updated"</th>
                                </tr>
                            </thead>
                            <tbody>
                                {move || {
                                    let rows = orders.get();
                                    if rows.is_empty() {
                                        view! { <tr><td colspan="7" class="empty-cell">"NO ORDERS"</td></tr> }.into_any()
                                    } else {
                                        rows.into_iter()
                                            .map(|order| view! {
                                                <tr>
                                                    <td class="mono">{order.order_id}</td>
                                                    <td class="symbol-cell">{order.symbol}</td>
                                                    <td>{order.side}</td>
                                                    <td class="mono">{fmt_qty(order.quantity)}</td>
                                                    <td class="mono">{order.limit_price.map_or_else(|| "--".to_string(), fmt_price)}</td>
                                                    <td>{order.status}</td>
                                                    <td class="mono">{order.updated_at.format("%H:%M:%S").to_string()}</td>
                                                </tr>
                                            })
                                            .collect_view()
                                            .into_any()
                                    }
                                }}
                            </tbody>
                        </table>
                    </div>
                </section>
            </div>
        }
    }

    #[component]
    fn WatsModule(wats: ReadSignal<Option<WatsReadinessResponse>>) -> impl IntoView {
        view! {
            <section class="panel">
                <div class="panel-head">
                    <div>
                        <span class="eyebrow">"READINESS"</span>
                        <h3>"WATS Boundary Monitor"</h3>
                    </div>
                    <span class="danger-pill">"MOCK ONLY"</span>
                </div>
                <div class="kv-grid" data-testid="wats-grid">
                    {move || {
                        wats.get().map_or_else(
                            || view! { <p class="empty-state">"NO WATS STATE"</p> }.into_any(),
                            |value| {
                                vec![
                                    ("Regime", format!("{:?}", value.current_data_regime)),
                                    ("Session", value.session_id),
                                    ("Reference", value.reference_data_version),
                                    ("Market Data", value.market_data_status),
                                    ("Orders", value.order_gateway_status),
                                    ("Drop Copy", value.drop_copy_status),
                                    ("Risk Gateway", value.risk_gateway_status),
                                    ("Gap Recovery", value.gap_recovery_status),
                                    ("Kill Switch", value.kill_switch_status),
                                ]
                                .into_iter()
                                .map(|(label, value)| view! {
                                    <article class="kv-cell">
                                        <span>{label}</span>
                                        <strong>{value}</strong>
                                    </article>
                                })
                                .collect_view()
                                .into_any()
                            },
                        )
                    }}
                </div>
            </section>
        }
    }

    #[component]
    fn SettingsModule(
        data_sources: ReadSignal<Vec<DataSourceSummary>>,
        import_symbols: ReadSignal<String>,
        import_from: ReadSignal<String>,
        import_to: ReadSignal<String>,
        import_status: ReadSignal<String>,
        set_import_symbols: WriteSignal<String>,
        set_import_from: WriteSignal<String>,
        set_import_to: WriteSignal<String>,
        set_import_status: WriteSignal<String>,
        set_data_sources: WriteSignal<Vec<DataSourceSummary>>,
        set_instruments: WriteSignal<Vec<Instrument>>,
        set_selected_symbol: WriteSignal<String>,
        set_bars: WriteSignal<Vec<Bar>>,
        set_order_book: WriteSignal<Option<OrderBookResponse>>,
        set_toast: WriteSignal<Option<String>>,
    ) -> impl IntoView {
        view! {
            <div class="settings-layout">
                <section class="panel">
                    <div class="panel-head">
                        <div>
                            <span class="eyebrow">"PUBLIC DATA"</span>
                            <h3>"Stooq Import"</h3>
                        </div>
                        <span class="mode-pill" data-testid="import-status">{move || import_status.get()}</span>
                    </div>
                    <div class="import-grid">
                        <label>
                            <span>"Symbols"</span>
                            <input
                                data-testid="stooq-symbols"
                                prop:value=move || import_symbols.get()
                                on:input=move |event| set_import_symbols.set(input_value(&event))
                            />
                        </label>
                        <label>
                            <span>"From"</span>
                            <input
                                prop:value=move || import_from.get()
                                on:input=move |event| set_import_from.set(input_value(&event))
                            />
                        </label>
                        <label>
                            <span>"To"</span>
                            <input
                                prop:value=move || import_to.get()
                                on:input=move |event| set_import_to.set(input_value(&event))
                            />
                        </label>
                        <button
                            type="button"
                            class="primary-button"
                            data-testid="import-stooq"
                            on:click=move |_| {
                                import_stooq(
                                    import_symbols.get(),
                                    import_from.get(),
                                    import_to.get(),
                                    set_import_status,
                                    set_data_sources,
                                    set_instruments,
                                    set_selected_symbol,
                                    set_bars,
                                    set_order_book,
                                    set_toast,
                                );
                            }
                        >
                            "Import"
                        </button>
                    </div>
                </section>
                <section class="panel">
                    <div class="panel-head compact">
                        <div>
                            <span class="eyebrow">"SOURCES"</span>
                            <h3>"Known Data Sets"</h3>
                        </div>
                    </div>
                    <div class="dense-table scroll-table" tabindex="0" aria-label="Scrollable data sources">
                        <table>
                            <thead>
                                <tr>
                                    <th>"Source"</th>
                                    <th>"Mode"</th>
                                    <th>"Records"</th>
                                    <th>"Notes"</th>
                                </tr>
                            </thead>
                            <tbody data-testid="sources-table">
                                {move || {
                                    let rows = data_sources.get();
                                    if rows.is_empty() {
                                        view! { <tr><td colspan="4" class="empty-cell">"NO SOURCES"</td></tr> }.into_any()
                                    } else {
                                        rows.into_iter()
                                            .map(|source| view! {
                                                <tr>
                                                    <td>{source.label}</td>
                                                    <td>{source.data_mode}</td>
                                                    <td class="mono">{source.record_count}</td>
                                                    <td>{source.notes.unwrap_or_else(|| source.provenance_url.unwrap_or_else(|| "--".to_string()))}</td>
                                                </tr>
                                            })
                                            .collect_view()
                                            .into_any()
                                    }
                                }}
                            </tbody>
                        </table>
                    </div>
                </section>
            </div>
        }
    }

    async fn api_json<T>(path: &str) -> Result<T, String>
    where
        T: DeserializeOwned,
    {
        let response = Request::get(path)
            .send()
            .await
            .map_err(|error| format!("network error on {path}: {error}"))?;
        parse_response(path, response).await
    }

    async fn post_json<T, B>(path: &str, body: &B) -> Result<T, String>
    where
        T: DeserializeOwned,
        B: Serialize,
    {
        let payload = serde_json::to_string(body)
            .map_err(|error| format!("failed to encode request for {path}: {error}"))?;
        let response = Request::post(path)
            .header("content-type", "application/json")
            .body(payload)
            .map_err(|error| format!("failed to build request for {path}: {error}"))?
            .send()
            .await
            .map_err(|error| format!("network error on {path}: {error}"))?;
        parse_response(path, response).await
    }

    async fn parse_response<T>(path: &str, response: gloo_net::http::Response) -> Result<T, String>
    where
        T: DeserializeOwned,
    {
        let status = response.status();
        let text = response
            .text()
            .await
            .map_err(|error| format!("failed to read response from {path}: {error}"))?;
        if !(200..300).contains(&status) {
            let message = serde_json::from_str::<ErrorResponse>(&text)
                .map(|error| error.message)
                .unwrap_or(text);
            return Err(format!("{status} {message}"));
        }
        serde_json::from_str::<T>(&text)
            .map_err(|error| format!("invalid response from {path}: {error}"))
    }

    fn load_build_info(
        set_build_info: WriteSignal<Option<DashboardBuildInfoResponse>>,
        set_toast: WriteSignal<Option<String>>,
    ) {
        spawn_local(async move {
            match api_json::<DashboardBuildInfoResponse>("/dashboard/build-info").await {
                Ok(value) => set_build_info.set(Some(value)),
                Err(error) => set_toast.set(Some(error)),
            }
        });
    }

    fn load_health(
        set_health: WriteSignal<Option<HealthResponse>>,
        set_toast: WriteSignal<Option<String>>,
    ) {
        spawn_local(async move {
            match api_json::<HealthResponse>("/health").await {
                Ok(value) => set_health.set(Some(value)),
                Err(error) => set_toast.set(Some(error)),
            }
        });
    }

    fn load_data_sources(
        set_data_sources: WriteSignal<Vec<DataSourceSummary>>,
        set_toast: WriteSignal<Option<String>>,
    ) {
        spawn_local(async move {
            match api_json::<DataSourcesResponse>("/data-sources").await {
                Ok(value) => set_data_sources.set(value.sources),
                Err(error) => set_toast.set(Some(error)),
            }
        });
    }

    fn load_instruments(
        set_instruments: WriteSignal<Vec<Instrument>>,
        set_selected_symbol: WriteSignal<String>,
        set_bars: WriteSignal<Vec<Bar>>,
        set_order_book: WriteSignal<Option<OrderBookResponse>>,
        set_toast: WriteSignal<Option<String>>,
    ) {
        spawn_local(async move {
            match api_json::<InstrumentsResponse>("/instruments").await {
                Ok(value) => {
                    let first_symbol = value
                        .instruments
                        .first()
                        .map(|instrument| instrument.symbol.as_str().to_string());
                    set_instruments.set(value.instruments);
                    if let Some(symbol) = first_symbol {
                        set_selected_symbol.set(symbol.clone());
                        load_bars_for_symbol(symbol.clone(), set_bars, set_toast);
                        load_order_book_for_symbol(symbol, set_order_book, set_toast);
                    }
                }
                Err(error) => set_toast.set(Some(error)),
            }
        });
    }

    fn load_bars_for_symbol(
        symbol: String,
        set_bars: WriteSignal<Vec<Bar>>,
        set_toast: WriteSignal<Option<String>>,
    ) {
        spawn_local(async move {
            let path = format!("/bars/{symbol}");
            match api_json::<BarsResponse>(&path).await {
                Ok(value) => set_bars.set(value.bars),
                Err(error) => {
                    set_bars.set(Vec::new());
                    set_toast.set(Some(error));
                }
            }
        });
    }

    fn load_order_book_for_symbol(
        symbol: String,
        set_order_book: WriteSignal<Option<OrderBookResponse>>,
        set_toast: WriteSignal<Option<String>>,
    ) {
        spawn_local(async move {
            let path = format!("/order-book/{symbol}");
            match api_json::<OrderBookResponse>(&path).await {
                Ok(value) => set_order_book.set(Some(value)),
                Err(error) => {
                    set_order_book.set(None);
                    set_toast.set(Some(error));
                }
            }
        });
    }

    fn load_portfolio(
        set_portfolio: WriteSignal<Option<PortfolioResponse>>,
        set_toast: WriteSignal<Option<String>>,
    ) {
        spawn_local(async move {
            match api_json::<PortfolioResponse>("/portfolio").await {
                Ok(value) => set_portfolio.set(Some(value)),
                Err(error) => set_toast.set(Some(error)),
            }
        });
    }

    fn load_orders(
        set_orders: WriteSignal<Vec<OrderSummary>>,
        set_toast: WriteSignal<Option<String>>,
    ) {
        spawn_local(async move {
            match api_json::<OrdersResponse>("/orders").await {
                Ok(value) => set_orders.set(value.orders),
                Err(error) => set_toast.set(Some(error)),
            }
        });
    }

    fn load_signals(
        set_signals: WriteSignal<Vec<SignalSummary>>,
        set_toast: WriteSignal<Option<String>>,
    ) {
        spawn_local(async move {
            match api_json::<SignalsResponse>("/signals").await {
                Ok(value) => set_signals.set(value.signals),
                Err(error) => set_toast.set(Some(error)),
            }
        });
    }

    fn load_wats(
        set_wats: WriteSignal<Option<WatsReadinessResponse>>,
        set_toast: WriteSignal<Option<String>>,
    ) {
        spawn_local(async move {
            match api_json::<WatsReadinessResponse>("/wats-readiness").await {
                Ok(value) => set_wats.set(Some(value)),
                Err(error) => set_toast.set(Some(error)),
            }
        });
    }

    fn load_observability(
        set_metrics: WriteSignal<Option<MetricsResponse>>,
        set_audit_events: WriteSignal<Vec<AuditEvent>>,
        set_toast: WriteSignal<Option<String>>,
    ) {
        spawn_local(async move {
            match api_json::<MetricsResponse>("/metrics").await {
                Ok(value) => set_metrics.set(Some(value)),
                Err(error) => set_toast.set(Some(error)),
            }
            match api_json::<AuditEventsResponse>("/audit-events").await {
                Ok(value) => set_audit_events.set(value.events),
                Err(error) => set_toast.set(Some(error)),
            }
        });
    }

    fn run_backtest(
        strategy: SampleStrategy,
        set_backtest_status: WriteSignal<String>,
        set_active_backtest: WriteSignal<Option<BacktestResultResponse>>,
        set_orders: WriteSignal<Vec<OrderSummary>>,
        set_portfolio: WriteSignal<Option<PortfolioResponse>>,
        set_metrics: WriteSignal<Option<MetricsResponse>>,
        set_audit_events: WriteSignal<Vec<AuditEvent>>,
        set_signals: WriteSignal<Vec<SignalSummary>>,
        set_toast: WriteSignal<Option<String>>,
    ) {
        set_backtest_status.set(String::from("RUNNING"));
        spawn_local(async move {
            let request = BacktestRunRequest { strategy };
            match post_json::<BacktestRunResponse, _>("/backtests/run", &request).await {
                Ok(value) => {
                    set_backtest_status.set(value.status.to_uppercase());
                    let path = format!("/backtests/{}", value.id);
                    match api_json::<BacktestResultResponse>(&path).await {
                        Ok(result) => set_active_backtest.set(Some(result)),
                        Err(error) => set_toast.set(Some(error)),
                    }
                    load_orders(set_orders, set_toast);
                    load_portfolio(set_portfolio, set_toast);
                    load_observability(set_metrics, set_audit_events, set_toast);
                    load_signals(set_signals, set_toast);
                }
                Err(error) => {
                    set_backtest_status.set(String::from("FAILED"));
                    set_toast.set(Some(error));
                }
            }
        });
    }

    fn import_stooq(
        symbols: String,
        from: String,
        to: String,
        set_import_status: WriteSignal<String>,
        set_data_sources: WriteSignal<Vec<DataSourceSummary>>,
        set_instruments: WriteSignal<Vec<Instrument>>,
        set_selected_symbol: WriteSignal<String>,
        set_bars: WriteSignal<Vec<Bar>>,
        set_order_book: WriteSignal<Option<OrderBookResponse>>,
        set_toast: WriteSignal<Option<String>>,
    ) {
        set_import_status.set(String::from("RUNNING"));
        spawn_local(async move {
            let request = StooqImportRequest {
                symbols: symbols
                    .split(',')
                    .map(str::trim)
                    .filter(|symbol| !symbol.is_empty())
                    .map(ToString::to_string)
                    .collect(),
                from: optional_text(from),
                to: optional_text(to),
                symbol_map: None,
            };
            match post_json::<StooqImportResponse, _>("/data/import/stooq", &request).await {
                Ok(value) => {
                    set_import_status.set(format!("{} BARS", value.bars_imported));
                    set_toast.set(Some(format!(
                        "Imported {} bars from {}",
                        value.bars_imported, value.source.label
                    )));
                    load_data_sources(set_data_sources, set_toast);
                    load_instruments(
                        set_instruments,
                        set_selected_symbol,
                        set_bars,
                        set_order_book,
                        set_toast,
                    );
                }
                Err(error) => {
                    set_import_status.set(String::from("FAILED"));
                    set_toast.set(Some(error));
                }
            }
        });
    }

    fn connect_market_stream(
        set_market_stream: WriteSignal<String>,
        set_market_tick: WriteSignal<Option<MarketDataStreamMessage>>,
        attempt: u32,
    ) {
        set_market_stream.set(String::from("CONNECTING"));
        let url = websocket_url("/ws/market-data");
        match WebSocket::new(&url) {
            Ok(socket) => {
                let message_status = set_market_stream;
                let tick_signal = set_market_tick;
                let on_message =
                    Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
                        if let Some(text) = event.data().as_string() {
                            match serde_json::from_str::<StreamEnvelope<MarketDataStreamMessage>>(
                                &text,
                            ) {
                                Ok(envelope) => {
                                    let payload = envelope.payload;
                                    message_status.set(format!("LIVE #{}", envelope.sequence));
                                    tick_signal.set(Some(payload));
                                }
                                Err(error) => message_status.set(format!("STALE JSON {error}")),
                            }
                        }
                    });
                socket.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
                on_message.forget();

                let error_status = set_market_stream;
                let on_error = Closure::<dyn FnMut(Event)>::new(move |_| {
                    error_status.set(String::from("STALE / ERROR"));
                });
                socket.set_onerror(Some(on_error.as_ref().unchecked_ref()));
                on_error.forget();

                let close_status = set_market_stream;
                let on_close = Closure::<dyn FnMut(Event)>::new(move |_| {
                    close_status.set(String::from("STALE / RECONNECTING"));
                    schedule_market_reconnect(set_market_stream, set_market_tick, attempt + 1);
                });
                socket.set_onclose(Some(on_close.as_ref().unchecked_ref()));
                on_close.forget();

                MARKET_SOCKET.with(|slot| {
                    *slot.borrow_mut() = Some(socket);
                });
            }
            Err(_) => {
                set_market_stream.set(String::from("STALE / RETRY"));
                schedule_market_reconnect(set_market_stream, set_market_tick, attempt + 1);
            }
        }
    }

    fn connect_order_stream(
        set_order_stream: WriteSignal<String>,
        set_orders: WriteSignal<Vec<OrderSummary>>,
        attempt: u32,
    ) {
        set_order_stream.set(String::from("CONNECTING"));
        let url = websocket_url("/ws/orders");
        match WebSocket::new(&url) {
            Ok(socket) => {
                let message_status = set_order_stream;
                let order_signal = set_orders;
                let on_message =
                    Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
                        if let Some(text) = event.data().as_string() {
                            match serde_json::from_str::<StreamEnvelope<OrdersResponse>>(&text) {
                                Ok(envelope) => {
                                    let count = envelope.payload.orders.len();
                                    order_signal.set(envelope.payload.orders);
                                    message_status
                                        .set(format!("LIVE #{} / {count}", envelope.sequence));
                                }
                                Err(error) => message_status.set(format!("STALE JSON {error}")),
                            }
                        }
                    });
                socket.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
                on_message.forget();

                let error_status = set_order_stream;
                let on_error = Closure::<dyn FnMut(Event)>::new(move |_| {
                    error_status.set(String::from("STALE / ERROR"));
                });
                socket.set_onerror(Some(on_error.as_ref().unchecked_ref()));
                on_error.forget();

                let close_status = set_order_stream;
                let on_close = Closure::<dyn FnMut(Event)>::new(move |_| {
                    close_status.set(String::from("STALE / RECONNECTING"));
                    schedule_order_reconnect(set_order_stream, set_orders, attempt + 1);
                });
                socket.set_onclose(Some(on_close.as_ref().unchecked_ref()));
                on_close.forget();

                ORDER_SOCKET.with(|slot| {
                    *slot.borrow_mut() = Some(socket);
                });
            }
            Err(_) => {
                set_order_stream.set(String::from("STALE / RETRY"));
                schedule_order_reconnect(set_order_stream, set_orders, attempt + 1);
            }
        }
    }

    fn schedule_market_reconnect(
        set_market_stream: WriteSignal<String>,
        set_market_tick: WriteSignal<Option<MarketDataStreamMessage>>,
        attempt: u32,
    ) {
        let callback = Closure::<dyn FnMut()>::new(move || {
            connect_market_stream(set_market_stream, set_market_tick, attempt);
        });
        schedule_callback(callback, reconnect_delay(attempt));
    }

    fn schedule_order_reconnect(
        set_order_stream: WriteSignal<String>,
        set_orders: WriteSignal<Vec<OrderSummary>>,
        attempt: u32,
    ) {
        let callback = Closure::<dyn FnMut()>::new(move || {
            connect_order_stream(set_order_stream, set_orders, attempt);
        });
        schedule_callback(callback, reconnect_delay(attempt));
    }

    fn schedule_callback(callback: Closure<dyn FnMut()>, delay: i32) {
        if let Some(window) = web_sys::window() {
            let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(
                callback.as_ref().unchecked_ref(),
                delay,
            );
            callback.forget();
        }
    }

    fn reconnect_delay(attempt: u32) -> i32 {
        let bounded = attempt.min(5);
        500_i32.saturating_mul(2_i32.saturating_pow(bounded))
    }

    fn websocket_url(path: &str) -> String {
        let default_host = String::from("127.0.0.1:8080");
        let (protocol, host) = web_sys::window()
            .and_then(|window| {
                let location = window.location();
                let protocol = location.protocol().ok()?;
                let host = location.host().ok()?;
                Some((protocol, host))
            })
            .unwrap_or_else(|| (String::from("http:"), default_host));
        let ws_protocol = if protocol == "https:" { "wss" } else { "ws" };
        format!("{ws_protocol}://{host}{path}")
    }

    fn run_command(
        value: String,
        instruments: Vec<Instrument>,
        set_selected_symbol: WriteSignal<String>,
        set_active_module: WriteSignal<Module>,
        set_bars: WriteSignal<Vec<Bar>>,
        set_order_book: WriteSignal<Option<OrderBookResponse>>,
        set_toast: WriteSignal<Option<String>>,
    ) {
        let command = value.trim().to_ascii_uppercase();
        if command.is_empty() {
            return;
        }
        if let Some(module) = module_from_command(&command) {
            set_active_module.set(module);
            return;
        }
        if instruments
            .iter()
            .any(|instrument| instrument.symbol.as_str() == command)
        {
            set_selected_symbol.set(command.clone());
            set_active_module.set(Module::Market);
            load_bars_for_symbol(command.clone(), set_bars, set_toast);
            load_order_book_for_symbol(command, set_order_book, set_toast);
        } else {
            set_toast.set(Some(format!("Unknown symbol or module: {command}")));
        }
    }

    fn module_from_command(value: &str) -> Option<Module> {
        match value {
            "MKT" | "MARKET" | "CHART" | "BOOK" => Some(Module::Market),
            "BT" | "BACKTEST" | "STRATEGY" | "LAB" => Some(Module::Strategy),
            "RISK" | "ORDERS" | "PORTFOLIO" => Some(Module::Risk),
            "WATS" | "READINESS" => Some(Module::Wats),
            "SETTINGS" | "DATA" | "IMPORT" => Some(Module::Settings),
            _ => None,
        }
    }

    fn input_value(event: &Event) -> String {
        event
            .target()
            .and_then(|target| target.dyn_into::<HtmlInputElement>().ok())
            .map(|input| input.value())
            .unwrap_or_default()
    }

    fn select_value(event: &Event) -> String {
        event
            .target()
            .and_then(|target| target.dyn_into::<HtmlSelectElement>().ok())
            .map(|select| select.value())
            .unwrap_or_default()
    }

    fn latest_close_for_symbol(bars: &[Bar], symbol: &str) -> Option<Price> {
        bars.iter()
            .rev()
            .find(|bar| bar.instrument.symbol.as_str() == symbol)
            .map(|bar| bar.close)
    }

    fn fmt_price(price: Price) -> String {
        format!(
            "{} {}",
            trim_decimal(price.value().to_string()),
            price.currency()
        )
    }

    fn fmt_qty(quantity: Quantity) -> String {
        trim_decimal(quantity.units().to_string())
    }

    fn fmt_money(money: Money) -> String {
        format!(
            "{} {}",
            trim_decimal(money.amount().round_dp(2).to_string()),
            money.currency()
        )
    }

    fn trim_decimal(value: String) -> String {
        if !value.contains('.') {
            return value;
        }
        let trimmed = value.trim_end_matches('0').trim_end_matches('.');
        if trimmed.is_empty() {
            String::from("0")
        } else {
            trimmed.to_string()
        }
    }

    fn decimal_to_f64(value: rust_decimal::Decimal) -> f64 {
        value.to_string().parse::<f64>().unwrap_or(0.0)
    }

    fn format_percent(value: f64) -> String {
        format!("{:.2}%", value * 100.0)
    }

    fn chart_polyline(values: &[f64], width: f64, height: f64, pad: f64) -> String {
        if values.is_empty() {
            return String::new();
        }
        let min = values.iter().copied().fold(f64::INFINITY, f64::min);
        let max = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let span = if (max - min).abs() < f64::EPSILON {
            1.0
        } else {
            max - min
        };
        let usable_width = width - pad * 2.0;
        let usable_height = height - pad * 2.0;
        values
            .iter()
            .enumerate()
            .map(|(index, value)| {
                let denom = values.len().saturating_sub(1).max(1) as f64;
                let x = pad + (index as f64 * usable_width) / denom;
                let y = height - pad - ((*value - min) * usable_height) / span;
                format!("{x:.1},{y:.1}")
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn strategy_value(strategy: SampleStrategy) -> &'static str {
        match strategy {
            SampleStrategy::Wig20Momentum => "Wig20Momentum",
            SampleStrategy::SectorNeutralRelativeStrength => "SectorNeutralRelativeStrength",
            SampleStrategy::EventVolumeBreakout => "EventVolumeBreakout",
        }
    }

    fn strategy_from_value(value: &str) -> SampleStrategy {
        match value {
            "SectorNeutralRelativeStrength" => SampleStrategy::SectorNeutralRelativeStrength,
            "EventVolumeBreakout" => SampleStrategy::EventVolumeBreakout,
            _ => SampleStrategy::Wig20Momentum,
        }
    }

    fn equity_points(backtest: &BacktestResultResponse) -> Vec<EquityPoint> {
        let points = backtest
            .report
            .get("equity_curve")
            .and_then(|curve| curve.get("points"))
            .and_then(Value::as_array);
        points.map_or_else(Vec::new, |rows| {
            rows.iter()
                .filter_map(|row| {
                    let label = row
                        .get("timestamp")
                        .and_then(Value::as_str)
                        .map(|value| value.chars().take(10).collect::<String>())
                        .unwrap_or_else(|| String::from("--"));
                    let amount = row
                        .get("equity")
                        .and_then(|equity| equity.get("amount"))
                        .and_then(decimal_value_to_f64)?;
                    Some(EquityPoint {
                        label,
                        value: amount,
                    })
                })
                .collect()
        })
    }

    fn decimal_value_to_f64(value: &Value) -> Option<f64> {
        value
            .as_str()
            .and_then(|text| text.parse::<f64>().ok())
            .or_else(|| value.as_f64())
    }

    fn optional_text(value: String) -> Option<String> {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn main() {
    client::main();
}

#[cfg(not(target_arch = "wasm32"))]
fn main() {}
