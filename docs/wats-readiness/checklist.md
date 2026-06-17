# WATS Readiness Checklist

## Purpose and Guardrail

This pack describes implemented mock-readiness coverage in `polquant` and the
remaining work required before any real GPW WATS certification or production
readiness claim could be made.

`polquant` is not production-ready for GPW trading. The repository contains no
production WATS credentials, broker/member access, licensed production market
data, production network configuration, certification evidence, or real
FIX/native/market-data protocol implementation. The automated tests exercise
synthetic fixtures and adapter boundaries only.

As of 2026-06-17, GPW's public WATS page describes approved dress rehearsals on
2026-05-23 to 2026-05-24, 2026-06-06 to 2026-06-07, and 2026-06-27 to
2026-06-28, with migration planned for 2026-07-04 to 2026-07-05 and production
launch scheduled for 2026-07-06 if GPW and market participants achieve full
readiness. Re-verify this schedule before using this document operationally.

Primary public references:

- GPW WATS main page and rollout notices: <https://gpwwats.pl/en-home>
- GPW WATS FIX and binary access overview: <https://gpwwats.pl/access-fix-and-binary-protocols>
- GPW WATS market data overview: <https://gpwwats.pl/market-data>
- GPW WATS 1.01 Trading System: <https://gpwwats.pl/pub/WATS/Dokumenty%20i%20pliki/20250809/GPW_WATS_1.01_Trading_System_v1.6.7.pdf>
- GPW WATS 2.01 Native Order Gateway Specification: <https://gpwwats.pl/pub/WATS/Dokumenty%20i%20pliki/20250809/GPW_WATS_2.01_Native_Order_Gateway_Specification_v1.6.7.pdf>
- GPW WATS 2.02 FIX Order Gateway Specification: <https://gpwwats.pl/pub/WATS/Dokumenty%20i%20pliki/v_1_7_1/GPW_WATS_2.02_FIX_Order_Gateway_Specification_v1.7.1.pdf>
- GPW WATS 3.01 Market Data Protocol: <https://gpwwats.pl/pub/WATS/Dokumenty%20i%20pliki/20250809/GPW_WATS_3.01_Market_Data_Protocol_v1.6.7.pdf>
- GPW WATS 4.01 Drop Copy Gateway: <https://gpwwats.pl/pub/WATS/Dokumenty%20i%20pliki/v_1_7_5/GPW_WATS_4.01_Drop_Copy_Gateway_v1.7.5.pdf>
- GPW WATS 5.01 Risk Management Gateway: <https://gpwwats.pl/pub/WATS/Dokumenty%20i%20pliki/20250809/GPW_WATS_5.01_Risk_Management_Gateway_v1.6.7.pdf>
- GPW WATS 6.01 Connectivity: <https://gpwwats.pl/pub/WATS/Dokumenty%20i%20pliki/20250809/GPW_WATS_6.01_Connectivity_v1.6.7.pdf>

Runbook commands:

```bash
cargo test --workspace
cargo run -p polquant-cli -- wats readiness-report
```

When installed as the binary, the report command is:

```bash
polquant wats readiness-report
```

## market data

Implemented mock readiness:

- `polquant-wats::mock` provides deterministic WATS-shaped market-data messages:
  session events, reference data, snapshots, BBO, full-depth books,
  incrementals, trades, halt/resume, session restart, and a missing sequence
  scenario.
- `polquant-md::MarketDataEngine` consumes normalized snapshots and
  incrementals, records sequence gaps, resets state on new sessions, and carries
  `DataRegime` so pre-WATS, rehearsal, and post-WATS data do not silently mix.
- Tests cover snapshot-then-incremental application and missing sequence number
  recovery.

Real WATS readiness gap:

- No multicast, IDDS, Snapshot service, encryption/decryption key handling,
  packet arbitration, feed failover, or production sequence store exists.
- Synthetic data is not GPW licensed data and must not be used as production
  market history.

## reference data

Implemented mock readiness:

- `polquant-core::ReferenceDataSnapshot` models snapshot id, trading date,
  `as_of`, instruments, source, and data regime.
- `polquant-wats::reference_data` builds a synthetic GPW-scope PKO instrument
  with ISIN, MIC, venue, segment, currency, and instrument type.
- `polquant-md::MarketDataEngine::apply_reference_data` resets state when the
  reference-data version changes.
- Tests cover reference-data reload behavior.

Real WATS readiness gap:

- No official GPW WATS reference file parser, validator, entitlement check,
  corporate-action reconciliation, or symbol/instrument lifecycle handling is
  implemented.

## FIX order gateway

Implemented mock readiness:

- `polquant-wats::fix_gateway` contains a trait boundary only.
- `MockWatsOrderGateway` can accept, reject, cancel, partially fill, and fill
  normalized `polquant-core::OrderRequest` values in deterministic tests.
- The paper OMS and risk engine remain independent of any live WATS session.

Real WATS readiness gap:

- No FIXT/FIX 5.0 SP2 logon, heartbeat, resend, sequence persistence, order
  mapping, execution report parsing, rejection-code mapping, certification
  script, or production credentials are implemented.

## native binary order gateway

Implemented mock readiness:

- `polquant-wats::native_gateway` contains a trait boundary only.
- The readiness report flags native binary order entry as unsupported.

Real WATS readiness gap:

- No GPW native binary/BenDec message encoding, decoding, TCP login, token
  handling, sequence handling, throttling, resend/replay, latency measurement,
  or certification evidence exists.

## drop copy

Implemented mock readiness:

- `polquant-wats::drop_copy` contains a boundary for normalized execution
  reports.
- `MockWatsOrderGateway` stores deterministic execution reports for mock drop
  copy reads.

Real WATS readiness gap:

- No production FIX Drop Copy session handling, credential management,
  replay/recovery, cross-check against order-gateway execution reports, or
  post-trade reconciliation is implemented.

## risk gateway

Implemented mock readiness:

- `polquant-risk` provides local paper/simulation gates for trading mode,
  allowed trading phase, allowed data regime, stale reference data, stale market
  data, notional limits, exposure limits, and kill switch.
- Tests cover stale reference-data rejection, stale market-data rejection, and
  kill switch rejection through the paper OMS.
- `polquant-wats::risk_gateway` exists as an adapter boundary for a future GPW
  WATS Risk Management Gateway integration.

Real WATS readiness gap:

- No GPW WATS Risk Management Gateway protocol integration, operator workflow,
  member-level limit sync, or exchange-side rejection-code mapping exists.

## session lifecycle

Implemented mock readiness:

- `WatsSessionLifecycle` models start, stop, and gateway status.
- `WatsSessionTimeline::standard_startup` includes start of technical session,
  initial reference data start/end, and business session start.
- `WatsSessionTimeline::standard_shutdown` includes business session end and end
  of technical session.
- Tests cover start of technical session, end of technical session, and session
  restart.

Real WATS readiness gap:

- No production technical cycle schedule enforcement, login window handling,
  calendar integration, sequence-store persistence, restart playbook, or
  recovery checkpointing exists.

## connectivity

Implemented mock readiness:

- `WatsConnectionConfig` records non-secret environment, protocol, venue, data
  regime, optional session id, and connection label.
- It intentionally excludes hostnames, ports, certificates, tokens, passwords,
  and production credentials.

Real WATS readiness gap:

- No EUAT, PrePROD, production, primary/backup data center, leased-line/VPN,
  firewall, certificate, IP allowlist, support portal, latency, or failover
  connectivity test is implemented.

## rollback

Implemented mock readiness:

- The July 2026 mock cutover fixture includes pre-WATS, WATS rehearsal,
  post-WATS launch-day, restart, and missing-incremental scenarios.
- Tests cover mock migration weekend replay and mock production launch-day
  replay.

Real WATS readiness gap:

- No UTP/WATS dual-run environment switch, rollback deployment automation,
  backup data center procedure, member confirmation workflow, or GPW BCP
  evidence exists.

## certification

Implemented mock readiness:

- `cargo test --workspace` verifies deterministic local mock behavior.
- `polquant wats readiness-report` emits a conservative JSON report. The report
  should remain `Red` while real credentials, licenses, broker/member access,
  protocol implementations, and certification evidence are missing.

Real WATS readiness gap:

- Local mock tests are not GPW certification. Certification requires the
  relevant GPW documentation, exchange/member testing, GPW-prescribed scenarios,
  evidence capture, issue remediation, and formal readiness acceptance outside
  this repository.

## data licensing

Implemented mock readiness:

- The repository uses synthetic sample data under `data/sample` and synthetic
  WATS mock fixtures.
- The readiness report sets `missing_data_license` to `true`.

Real WATS readiness gap:

- Production or vendor GPW data licensing, entitlement files, redistribution
  rights, delayed/real-time distinctions, and storage/retention controls must be
  handled outside the public mock data.

## broker/member access

Implemented mock readiness:

- `polquant` models venue, MIC, order, risk, OMS, and WATS adapter boundaries,
  but does not model a real broker, exchange member, sponsored access provider,
  clearing member, short-code process, or production account.
- The readiness report sets `missing_broker_member_access` to `true`.

Real WATS readiness gap:

- Real order entry requires valid broker/member or sponsored access, production
  credentials, operational contacts, clearing/post-trade arrangements, regulatory
  identifiers, and GPW acceptance.

## operational runbook

Implemented mock readiness:

- Pre-flight:
  - Run `cargo test --workspace`.
  - Run `cargo run -p polquant-cli -- wats readiness-report`.
  - Confirm report JSON is readable and still says `Red` unless external
    evidence has been added intentionally.
- Mock migration weekend:
  - Use `cargo run -p polquant-cli -- replay all --fixture session_restart`.
  - Confirm replay metrics include missing sequence and recovery counts.
  - Confirm no proprietary files, credentials, endpoints, or broker files were
    committed.
- Mock production launch day:
  - Use `cargo run -p polquant-cli -- replay market-data --fixture wats_launch_day`.
  - Confirm post-WATS data remains segmented from pre-WATS data in reports.

Real WATS readiness gap:

- A production runbook still needs GPW schedule confirmation, named owner roles,
  support contacts, communication templates, go/no-go criteria, rollback
  authority, incident severity definitions, evidence retention, credential
  rotation, operational monitoring, alert thresholds, reconciliation checks, and
  signed member/broker readiness confirmations.
