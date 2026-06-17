# 0002: WATS Adapter Boundaries

## Status

Accepted scaffold boundary.

## Scope

`polquant-wats` defines adapter traits and deterministic mock gateways for future
GPW WATS work. It does not implement production connectivity, real FIX/native
protocol parsing, credentials, certificates, hostnames, ports, or proprietary
message schemas.

## Boundaries

- `fix_gateway/`: future FIX 5.0 SP2 session, order, and drop-copy mapping.
- `native_gateway/`: future native binary message encoding and decoding.
- `market_data/`: normalized market-data messages after protocol parsing.
- `drop_copy/`: normalized execution-report batches.
- `risk_gateway/`: normalized risk-gateway decisions.
- `reference_data/`: normalized reference-data snapshots.
- `session/`: technical and business session lifecycle modeling.
- `mock/`: deterministic public fixtures only.

## Where Real WATS Specs Go Later

Real WATS documentation should be implemented only behind the gateway traits:

- Protocol-level decoding belongs in `fix_gateway/` or `native_gateway/`.
- Session restart, sequence recovery, and replay rules belong in `session/` and
  protocol-specific gateway implementations.
- Market-data snapshots, incrementals, halts, resumes, and trades should be
  normalized into `polquant-core` and `polquant-md` types before leaving the
  adapter.
- Order-entry acknowledgements, rejects, fills, cancels, and drop-copy reports
  should normalize into `polquant-core` order and execution types.
- Credentials, certificates, and endpoints must be runtime configuration outside
  the repository.

## Current Mock Contract

The mock gateways are deterministic and safe to publish. They model pre-WATS,
WATS rehearsal, production launch day, session restart, and missing-incremental
scenarios without claiming to be real exchange data or protocol behavior.
