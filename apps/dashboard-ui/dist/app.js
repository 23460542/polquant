const $ = (id) => document.getElementById(id);
const state = {
  instruments: [],
  bars: [],
  activeBacktest: null,
};

async function api(path, options = {}) {
  const response = await fetch(path, options);
  const text = await response.text();
  const payload = text ? JSON.parse(text) : null;
  if (!response.ok) {
    const message = payload?.message || payload?.error || response.statusText;
    throw new Error(`${response.status} ${message}`);
  }
  return payload;
}

function toast(message) {
  const el = $("toast");
  el.textContent = message;
  el.classList.add("show");
  setTimeout(() => el.classList.remove("show"), 3400);
}

function fmtNumber(value, digits = 2) {
  const n = Number(value);
  if (!Number.isFinite(n)) return String(value ?? "");
  return n.toLocaleString(undefined, { maximumFractionDigits: digits });
}

function money(value) {
  if (!value) return "n/a";
  return `${fmtNumber(value.amount, 2)} ${value.currency}`;
}

function price(value) {
  return value?.value ?? "n/a";
}

function quantity(value) {
  return value?.toString?.() ?? String(value ?? "");
}

function renderLineChart(id, rows, valueOf, labelOf) {
  const svg = $(id);
  svg.innerHTML = "";
  if (!rows.length) {
    svg.innerHTML = `<text x="24" y="40" fill="#607179">No data</text>`;
    return;
  }
  const values = rows.map(valueOf).map(Number).filter(Number.isFinite);
  if (!values.length) return;
  const min = Math.min(...values);
  const max = Math.max(...values);
  const span = max === min ? 1 : max - min;
  const width = 720;
  const height = 220;
  const pad = 28;
  const points = rows.map((row, index) => {
    const x = pad + (index * (width - pad * 2)) / Math.max(1, rows.length - 1);
    const y = height - pad - ((Number(valueOf(row)) - min) * (height - pad * 2)) / span;
    return `${x.toFixed(1)},${y.toFixed(1)}`;
  }).join(" ");
  const last = rows[rows.length - 1];
  svg.innerHTML = `
    <line x1="${pad}" y1="${height - pad}" x2="${width - pad}" y2="${height - pad}" stroke="#d7e0e5"/>
    <line x1="${pad}" y1="${pad}" x2="${pad}" y2="${height - pad}" stroke="#d7e0e5"/>
    <polyline fill="none" stroke="#116b7d" stroke-width="3" points="${points}"/>
    <text x="${pad}" y="20" fill="#607179">${labelOf(last)} / ${fmtNumber(valueOf(last), 4)}</text>
    <text x="${pad}" y="${height - 8}" fill="#607179">${fmtNumber(min, 4)}</text>
    <text x="${width - 120}" y="20" fill="#607179">${fmtNumber(max, 4)}</text>
  `;
}

function row(cells) {
  return `<tr>${cells.map((cell) => `<td>${cell ?? ""}</td>`).join("")}</tr>`;
}

async function loadBuildInfo() {
  const info = await api("/dashboard/build-info");
  $("build-badge").textContent = info.version;
  $("storage-backend").textContent = info.storage_backend;
  $("data-mode").textContent = info.data_mode;
}

async function loadHealth() {
  const health = await api("/health");
  $("health").textContent = `${health.status} / ${health.mode}`;
}

function renderInstruments() {
  const filter = $("instrument-filter").value.trim().toUpperCase();
  const rows = state.instruments
    .filter((instrument) => {
      const haystack = `${instrument.symbol} ${instrument.name ?? ""}`.toUpperCase();
      return haystack.includes(filter);
    })
    .map((instrument) => row([
      instrument.symbol,
      instrument.name ?? "",
      instrument.venue,
      instrument.segment,
      instrument.currency,
      instrument.price_tick?.value ?? "",
    ]));
  $("instrument-table").innerHTML = rows.join("");
}

async function loadInstruments() {
  const data = await api("/instruments");
  state.instruments = data.instruments;
  $("instrument-count").textContent = data.instruments.length;
  $("chart-symbol").innerHTML = data.instruments.map((i) => `<option>${i.symbol}</option>`).join("");
  $("book-symbol").innerHTML = data.instruments.map((i) => `<option>${i.symbol}</option>`).join("");
  renderInstruments();
}

async function loadDataSources() {
  const data = await api("/data-sources");
  $("sources-table").innerHTML = data.sources.map((source) => row([
    source.label,
    source.data_mode,
    source.record_count,
    new Date(source.imported_at).toLocaleString(),
    source.notes ?? "",
  ])).join("");
  const active = data.sources[0];
  $("provenance-note").textContent = active
    ? `${active.label}: ${active.notes ?? active.provenance_url ?? "local source"}`
    : "No persisted source metadata yet.";
}

async function loadBars() {
  const symbol = $("chart-symbol").value || "PKO";
  const data = await api(`/bars/${encodeURIComponent(symbol)}`);
  state.bars = data.bars;
  $("bars-table").innerHTML = data.bars.map((bar) => row([
    bar.start.slice(0, 10),
    price(bar.open),
    price(bar.high),
    price(bar.low),
    price(bar.close),
    quantity(bar.volume),
  ])).join("");
  renderLineChart("close-chart", data.bars, (bar) => bar.close.value, (bar) => bar.start.slice(0, 10));
}

async function loadOrderBook() {
  const symbol = $("book-symbol").value || "PKO";
  const book = await api(`/order-book/${encodeURIComponent(symbol)}`);
  $("bids").innerHTML = book.bids.map((level) => row([price(level.price), quantity(level.quantity), level.order_count ?? ""])).join("");
  $("asks").innerHTML = book.asks.map((level) => row([price(level.price), quantity(level.quantity), level.order_count ?? ""])).join("");
}

async function loadPortfolio() {
  const data = await api("/portfolio");
  $("portfolio-equity").textContent = money(data.snapshot.equity);
  $("portfolio-cash").textContent = money(data.snapshot.cash);
  $("risk-mode").textContent = data.risk_mode;
  $("kill-switch").textContent = data.kill_switch_enabled ? "on" : "off";
}

async function runBacktest() {
  $("backtest-status").textContent = "running";
  const strategy = $("strategy-select").value;
  const data = await api("/backtests/run", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ strategy }),
  });
  state.activeBacktest = data.id;
  $("active-backtest").textContent = data.id;
  $("backtest-status").textContent = data.status;
  $("bt-return").textContent = fmtNumber(data.summary.total_return, 4);
  $("bt-drawdown").textContent = fmtNumber(data.summary.max_drawdown, 4);
  $("bt-orders").textContent = `${data.summary.orders_filled}/${data.summary.orders_submitted}`;
  $("bt-signals").textContent = data.summary.signals;
  await loadBacktest(data.id);
  await loadPortfolio();
  await loadObservability();
}

async function loadBacktest(id) {
  const result = await api(`/backtests/${encodeURIComponent(id)}`);
  const curve = result.report.equity_curve?.points ?? [];
  renderLineChart("equity-chart", curve, (point) => point.equity.amount, (point) => point.timestamp.slice(0, 10));
  await loadOrders();
}

async function loadOrders() {
  const data = await api("/orders");
  $("orders-table").innerHTML = data.orders.map((order) => row([
    order.order_id,
    order.symbol,
    order.side,
    order.status,
    order.filled_quantity,
  ])).join("");
}

async function loadWats() {
  const wats = await api("/wats-readiness");
  $("wats-table").innerHTML = Object.entries(wats).map(([key, value]) => `<tr><th>${key}</th><td>${value}</td></tr>`).join("");
}

async function loadObservability() {
  const metrics = await api("/metrics");
  $("metric-eps").textContent = fmtNumber(metrics.metrics.events_per_second, 2);
  $("metric-missing").textContent = metrics.metrics.missing_sequence_count;
  $("metric-recovery").textContent = metrics.metrics.recovery_count;
  $("metric-signals").textContent = metrics.metrics.strategy_signal_count;
  const audit = await api("/audit-events");
  $("audit-table").innerHTML = audit.events.map((event) => row([
    event.sequence,
    event.kind,
    event.source,
    event.subject,
    event.outcome,
    event.reason ?? "",
  ])).join("");
}

async function importStooq() {
  $("import-status").textContent = "Import running...";
  const symbols = $("stooq-symbols").value.split(",").map((s) => s.trim()).filter(Boolean);
  const from = $("stooq-from").value || null;
  const to = $("stooq-to").value || null;
  const result = await api("/data/import/stooq", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ symbols, from, to }),
  });
  $("import-status").textContent = `Imported ${result.bars_imported} bars from ${result.source.label}.`;
  await loadDataSources();
  await loadInstruments();
  await loadBars();
  toast("Stooq import complete");
}

function connectStreams() {
  const proto = location.protocol === "https:" ? "wss" : "ws";
  const marketData = new WebSocket(`${proto}://${location.host}/ws/market-data`);
  marketData.onmessage = (event) => {
    const msg = JSON.parse(event.data);
    $("market-tick").textContent = `${msg.payload.symbol} ${price(msg.payload.price)}`;
  };
  marketData.onerror = () => $("market-tick").textContent = "stream error";
  const orders = new WebSocket(`${proto}://${location.host}/ws/orders`);
  orders.onmessage = (event) => {
    const msg = JSON.parse(event.data);
    $("order-stream").textContent = `${msg.payload.orders.length} orders`;
  };
  orders.onerror = () => $("order-stream").textContent = "stream error";
}

async function boot() {
  document.querySelectorAll(".sidebar a").forEach((link) => {
    link.addEventListener("click", () => {
      document.querySelectorAll(".sidebar a").forEach((other) => other.classList.remove("active"));
      link.classList.add("active");
    });
  });
  $("instrument-filter").addEventListener("input", renderInstruments);
  $("load-bars").addEventListener("click", () => loadBars().catch((error) => toast(error.message)));
  $("load-book").addEventListener("click", () => loadOrderBook().catch((error) => toast(error.message)));
  $("run-backtest").addEventListener("click", () => runBacktest().catch((error) => {
    $("backtest-status").textContent = "failed";
    toast(error.message);
  }));
  $("refresh-observability").addEventListener("click", () => loadObservability().catch((error) => toast(error.message)));
  $("import-stooq").addEventListener("click", () => importStooq().catch((error) => {
    $("import-status").textContent = error.message;
    toast(error.message);
  }));

  await loadBuildInfo();
  await loadHealth();
  await loadDataSources();
  await loadInstruments();
  await loadBars();
  await loadOrderBook();
  await loadPortfolio();
  await loadOrders();
  await loadWats();
  await loadObservability();
  connectStreams();
}

boot().catch((error) => {
  $("health").textContent = "error";
  toast(error.message);
  console.error(error);
});
