//! Deterministic mock WATS gateways and replay fixtures.

use crate::market_data::WatsMarketDataMessage;
use crate::reference_data::synthetic_reference_data_snapshot;
use crate::session::WatsSessionTimeline;
use crate::{
    WatsConnectionConfig, WatsDropCopyGateway, WatsEnvironment, WatsGatewayStatus,
    WatsMarketDataGateway, WatsMessageEnvelope, WatsOrderGateway, WatsProtocol,
    WatsReferenceDataGateway, WatsRejectReason, WatsResult, WatsRiskGateway, WatsSequenceNumber,
    WatsSessionEvent, WatsSessionLifecycle,
};
use async_trait::async_trait;
use chrono::{DateTime, TimeZone, Utc};
use polquant_core::{
    DataRegime, ExecutionReport, InstrumentId, LiquidityFlag, OrderAck, OrderBookLevel,
    OrderBookSnapshot, OrderId, OrderRequest, OrderStatus, Price, Quantity, ReferenceDataSnapshot,
    SessionId, Side, Symbol, TradeEvent, TradeId, TradingDate, TradingPhase, Venue,
};
use polquant_md::{
    BookSide, MarketDataEffect, MarketDataEngine, OrderBookDeltaLevel, OrderBookIncrementalUpdate,
    OrderBookUpdateAction,
};
use polquant_oms::{OrderReceipt, PaperOms};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Deterministic mock market-data gateway.
#[derive(Debug, Clone)]
pub struct MockWatsMarketDataGateway {
    config: WatsConnectionConfig,
    status: WatsGatewayStatus,
    reference_data: ReferenceDataSnapshot,
    events: Vec<WatsMarketDataMessage>,
    cursor: usize,
    instrument_id: InstrumentId,
}

impl MockWatsMarketDataGateway {
    /// Creates a mock gateway from explicit events.
    #[must_use]
    pub fn new(
        config: WatsConnectionConfig,
        reference_data: ReferenceDataSnapshot,
        events: Vec<WatsMarketDataMessage>,
        instrument_id: InstrumentId,
    ) -> Self {
        Self {
            config,
            status: WatsGatewayStatus::Disconnected,
            reference_data,
            events,
            cursor: 0,
            instrument_id,
        }
    }

    /// Standard deterministic fixture with reference data, snapshots, BBO,
    /// full-depth, trades, halt/resume, and a session restart.
    pub fn standard_fixture() -> WatsResult<Self> {
        let config =
            WatsConnectionConfig::mock(WatsProtocol::MarketData, DataRegime::WatsRehearsal)?;
        let session_id = SessionId::new("WATS-MOCK-MD-1")?;
        let reference_data =
            synthetic_reference_data_snapshot("wats-mock-reference-v1", DataRegime::WatsRehearsal)?;
        let instrument_id = InstrumentId::new("SYN-GPW-PKO")?;
        let events = standard_market_data_events(&config, &session_id, DataRegime::WatsRehearsal)?;

        Ok(Self::new(config, reference_data, events, instrument_id))
    }

    /// Instrument id used by the fixture.
    #[must_use]
    pub fn instrument_id(&self) -> InstrumentId {
        self.instrument_id.clone()
    }

    /// Mock connection config.
    #[must_use]
    pub fn config(&self) -> &WatsConnectionConfig {
        &self.config
    }

    /// Replay all fixture events into a `polquant-md` engine.
    pub fn replay_into_engine(
        &self,
        engine: &mut MarketDataEngine,
    ) -> WatsResult<Vec<MarketDataEffect>> {
        replay_messages_into_engine(&self.events, engine)
    }

    /// Deterministic event log.
    #[must_use]
    pub fn events(&self) -> &[WatsMarketDataMessage] {
        &self.events
    }
}

#[async_trait]
impl WatsSessionLifecycle for MockWatsMarketDataGateway {
    async fn start_session(&mut self) -> WatsResult<Vec<WatsSessionEvent>> {
        self.status = WatsGatewayStatus::Running;
        Ok(WatsSessionTimeline::standard_startup().events().to_vec())
    }

    async fn stop_session(&mut self) -> WatsResult<Vec<WatsSessionEvent>> {
        self.status = WatsGatewayStatus::Stopped;
        Ok(WatsSessionTimeline::standard_shutdown().events().to_vec())
    }

    fn status(&self) -> WatsGatewayStatus {
        self.status.clone()
    }
}

#[async_trait]
impl WatsMarketDataGateway for MockWatsMarketDataGateway {
    async fn reference_data(&self) -> WatsResult<ReferenceDataSnapshot> {
        Ok(self.reference_data.clone())
    }

    async fn next_market_data_event(&mut self) -> WatsResult<Option<WatsMarketDataMessage>> {
        if self.cursor >= self.events.len() {
            return Ok(None);
        }
        let event = self.events[self.cursor].clone();
        self.cursor += 1;
        Ok(Some(event))
    }
}

#[async_trait]
impl WatsReferenceDataGateway for MockWatsMarketDataGateway {
    async fn reference_data_snapshot(&self) -> WatsResult<ReferenceDataSnapshot> {
        Ok(self.reference_data.clone())
    }
}

/// Deterministic mock order gateway event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum WatsOrderGatewayEvent {
    /// Order accepted.
    Accepted(OrderAck),
    /// Order rejected.
    Rejected(OrderAck, WatsRejectReason),
    /// Order partially filled.
    PartiallyFilled(ExecutionReport),
    /// Order filled.
    Filled(ExecutionReport),
    /// Order cancelled.
    Cancelled(OrderAck),
}

/// Deterministic mock order gateway.
#[derive(Debug, Clone)]
pub struct MockWatsOrderGateway {
    config: WatsConnectionConfig,
    status: WatsGatewayStatus,
    orders: HashMap<OrderId, OrderRequest>,
    reports: Vec<ExecutionReport>,
}

impl MockWatsOrderGateway {
    /// Creates a mock order gateway.
    #[must_use]
    pub fn new(config: WatsConnectionConfig) -> Self {
        Self {
            config,
            status: WatsGatewayStatus::Disconnected,
            orders: HashMap::new(),
            reports: Vec::new(),
        }
    }

    /// Synchronously submits an accepted mock order to the paper OMS.
    pub fn submit_to_paper_oms(
        &mut self,
        oms: &mut PaperOms,
        order: OrderRequest,
    ) -> WatsResult<(OrderReceipt, WatsOrderGatewayEvent)> {
        let event = self.accept_or_reject(order.clone())?;
        match event {
            WatsOrderGatewayEvent::Accepted(_) => {
                let receipt = oms.submit(order)?;
                Ok((receipt, event))
            }
            _ => Err(crate::WatsError::GatewayNotRunning),
        }
    }

    /// Forces a deterministic partial fill for a stored order.
    pub fn partially_fill(
        &mut self,
        order_id: &OrderId,
        price: Price,
        quantity: Quantity,
    ) -> WatsResult<WatsOrderGatewayEvent> {
        let order = self
            .orders
            .get(order_id)
            .cloned()
            .ok_or(crate::WatsError::GatewayNotRunning)?;
        let report = execution_report(
            &order,
            Some(price),
            Some(quantity),
            OrderStatus::PartiallyFilled,
        )?;
        self.reports.push(report.clone());
        Ok(WatsOrderGatewayEvent::PartiallyFilled(report))
    }

    /// Forces a deterministic full fill for a stored order.
    pub fn fill(&mut self, order_id: &OrderId, price: Price) -> WatsResult<WatsOrderGatewayEvent> {
        let order = self
            .orders
            .get(order_id)
            .cloned()
            .ok_or(crate::WatsError::GatewayNotRunning)?;
        let report = execution_report(
            &order,
            Some(price),
            Some(order.quantity),
            OrderStatus::Filled,
        )?;
        self.reports.push(report.clone());
        Ok(WatsOrderGatewayEvent::Filled(report))
    }

    fn accept_or_reject(&mut self, order: OrderRequest) -> WatsResult<WatsOrderGatewayEvent> {
        if self.status != WatsGatewayStatus::Running {
            return Ok(WatsOrderGatewayEvent::Rejected(
                ack(
                    &order,
                    OrderStatus::Rejected,
                    Some("mock gateway session is closed"),
                )?,
                WatsRejectReason::SessionClosed,
            ));
        }

        if order
            .order_id
            .as_str()
            .to_ascii_lowercase()
            .starts_with("reject")
        {
            return Ok(WatsOrderGatewayEvent::Rejected(
                ack(
                    &order,
                    OrderStatus::Rejected,
                    Some("deterministic mock rejection"),
                )?,
                WatsRejectReason::InvalidRequest {
                    reason: "deterministic mock rejection".to_string(),
                },
            ));
        }

        self.orders.insert(order.order_id.clone(), order.clone());
        Ok(WatsOrderGatewayEvent::Accepted(ack(
            &order,
            OrderStatus::New,
            None,
        )?))
    }
}

#[async_trait]
impl WatsSessionLifecycle for MockWatsOrderGateway {
    async fn start_session(&mut self) -> WatsResult<Vec<WatsSessionEvent>> {
        self.status = WatsGatewayStatus::Running;
        Ok(WatsSessionTimeline::standard_startup().events().to_vec())
    }

    async fn stop_session(&mut self) -> WatsResult<Vec<WatsSessionEvent>> {
        self.status = WatsGatewayStatus::Stopped;
        Ok(WatsSessionTimeline::standard_shutdown().events().to_vec())
    }

    fn status(&self) -> WatsGatewayStatus {
        self.status.clone()
    }
}

#[async_trait]
impl WatsOrderGateway for MockWatsOrderGateway {
    async fn submit_order(&mut self, order: OrderRequest) -> WatsResult<WatsOrderGatewayEvent> {
        self.accept_or_reject(order)
    }

    async fn cancel_order(&mut self, order_id: &OrderId) -> WatsResult<WatsOrderGatewayEvent> {
        let Some(order) = self.orders.remove(order_id) else {
            return Ok(WatsOrderGatewayEvent::Rejected(
                OrderAck {
                    order_id: order_id.clone(),
                    status: OrderStatus::Rejected,
                    acknowledged_at: Utc::now(),
                    session_id: self.config.session_id.clone(),
                    text: Some("order not found in mock gateway".to_string()),
                },
                WatsRejectReason::InvalidRequest {
                    reason: "order not found in mock gateway".to_string(),
                },
            ));
        };

        Ok(WatsOrderGatewayEvent::Cancelled(ack(
            &order,
            OrderStatus::Cancelled,
            None,
        )?))
    }
}

#[async_trait]
impl WatsDropCopyGateway for MockWatsOrderGateway {
    async fn execution_reports(&mut self) -> WatsResult<Vec<ExecutionReport>> {
        Ok(self.reports.clone())
    }
}

#[async_trait]
impl WatsRiskGateway for MockWatsOrderGateway {
    async fn check_order(&self, order: &OrderRequest) -> WatsResult<Option<WatsRejectReason>> {
        if order
            .order_id
            .as_str()
            .to_ascii_lowercase()
            .starts_with("reject")
        {
            return Ok(Some(WatsRejectReason::RiskRejected {
                reason: "deterministic mock risk rejection".to_string(),
            }));
        }
        Ok(None)
    }
}

/// Replay fixture for WATS migration-cutover testing.
#[derive(Debug, Clone)]
pub struct WatsReplayFixture {
    name: String,
    events: Vec<WatsMarketDataMessage>,
}

impl WatsReplayFixture {
    /// Fixture name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Replay events.
    #[must_use]
    pub fn events(&self) -> &[WatsMarketDataMessage] {
        &self.events
    }

    /// Replays all events into a `polquant-md` engine.
    pub fn replay_into_engine(
        &self,
        engine: &mut MarketDataEngine,
    ) -> WatsResult<Vec<MarketDataEffect>> {
        replay_messages_into_engine(&self.events, engine)
    }

    /// Whether the fixture includes a restart scenario.
    #[must_use]
    pub fn has_session_restart(&self) -> bool {
        self.events.iter().any(|event| {
            matches!(
                event,
                WatsMarketDataMessage::Session {
                    event: WatsSessionEvent::SessionRestart,
                    ..
                }
            )
        })
    }

    /// Whether the fixture includes a missing-incremental scenario.
    #[must_use]
    pub fn has_missing_incremental_scenario(&self) -> bool {
        self.events
            .windows(2)
            .any(|window| match (&window[0], &window[1]) {
                (
                    WatsMarketDataMessage::Snapshot {
                        sequence: Some(previous),
                        ..
                    },
                    WatsMarketDataMessage::Incremental { update, .. },
                ) => update
                    .sequence
                    .is_some_and(|received| received > previous.value() + 1),
                _ => false,
            })
    }
}

/// Builds the July 2026 migration-cutover replay fixture.
pub fn july_2026_migration_cutover_fixture() -> WatsResult<WatsReplayFixture> {
    let mut events = Vec::new();
    let mock_config = WatsConnectionConfig::mock(WatsProtocol::MarketData, DataRegime::PreWats)?;

    events.extend(scenario_events(
        &mock_config,
        "PRE-WATS-2026-06-30",
        DataRegime::PreWats,
        "pre-wats-reference",
        1,
    )?);
    events.extend(scenario_events(
        &mock_config,
        "WATS-REHEARSAL-2026-07-01",
        DataRegime::WatsRehearsal,
        "wats-rehearsal-reference",
        10,
    )?);
    events.extend(scenario_events(
        &mock_config,
        "WATS-PROD-LAUNCH-2026-07-06",
        DataRegime::PostWats,
        "wats-production-launch-reference",
        100,
    )?);

    let restart_session = SessionId::new("WATS-PROD-RESTART-2026-07-06")?;
    events.push(session_message(
        &mock_config,
        Some(restart_session.clone()),
        DataRegime::PostWats,
        WatsSessionEvent::SessionRestart,
        200,
        "production launch session restart",
    )?);
    events.push(snapshot_message(
        &mock_config,
        Some(restart_session.clone()),
        DataRegime::PostWats,
        200,
        "post-restart snapshot",
        true,
    )?);
    events.push(incremental_message(
        &mock_config,
        Some(restart_session),
        DataRegime::PostWats,
        202,
        "missing sequence 201 incremental scenario",
    )?);

    Ok(WatsReplayFixture {
        name: "july-2026-migration-cutover".to_string(),
        events,
    })
}

fn standard_market_data_events(
    config: &WatsConnectionConfig,
    session_id: &SessionId,
    data_regime: DataRegime,
) -> WatsResult<Vec<WatsMarketDataMessage>> {
    Ok(vec![
        session_message(
            config,
            Some(session_id.clone()),
            data_regime,
            WatsSessionEvent::StartOfTechnicalSession,
            1,
            "mock technical session start",
        )?,
        reference_data_message(
            config,
            Some(session_id.clone()),
            data_regime,
            "mock-reference-v1",
            2,
        )?,
        snapshot_message(
            config,
            Some(session_id.clone()),
            data_regime,
            3,
            "initial snapshot",
            true,
        )?,
        bbo_message(config, Some(session_id.clone()), data_regime, 4)?,
        full_depth_message(config, Some(session_id.clone()), data_regime, 5)?,
        incremental_message(
            config,
            Some(session_id.clone()),
            data_regime,
            6,
            "bid improvement",
        )?,
        trade_message(
            config,
            Some(session_id.clone()),
            data_regime,
            7,
            "mock-trade-1",
            dec(10080, 2),
            dec(10, 0),
        )?,
        halt_message(config, Some(session_id.clone()), data_regime, 8)?,
        resume_message(config, Some(session_id.clone()), data_regime, 9)?,
        session_message(
            config,
            Some(SessionId::new("WATS-MOCK-MD-2")?),
            data_regime,
            WatsSessionEvent::SessionRestart,
            10,
            "mock session restart",
        )?,
        snapshot_message(
            config,
            Some(SessionId::new("WATS-MOCK-MD-2")?),
            data_regime,
            11,
            "post-restart snapshot",
            true,
        )?,
        trade_message(
            config,
            Some(SessionId::new("WATS-MOCK-MD-2")?),
            data_regime,
            12,
            "mock-trade-2",
            dec(10120, 2),
            dec(8, 0),
        )?,
    ])
}

fn scenario_events(
    config: &WatsConnectionConfig,
    session: &str,
    data_regime: DataRegime,
    reference_id: &str,
    sequence_start: u64,
) -> WatsResult<Vec<WatsMarketDataMessage>> {
    let session_id = SessionId::new(session)?;
    Ok(vec![
        session_message(
            config,
            Some(session_id.clone()),
            data_regime,
            WatsSessionEvent::BusinessSessionStart,
            sequence_start,
            "scenario business session start",
        )?,
        reference_data_message(
            config,
            Some(session_id.clone()),
            data_regime,
            reference_id,
            sequence_start + 1,
        )?,
        snapshot_message(
            config,
            Some(session_id.clone()),
            data_regime,
            sequence_start + 2,
            "scenario snapshot",
            true,
        )?,
        trade_message(
            config,
            Some(session_id),
            data_regime,
            sequence_start + 3,
            reference_id,
            dec(10000 + sequence_start as i64, 2),
            dec(5, 0),
        )?,
    ])
}

fn replay_messages_into_engine(
    events: &[WatsMarketDataMessage],
    engine: &mut MarketDataEngine,
) -> WatsResult<Vec<MarketDataEffect>> {
    events
        .iter()
        .map(|event| Ok(event.apply_to_engine(engine)?))
        .collect()
}

fn session_message(
    config: &WatsConnectionConfig,
    session_id: Option<SessionId>,
    data_regime: DataRegime,
    event: WatsSessionEvent,
    sequence: u64,
    payload: &str,
) -> WatsResult<WatsMarketDataMessage> {
    Ok(WatsMarketDataMessage::Session {
        envelope: envelope(
            config,
            session_id,
            data_regime,
            sequence,
            "session",
            payload,
        )?,
        event,
    })
}

fn reference_data_message(
    config: &WatsConnectionConfig,
    session_id: Option<SessionId>,
    data_regime: DataRegime,
    snapshot_id: &str,
    sequence: u64,
) -> WatsResult<WatsMarketDataMessage> {
    Ok(WatsMarketDataMessage::ReferenceData {
        envelope: envelope(
            config,
            session_id,
            data_regime,
            sequence,
            "reference-data",
            snapshot_id,
        )?,
        snapshot: synthetic_reference_data_snapshot(snapshot_id, data_regime)?,
    })
}

fn snapshot_message(
    config: &WatsConnectionConfig,
    session_id: Option<SessionId>,
    data_regime: DataRegime,
    sequence: u64,
    payload: &str,
    full_depth: bool,
) -> WatsResult<WatsMarketDataMessage> {
    Ok(WatsMarketDataMessage::Snapshot {
        envelope: envelope(
            config,
            session_id,
            data_regime,
            sequence,
            "snapshot",
            payload,
        )?,
        sequence: Some(WatsSequenceNumber::new(sequence)?),
        snapshot: book_snapshot(data_regime, full_depth)?,
    })
}

fn bbo_message(
    config: &WatsConnectionConfig,
    session_id: Option<SessionId>,
    data_regime: DataRegime,
    sequence: u64,
) -> WatsResult<WatsMarketDataMessage> {
    Ok(WatsMarketDataMessage::Bbo {
        envelope: envelope(config, session_id, data_regime, sequence, "bbo", "mock bbo")?,
        snapshot: book_snapshot(data_regime, false)?,
    })
}

fn full_depth_message(
    config: &WatsConnectionConfig,
    session_id: Option<SessionId>,
    data_regime: DataRegime,
    sequence: u64,
) -> WatsResult<WatsMarketDataMessage> {
    Ok(WatsMarketDataMessage::FullDepth {
        envelope: envelope(
            config,
            session_id,
            data_regime,
            sequence,
            "full-depth",
            "mock full depth",
        )?,
        snapshot: book_snapshot(data_regime, true)?,
    })
}

fn incremental_message(
    config: &WatsConnectionConfig,
    session_id: Option<SessionId>,
    data_regime: DataRegime,
    sequence: u64,
    payload: &str,
) -> WatsResult<WatsMarketDataMessage> {
    Ok(WatsMarketDataMessage::Incremental {
        envelope: envelope(
            config,
            session_id.clone(),
            data_regime,
            sequence,
            "incremental",
            payload,
        )?,
        update: OrderBookIncrementalUpdate {
            instrument_id: InstrumentId::new("SYN-GPW-PKO")?,
            symbol: Symbol::new("PKO")?,
            venue: Venue::GPWMain,
            session_id,
            sequence: Some(sequence),
            trading_phase: TradingPhase::Continuous,
            levels: vec![OrderBookDeltaLevel {
                side: BookSide::Bid,
                action: OrderBookUpdateAction::Upsert,
                price: Price::pln(dec(10090, 2))?,
                quantity: Some(Quantity::new(dec(75, 0))?),
                order_count: Some(2),
            }],
            event_time: ts(2026, 7, 1, 8, 1, 0)?,
            data_regime,
        },
    })
}

fn trade_message(
    config: &WatsConnectionConfig,
    session_id: Option<SessionId>,
    data_regime: DataRegime,
    sequence: u64,
    trade_id: &str,
    price: Decimal,
    quantity: Decimal,
) -> WatsResult<WatsMarketDataMessage> {
    Ok(WatsMarketDataMessage::Trade {
        envelope: envelope(
            config,
            session_id.clone(),
            data_regime,
            sequence,
            "trade",
            trade_id,
        )?,
        trade: TradeEvent {
            trade_id: TradeId::new(trade_id)?,
            instrument_id: InstrumentId::new("SYN-GPW-PKO")?,
            symbol: Symbol::new("PKO")?,
            venue: Venue::GPWMain,
            session_id,
            trading_date: TradingDate::from_ymd(2026, 7, 1)?,
            traded_at: ts(2026, 7, 1, 8, 2, 0)?,
            price: Price::pln(price)?,
            quantity: Quantity::new(quantity)?,
            aggressor_side: Some(Side::Buy),
            liquidity_flag: LiquidityFlag::Removed,
            data_regime,
        },
    })
}

fn halt_message(
    config: &WatsConnectionConfig,
    session_id: Option<SessionId>,
    data_regime: DataRegime,
    sequence: u64,
) -> WatsResult<WatsMarketDataMessage> {
    Ok(WatsMarketDataMessage::Halt {
        envelope: envelope(
            config,
            session_id,
            data_regime,
            sequence,
            "halt",
            "mock halt",
        )?,
        instrument_id: InstrumentId::new("SYN-GPW-PKO")?,
        symbol: Symbol::new("PKO")?,
    })
}

fn resume_message(
    config: &WatsConnectionConfig,
    session_id: Option<SessionId>,
    data_regime: DataRegime,
    sequence: u64,
) -> WatsResult<WatsMarketDataMessage> {
    Ok(WatsMarketDataMessage::Resume {
        envelope: envelope(
            config,
            session_id,
            data_regime,
            sequence,
            "resume",
            "mock resume",
        )?,
        instrument_id: InstrumentId::new("SYN-GPW-PKO")?,
        symbol: Symbol::new("PKO")?,
    })
}

fn book_snapshot(data_regime: DataRegime, full_depth: bool) -> WatsResult<OrderBookSnapshot> {
    let mut bids = vec![level(10000, 2, 100, 0, 4)?];
    let mut asks = vec![level(10100, 2, 110, 0, 5)?];
    if full_depth {
        bids.push(level(9950, 2, 80, 0, 2)?);
        bids.push(level(9900, 2, 65, 0, 1)?);
        asks.push(level(10150, 2, 90, 0, 2)?);
        asks.push(level(10200, 2, 70, 0, 1)?);
    }

    Ok(OrderBookSnapshot {
        instrument_id: InstrumentId::new("SYN-GPW-PKO")?,
        symbol: Symbol::new("PKO")?,
        venue: Venue::GPWMain,
        trading_phase: TradingPhase::Continuous,
        bids,
        asks,
        captured_at: ts(2026, 7, 1, 8, 0, 0)?,
        data_regime,
    })
}

fn level(
    price_units: i64,
    price_scale: u32,
    quantity_units: i64,
    quantity_scale: u32,
    order_count: u32,
) -> WatsResult<OrderBookLevel> {
    Ok(OrderBookLevel {
        price: Price::pln(dec(price_units, price_scale))?,
        quantity: Quantity::new(dec(quantity_units, quantity_scale))?,
        order_count: Some(order_count),
    })
}

fn envelope(
    config: &WatsConnectionConfig,
    session_id: Option<SessionId>,
    data_regime: DataRegime,
    sequence: u64,
    message_type: &str,
    payload: &str,
) -> WatsResult<WatsMessageEnvelope> {
    Ok(WatsMessageEnvelope {
        environment: WatsEnvironment::Mock,
        protocol: config.protocol,
        session_id,
        sequence_number: Some(WatsSequenceNumber::new(sequence)?),
        message_type: message_type.to_string(),
        data_regime,
        received_at: ts(2026, 7, 1, 8, 0, sequence.min(59) as u32)?,
        payload: payload.to_string(),
    })
}

fn ack(order: &OrderRequest, status: OrderStatus, text: Option<&str>) -> WatsResult<OrderAck> {
    Ok(OrderAck {
        order_id: order.order_id.clone(),
        status,
        acknowledged_at: Utc::now(),
        session_id: order.session_id.clone(),
        text: text.map(str::to_string),
    })
}

fn execution_report(
    order: &OrderRequest,
    price: Option<Price>,
    quantity: Option<Quantity>,
    status: OrderStatus,
) -> WatsResult<ExecutionReport> {
    Ok(ExecutionReport {
        order_id: order.order_id.clone(),
        trade_id: Some(TradeId::new(format!(
            "mock-fill-{}",
            order.order_id.as_str()
        ))?),
        instrument_id: order.instrument.id.clone(),
        side: order.side,
        status,
        last_price: price,
        last_quantity: quantity,
        cumulative_quantity: quantity,
        leaves_quantity: None,
        liquidity_flag: LiquidityFlag::Removed,
        reported_at: Utc::now(),
        text: Some("deterministic mock execution report".to_string()),
    })
}

fn ts(
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    second: u32,
) -> WatsResult<DateTime<Utc>> {
    Utc.with_ymd_and_hms(year, month, day, hour, minute, second)
        .single()
        .ok_or(crate::WatsError::NotImplemented)
}

fn dec(units: i64, scale: u32) -> Decimal {
    Decimal::new(units, scale)
}
