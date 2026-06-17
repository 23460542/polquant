//! Structured observability for local paper-mode `polquant` workflows.
//!
//! This crate deliberately records audit, metrics, and replay state only. It
//! does not enable live trading, broker connectivity, or production WATS access.

#![forbid(unsafe_code)]

use chrono::{DateTime, Duration, TimeZone, Utc};
use polquant_core::{DataRegime, SessionId};
use polquant_md::{MarketDataEffect, MarketDataGap, MarketDataRecoveryAction};
use polquant_oms::{AuditAction, AuditLogEntry, OrderStatus};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use tracing::info;

/// Audit event category.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AuditEventKind {
    /// General replay or application event.
    Event,
    /// Order lifecycle event.
    Order,
    /// Risk decision event.
    RiskDecision,
    /// Market-data gap or recovery event.
    MarketDataGap,
}

/// Structured audit event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditEvent {
    /// Monotonic sequence assigned by the recorder.
    pub sequence: u64,
    /// Event kind.
    pub kind: AuditEventKind,
    /// Source component.
    pub source: String,
    /// Subject identifier, such as symbol, order id, or session id.
    pub subject: String,
    /// Outcome or lifecycle state.
    pub outcome: String,
    /// Optional reason.
    pub reason: Option<String>,
    /// Data regime when known.
    pub data_regime: Option<DataRegime>,
    /// Event timestamp.
    pub timestamp: DateTime<Utc>,
    /// Additional structured fields.
    pub fields: BTreeMap<String, String>,
}

/// Stream represented by a replayable event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ReplayStream {
    /// Market-data replay stream.
    MarketData,
    /// Order/OMS replay stream.
    Orders,
    /// Audit event stream.
    Audit,
}

/// Replayable event envelope stored for deterministic inspection.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReplayEvent {
    /// Monotonic event sequence.
    pub sequence: u64,
    /// Fixture name.
    pub fixture: String,
    /// Replay stream.
    pub stream: ReplayStream,
    /// Event type label.
    pub event_type: String,
    /// Event timestamp.
    pub timestamp: DateTime<Utc>,
    /// JSON payload.
    pub payload: Value,
}

/// Replay event store abstraction.
pub trait ReplayEventStore {
    /// Appends one event.
    fn append(&mut self, event: ReplayEvent);

    /// Returns all events in stored order.
    fn events(&self) -> &[ReplayEvent];

    /// Returns events matching one stream.
    fn events_for_stream(&self, stream: ReplayStream) -> Vec<&ReplayEvent> {
        self.events()
            .iter()
            .filter(|event| event.stream == stream)
            .collect()
    }
}

/// In-memory replay event store.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct InMemoryReplayEventStore {
    events: Vec<ReplayEvent>,
}

impl InMemoryReplayEventStore {
    /// Creates an empty event store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

impl ReplayEventStore for InMemoryReplayEventStore {
    fn append(&mut self, event: ReplayEvent) {
        self.events.push(event);
    }

    fn events(&self) -> &[ReplayEvent] {
        &self.events
    }
}

/// Point-in-time observability metrics.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct MetricsSnapshot {
    /// Events processed per second.
    pub events_per_second: f64,
    /// Market-data lag in milliseconds.
    pub market_data_lag_ms: i64,
    /// Mock order round-trip latency in milliseconds.
    pub order_round_trip_mock_latency_ms: u64,
    /// Rejected orders by reason.
    pub rejected_orders_by_reason: BTreeMap<String, u64>,
    /// Number of strategy signals emitted.
    pub strategy_signal_count: u64,
    /// Risk limit utilization from 0.0 to 1.0+.
    pub risk_limit_utilization: f64,
    /// Missing sequence count.
    pub missing_sequence_count: u64,
    /// Recovery count.
    pub recovery_count: u64,
}

/// Replay result summary designed for deterministic CLI output and tests.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReplaySummary {
    /// Replay kind.
    pub replay: String,
    /// Fixture name.
    pub fixture: String,
    /// Number of replayed events.
    pub events_replayed: usize,
    /// Number of audit events produced.
    pub audit_events: usize,
    /// Number of market-data gaps detected.
    pub missing_sequence_count: u64,
    /// Number of recovery actions produced.
    pub recovery_count: u64,
    /// Number of order events observed.
    pub order_events: usize,
    /// Deterministic digest over the summary dimensions.
    pub deterministic_digest: String,
}

impl ReplaySummary {
    /// Creates a deterministic summary.
    #[must_use]
    pub fn new(
        replay: impl Into<String>,
        fixture: impl Into<String>,
        events_replayed: usize,
        audit_events: usize,
        metrics: &MetricsSnapshot,
        order_events: usize,
    ) -> Self {
        let replay = replay.into();
        let fixture = fixture.into();
        let deterministic_digest = format!(
            "{replay}:{fixture}:{events_replayed}:{audit_events}:{}:{}:{order_events}",
            metrics.missing_sequence_count, metrics.recovery_count
        );
        Self {
            replay,
            fixture,
            events_replayed,
            audit_events,
            missing_sequence_count: metrics.missing_sequence_count,
            recovery_count: metrics.recovery_count,
            order_events,
            deterministic_digest,
        }
    }
}

/// Structured recorder for audit events and metrics.
#[derive(Debug, Clone)]
pub struct ObservabilityRecorder {
    audit_events: Vec<AuditEvent>,
    metrics: MetricsSnapshot,
    next_sequence: u64,
    deterministic_start: Option<DateTime<Utc>>,
}

struct AuditEventDraft {
    kind: AuditEventKind,
    source: String,
    subject: String,
    outcome: String,
    reason: Option<String>,
    data_regime: Option<DataRegime>,
    fields: BTreeMap<String, String>,
}

impl Default for ObservabilityRecorder {
    fn default() -> Self {
        Self::new()
    }
}

impl ObservabilityRecorder {
    /// Creates a recorder using wall-clock timestamps.
    #[must_use]
    pub fn new() -> Self {
        Self {
            audit_events: Vec::new(),
            metrics: MetricsSnapshot::default(),
            next_sequence: 1,
            deterministic_start: None,
        }
    }

    /// Creates a recorder with deterministic timestamps.
    #[must_use]
    pub fn deterministic(start: DateTime<Utc>) -> Self {
        Self {
            audit_events: Vec::new(),
            metrics: MetricsSnapshot::default(),
            next_sequence: 1,
            deterministic_start: Some(start),
        }
    }

    /// Deterministic replay recorder anchored to WATS launch day.
    #[must_use]
    pub fn deterministic_wats_launch() -> Self {
        let start = Utc
            .with_ymd_and_hms(2026, 7, 6, 7, 0, 0)
            .single()
            .unwrap_or_else(Utc::now);
        Self::deterministic(start)
    }

    /// Audit events.
    #[must_use]
    pub fn audit_events(&self) -> &[AuditEvent] {
        &self.audit_events
    }

    /// Recent audit events, newest first.
    #[must_use]
    pub fn recent_audit_events(&self, limit: usize) -> Vec<AuditEvent> {
        self.audit_events
            .iter()
            .rev()
            .take(limit)
            .cloned()
            .collect()
    }

    /// Current metrics snapshot.
    #[must_use]
    pub fn metrics(&self) -> &MetricsSnapshot {
        &self.metrics
    }

    /// Records a general event audit record.
    pub fn record_event_audit(
        &mut self,
        source: impl Into<String>,
        subject: impl Into<String>,
        outcome: impl Into<String>,
        fields: BTreeMap<String, String>,
    ) -> AuditEvent {
        self.record_audit(AuditEventDraft {
            kind: AuditEventKind::Event,
            source: source.into(),
            subject: subject.into(),
            outcome: outcome.into(),
            reason: None,
            data_regime: None,
            fields,
        })
    }

    /// Records an OMS order audit record.
    pub fn record_order_audit(&mut self, entry: &AuditLogEntry) -> AuditEvent {
        let mut fields = BTreeMap::new();
        fields.insert("oms_sequence".to_string(), entry.sequence.to_string());
        fields.insert("message".to_string(), entry.message.clone());
        let reason = rejected_reason(entry.status.as_ref());
        let event = self.record_audit(AuditEventDraft {
            kind: AuditEventKind::Order,
            source: "polquant-oms".to_string(),
            subject: entry
                .order_id
                .as_ref()
                .map_or_else(|| "unknown-order".to_string(), ToString::to_string),
            outcome: format!("{:?}", entry.action),
            reason: reason.clone(),
            data_regime: None,
            fields,
        });

        if matches!(
            entry.action,
            AuditAction::ValidationRejected | AuditAction::GatewayRejected
        ) {
            let key = reason.unwrap_or_else(|| entry.message.clone());
            self.metrics
                .rejected_orders_by_reason
                .entry(key)
                .and_modify(|count| *count += 1)
                .or_insert(1);
        }
        event
    }

    /// Records a risk decision.
    pub fn record_risk_decision(
        &mut self,
        subject: impl Into<String>,
        approved: bool,
        reason: Option<String>,
        utilization: f64,
        data_regime: Option<DataRegime>,
    ) -> AuditEvent {
        self.metrics.risk_limit_utilization = self.metrics.risk_limit_utilization.max(utilization);
        if !approved {
            let key = reason.clone().unwrap_or_else(|| "unknown".to_string());
            self.metrics
                .rejected_orders_by_reason
                .entry(key)
                .and_modify(|count| *count += 1)
                .or_insert(1);
        }
        self.record_audit(AuditEventDraft {
            kind: AuditEventKind::RiskDecision,
            source: "polquant-risk".to_string(),
            subject: subject.into(),
            outcome: if approved {
                "approved".to_string()
            } else {
                "rejected".to_string()
            },
            reason,
            data_regime,
            fields: BTreeMap::from([(
                "risk_limit_utilization".to_string(),
                format!("{utilization:.6}"),
            )]),
        })
    }

    /// Records a market-data gap and suggested recovery action.
    pub fn record_market_data_gap(
        &mut self,
        gap: &MarketDataGap,
        action: &MarketDataRecoveryAction,
    ) -> AuditEvent {
        self.metrics.missing_sequence_count += 1;
        self.metrics.recovery_count += 1;
        self.record_audit(AuditEventDraft {
            kind: AuditEventKind::MarketDataGap,
            source: "polquant-md".to_string(),
            subject: gap.instrument_id.to_string(),
            outcome: format!("{action:?}"),
            reason: Some(format!(
                "expected sequence {}, received {}",
                gap.expected_sequence, gap.received_sequence
            )),
            data_regime: Some(gap.data_regime),
            fields: BTreeMap::from([
                (
                    "expected_sequence".to_string(),
                    gap.expected_sequence.to_string(),
                ),
                (
                    "received_sequence".to_string(),
                    gap.received_sequence.to_string(),
                ),
                (
                    "session_id".to_string(),
                    gap.session_id
                        .as_ref()
                        .map_or_else(|| "none".to_string(), SessionId::to_string),
                ),
            ]),
        })
    }

    /// Records market-data effects emitted by replay.
    pub fn record_market_data_effects(&mut self, effects: &[MarketDataEffect]) {
        for effect in effects {
            if let MarketDataEffect::GapDetected { gap, action } = effect {
                self.record_market_data_gap(gap, action);
            }
        }
    }

    /// Sets event rate from count and elapsed milliseconds.
    pub fn set_event_rate(&mut self, events: usize, elapsed_ms: u64) {
        self.metrics.events_per_second = if elapsed_ms == 0 {
            events as f64
        } else {
            events as f64 / (elapsed_ms as f64 / 1_000.0)
        };
    }

    /// Sets market-data lag.
    pub fn set_market_data_lag_ms(&mut self, lag_ms: i64) {
        self.metrics.market_data_lag_ms = lag_ms;
    }

    /// Observes mock order round-trip latency.
    pub fn observe_order_round_trip_latency_ms(&mut self, latency_ms: u64) {
        self.metrics.order_round_trip_mock_latency_ms = latency_ms;
    }

    /// Adds strategy signal count.
    pub fn add_strategy_signal_count(&mut self, count: usize) {
        self.metrics.strategy_signal_count += count as u64;
    }

    /// Records one replay event in a store.
    pub fn append_replay_event(
        &mut self,
        store: &mut impl ReplayEventStore,
        fixture: impl Into<String>,
        stream: ReplayStream,
        event_type: impl Into<String>,
        payload: Value,
    ) {
        let event = ReplayEvent {
            sequence: self.next_sequence,
            fixture: fixture.into(),
            stream,
            event_type: event_type.into(),
            timestamp: self.next_timestamp(),
            payload,
        };
        self.next_sequence += 1;
        store.append(event);
    }

    fn record_audit(&mut self, draft: AuditEventDraft) -> AuditEvent {
        let event = AuditEvent {
            sequence: self.next_sequence,
            kind: draft.kind,
            source: draft.source,
            subject: draft.subject,
            outcome: draft.outcome,
            reason: draft.reason,
            data_regime: draft.data_regime,
            timestamp: self.next_timestamp(),
            fields: draft.fields,
        };
        self.next_sequence += 1;
        emit_audit_log(&event);
        self.audit_events.push(event.clone());
        event
    }

    fn next_timestamp(&self) -> DateTime<Utc> {
        self.deterministic_start.map_or_else(Utc::now, |start| {
            start + Duration::milliseconds(self.next_sequence as i64 - 1)
        })
    }
}

fn rejected_reason(status: Option<&OrderStatus>) -> Option<String> {
    match status {
        Some(OrderStatus::Rejected { reason }) => Some(reason.clone()),
        _ => None,
    }
}

fn emit_audit_log(event: &AuditEvent) {
    info!(
        target: "polquant.audit",
        audit_sequence = event.sequence,
        audit_kind = ?event.kind,
        audit_source = %event.source,
        audit_subject = %event.subject,
        audit_outcome = %event.outcome,
        audit_reason = event.reason.as_deref().unwrap_or(""),
        audit_data_regime = ?event.data_regime,
        "audit_event"
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use polquant_core::{InstrumentId, SessionId};

    #[test]
    fn replay_event_store_filters_by_stream() {
        let mut recorder = ObservabilityRecorder::deterministic_wats_launch();
        let mut store = InMemoryReplayEventStore::new();

        recorder.append_replay_event(
            &mut store,
            "fixture-a",
            ReplayStream::MarketData,
            "snapshot",
            serde_json::json!({"sequence": 1}),
        );
        recorder.append_replay_event(
            &mut store,
            "fixture-a",
            ReplayStream::Orders,
            "submit",
            serde_json::json!({"order_id": "order-1"}),
        );

        assert_eq!(store.events().len(), 2);
        assert_eq!(store.events_for_stream(ReplayStream::MarketData).len(), 1);
    }

    #[test]
    fn market_data_gap_updates_metrics_deterministically() -> Result<(), Box<dyn std::error::Error>>
    {
        let mut first = ObservabilityRecorder::deterministic_wats_launch();
        let mut second = ObservabilityRecorder::deterministic_wats_launch();
        let gap = MarketDataGap {
            instrument_id: InstrumentId::new("SYN-GPW-PKO")?,
            session_id: Some(SessionId::new("WATS-TEST")?),
            expected_sequence: 10,
            received_sequence: 12,
            data_regime: DataRegime::PostWats,
        };

        first.record_market_data_gap(&gap, &MarketDataRecoveryAction::SnapshotReload);
        second.record_market_data_gap(&gap, &MarketDataRecoveryAction::SnapshotReload);

        assert_eq!(first.audit_events(), second.audit_events());
        assert_eq!(first.metrics().missing_sequence_count, 1);
        assert_eq!(first.metrics().recovery_count, 1);
        Ok(())
    }
}
