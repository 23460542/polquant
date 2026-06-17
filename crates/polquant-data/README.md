# polquant-data

Provider-neutral ingestion traits, CSV loaders, public-data importers, DuckDB
local persistence, mock data, and an in-memory data store. The built-in CSV
sample is synthetic only and rejects rows marked as non-synthetic.

The `stooq` feature adds a public Stooq historical daily-bar importer for local
research workflows. Venue symbols default to Stooq `*.pl` provider tickers and
can be overridden with an explicit symbol map. The `duckdb` feature adds local
persistence for imported instruments, daily bars, provenance, backtest results,
runtime snapshots, audit events, and metrics snapshots.

Future GPW licensed data, broker exports, or WATS rehearsal/post-WATS feeds
should implement the same `DataSource`, `ReferenceDataSource`,
`HistoricalBarSource`, `CorporateActionSource`, and `NewsEventSource` traits,
then normalize into `polquant-core` types with explicit provenance.
