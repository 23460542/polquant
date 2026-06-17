//! Provider-neutral data ingestion traits, CSV loading, and fabricated sample data.
//!
//! The traits in this crate are intentionally source-neutral. A future GPW
//! licensed data adapter, broker export loader, WATS rehearsal feed, or local
//! research dataset should normalize into the same `polquant-core` types used by
//! the CSV sample implementation here.

#![forbid(unsafe_code)]

use async_trait::async_trait;
use chrono::{DateTime, Duration, NaiveDate, TimeZone, Utc};
use polquant_core::{
    Bar, CoreError, Currency, DataRegime, Instrument, InstrumentId, InstrumentType, MarketSegment,
    Money, Price, Quantity, ReferenceDataSnapshot, Symbol, TradingDate, Venue, ISIN, MIC,
};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use tracing::debug;

/// Data access and ingestion errors.
#[derive(Debug, thiserror::Error)]
pub enum DataError {
    /// The requested time interval is invalid.
    #[error("history request start must be earlier than end")]
    InvalidInterval,

    /// A synthetic fixture could not be constructed.
    #[error("invalid fixture timestamp")]
    InvalidFixtureTimestamp,

    /// CSV file could not be opened or parsed.
    #[error("failed to read CSV `{path}`: {source}")]
    Csv {
        /// Path being loaded.
        path: String,
        /// CSV parser error.
        source: csv::Error,
    },

    /// A specific CSV row failed serde parsing.
    #[error("{dataset}:{row}: failed to parse CSV row: {source}")]
    CsvRow {
        /// Dataset or file name.
        dataset: String,
        /// One-based line number including the header row.
        row: usize,
        /// CSV parser error.
        source: csv::Error,
    },

    /// A parsed CSV row failed domain validation.
    #[error("{dataset}:{row}: {message}")]
    InvalidRow {
        /// Dataset or file name.
        dataset: String,
        /// One-based line number including the header row.
        row: usize,
        /// Human-readable validation message.
        message: String,
    },

    /// A source refers to an instrument that was not loaded.
    #[error("{dataset}:{row}: unknown instrument symbol `{symbol}`")]
    UnknownInstrument {
        /// Dataset or file name.
        dataset: String,
        /// One-based line number including the header row.
        row: usize,
        /// Unknown symbol.
        symbol: String,
    },

    /// Core domain validation failed.
    #[error(transparent)]
    Core(#[from] CoreError),

    /// Public data download failed.
    #[error("failed to download `{url}`: {message}")]
    Http {
        /// URL being loaded.
        url: String,
        /// Human-readable failure.
        message: String,
    },

    /// Local persistent storage failed.
    #[error("local storage error: {message}")]
    Storage {
        /// Human-readable failure.
        message: String,
    },
}

/// Historical bar request retained for the initial mock provider API.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryRequest {
    /// Requested instrument.
    pub instrument: Instrument,
    /// Inclusive UTC start.
    pub start: DateTime<Utc>,
    /// Exclusive UTC end.
    pub end: DateTime<Utc>,
}

impl HistoryRequest {
    /// Creates a historical bar request.
    pub fn new(
        instrument: Instrument,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
    ) -> Result<Self, DataError> {
        if start >= end {
            return Err(DataError::InvalidInterval);
        }
        Ok(Self {
            instrument,
            start,
            end,
        })
    }
}

/// Provider-neutral metadata shared by ingestion sources.
pub trait DataSource {
    /// Human-readable source name.
    fn source_name(&self) -> &str;

    /// Data regime associated with this source.
    fn data_regime(&self) -> DataRegime;
}

/// Reader-facing data mode for provenance and dashboard display.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DataMode {
    /// Checked-in synthetic examples.
    SyntheticSample,
    /// Public Stooq historical data imported locally.
    PublicStooq,
}

/// Source provenance retained with every imported or bundled dataset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DataProvenance {
    /// Stable source identifier.
    pub source_id: String,
    /// Machine-readable source type.
    pub source_type: String,
    /// Reader-facing label.
    pub label: String,
    /// Source URL or documentation URL.
    pub provenance_url: Option<String>,
    /// Dashboard data mode.
    pub data_mode: DataMode,
    /// Number of normalized records.
    pub record_count: usize,
    /// Import or load timestamp.
    pub imported_at: DateTime<Utc>,
    /// Important source limitations.
    pub notes: Option<String>,
}

impl DataProvenance {
    /// Provenance for the checked-in sample dataset.
    #[must_use]
    pub fn synthetic_sample(record_count: usize) -> Self {
        Self {
            source_id: "synthetic-sample-csv".to_string(),
            source_type: "synthetic".to_string(),
            label: "Synthetic sample CSV".to_string(),
            provenance_url: None,
            data_mode: DataMode::SyntheticSample,
            record_count,
            imported_at: Utc::now(),
            notes: Some(
                "Checked-in fabricated data for local paper-mode demos; not GPW/WATS history."
                    .to_string(),
            ),
        }
    }
}

/// Result of a normalized public-data import.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicDataImport {
    /// Source provenance.
    pub source: DataProvenance,
    /// Imported instruments.
    pub instruments: Vec<Instrument>,
    /// Imported daily bars.
    pub daily_bars: Vec<Bar>,
    /// Non-fatal import notes.
    pub warnings: Vec<String>,
}

/// Source of normalized reference data.
#[async_trait]
pub trait ReferenceDataSource: DataSource + Send + Sync {
    /// Loads a reference data snapshot for a trading date.
    async fn reference_data_snapshot(
        &self,
        trading_date: TradingDate,
    ) -> Result<ReferenceDataSnapshot, DataError>;
}

/// Query for daily historical bars.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoricalBarQuery {
    /// Optional symbol filter.
    pub symbol: Option<Symbol>,
    /// Optional inclusive trading-date start.
    pub start: Option<TradingDate>,
    /// Optional inclusive trading-date end.
    pub end: Option<TradingDate>,
}

impl HistoricalBarQuery {
    /// Creates an unfiltered daily-bar query.
    #[must_use]
    pub fn all() -> Self {
        Self {
            symbol: None,
            start: None,
            end: None,
        }
    }

    /// Creates a daily-bar query for one symbol.
    #[must_use]
    pub fn for_symbol(symbol: Symbol) -> Self {
        Self {
            symbol: Some(symbol),
            start: None,
            end: None,
        }
    }
}

/// Source of normalized historical bars.
#[async_trait]
pub trait HistoricalBarSource: DataSource + Send + Sync {
    /// Loads daily bars for a query.
    async fn daily_bars(&self, query: HistoricalBarQuery) -> Result<Vec<Bar>, DataError>;
}

/// Corporate action type normalized from source data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CorporateActionType {
    /// Cash dividend.
    Dividend,
    /// Stock split or reverse split.
    Split,
    /// Rights issue.
    RightsIssue,
    /// Spin-off.
    SpinOff,
    /// Merger-related action.
    Merger,
    /// Other action not normalized yet.
    Other,
}

/// Normalized corporate action record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CorporateAction {
    /// Instrument identifier.
    pub instrument_id: InstrumentId,
    /// Venue-local symbol.
    pub symbol: Symbol,
    /// Ex-date in the venue trading calendar.
    pub ex_date: TradingDate,
    /// Action type.
    pub action_type: CorporateActionType,
    /// Optional cash amount.
    pub amount: Option<Money>,
    /// Optional split/ratio value.
    pub ratio: Option<Decimal>,
    /// Optional notes from the normalized source.
    pub notes: Option<String>,
    /// Data regime for pre-WATS/post-WATS separation.
    pub data_regime: DataRegime,
}

/// Source of normalized corporate actions.
#[async_trait]
pub trait CorporateActionSource: DataSource + Send + Sync {
    /// Loads corporate actions known to the source.
    async fn corporate_actions(&self) -> Result<Vec<CorporateAction>, DataError>;
}

/// Placeholder normalized news event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewsEvent {
    /// Optional event identifier.
    pub event_id: Option<String>,
    /// Optional instrument identifier.
    pub instrument_id: Option<InstrumentId>,
    /// Optional venue-local symbol.
    pub symbol: Option<Symbol>,
    /// Headline or compact title.
    pub headline: String,
    /// Event timestamp.
    pub published_at: DateTime<Utc>,
    /// Data regime for pre-WATS/post-WATS separation.
    pub data_regime: DataRegime,
}

/// Placeholder source for future licensed or public news ingestion.
#[async_trait]
pub trait NewsEventSource: DataSource + Send + Sync {
    /// Loads news events known to the source.
    async fn news_events(&self) -> Result<Vec<NewsEvent>, DataError>;
}

/// Synthetic index membership record loaded from CSV.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexMembership {
    /// Synthetic or normalized index symbol.
    pub index_symbol: Symbol,
    /// Member instrument identifier.
    pub instrument_id: InstrumentId,
    /// Member venue-local symbol.
    pub symbol: Symbol,
    /// Optional index weight.
    pub weight: Option<Decimal>,
    /// Effective trading date.
    pub effective_date: TradingDate,
    /// Data regime for pre-WATS/post-WATS separation.
    pub data_regime: DataRegime,
}

/// Synthetic sector mapping loaded from CSV.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SectorMapping {
    /// Instrument identifier.
    pub instrument_id: InstrumentId,
    /// Venue-local symbol.
    pub symbol: Symbol,
    /// Sector label.
    pub sector: String,
    /// Industry label.
    pub industry: String,
    /// Data regime for pre-WATS/post-WATS separation.
    pub data_regime: DataRegime,
}

/// Small in-memory normalized data store.
#[derive(Debug, Clone)]
pub struct InMemoryDataStore {
    source_name: String,
    data_regime: DataRegime,
    instruments: Vec<Instrument>,
    daily_bars: Vec<Bar>,
    corporate_actions: Vec<CorporateAction>,
    index_memberships: Vec<IndexMembership>,
    sector_mappings: Vec<SectorMapping>,
    news_events: Vec<NewsEvent>,
}

impl InMemoryDataStore {
    /// Creates an in-memory store from normalized records.
    #[allow(clippy::too_many_arguments)]
    #[must_use]
    pub fn new(
        source_name: impl Into<String>,
        data_regime: DataRegime,
        instruments: Vec<Instrument>,
        daily_bars: Vec<Bar>,
        corporate_actions: Vec<CorporateAction>,
        index_memberships: Vec<IndexMembership>,
        sector_mappings: Vec<SectorMapping>,
        news_events: Vec<NewsEvent>,
    ) -> Self {
        Self {
            source_name: source_name.into(),
            data_regime,
            instruments,
            daily_bars,
            corporate_actions,
            index_memberships,
            sector_mappings,
            news_events,
        }
    }

    /// Loaded instruments.
    #[must_use]
    pub fn instruments(&self) -> &[Instrument] {
        &self.instruments
    }

    /// Loaded daily bars.
    #[must_use]
    pub fn daily_bar_records(&self) -> &[Bar] {
        &self.daily_bars
    }

    /// Loaded corporate actions.
    #[must_use]
    pub fn corporate_action_records(&self) -> &[CorporateAction] {
        &self.corporate_actions
    }

    /// Loaded index memberships.
    #[must_use]
    pub fn index_memberships(&self) -> &[IndexMembership] {
        &self.index_memberships
    }

    /// Loaded sector mappings.
    #[must_use]
    pub fn sector_mappings(&self) -> &[SectorMapping] {
        &self.sector_mappings
    }
}

impl DataSource for InMemoryDataStore {
    fn source_name(&self) -> &str {
        &self.source_name
    }

    fn data_regime(&self) -> DataRegime {
        self.data_regime
    }
}

#[async_trait]
impl ReferenceDataSource for InMemoryDataStore {
    async fn reference_data_snapshot(
        &self,
        trading_date: TradingDate,
    ) -> Result<ReferenceDataSnapshot, DataError> {
        Ok(ReferenceDataSnapshot {
            snapshot_id: format!("{}-{trading_date}", self.source_name),
            trading_date,
            as_of: Utc::now(),
            data_regime: self.data_regime,
            instruments: self.instruments.clone(),
            source: Some(self.source_name.clone()),
        })
    }
}

#[async_trait]
impl HistoricalBarSource for InMemoryDataStore {
    async fn daily_bars(&self, query: HistoricalBarQuery) -> Result<Vec<Bar>, DataError> {
        let bars = self
            .daily_bars
            .iter()
            .filter(|bar| match &query.symbol {
                Some(symbol) => bar.instrument.symbol == *symbol,
                None => true,
            })
            .filter(|bar| match &query.start {
                Some(start) => bar.start.date_naive() >= start.as_naive_date(),
                None => true,
            })
            .filter(|bar| match &query.end {
                Some(end) => bar.start.date_naive() <= end.as_naive_date(),
                None => true,
            })
            .cloned()
            .collect();
        Ok(bars)
    }
}

#[async_trait]
impl CorporateActionSource for InMemoryDataStore {
    async fn corporate_actions(&self) -> Result<Vec<CorporateAction>, DataError> {
        Ok(self.corporate_actions.clone())
    }
}

#[async_trait]
impl NewsEventSource for InMemoryDataStore {
    async fn news_events(&self) -> Result<Vec<NewsEvent>, DataError> {
        Ok(self.news_events.clone())
    }
}

/// CSV loader for the synthetic sample schemas under `data/sample`.
#[derive(Debug, Clone)]
pub struct CsvDataLoader {
    source_name: String,
    data_regime: DataRegime,
}

impl CsvDataLoader {
    /// Creates a loader with a source name and default data regime.
    #[must_use]
    pub fn new(source_name: impl Into<String>, data_regime: DataRegime) -> Self {
        Self {
            source_name: source_name.into(),
            data_regime,
        }
    }

    /// Creates the default synthetic sample loader.
    #[must_use]
    pub fn synthetic_sample() -> Self {
        Self::new("synthetic-sample-csv", DataRegime::PreWats)
    }

    /// Loads the complete sample directory.
    pub fn load_dir(&self, directory: impl AsRef<Path>) -> Result<InMemoryDataStore, DataError> {
        let directory = directory.as_ref();
        let instruments = self.load_instruments_path(directory.join("instruments.csv"))?;
        let instruments_by_symbol = index_instruments(&instruments, "instruments.csv")?;
        let daily_bars =
            self.load_daily_bars_path(directory.join("daily_bars.csv"), &instruments_by_symbol)?;
        let corporate_actions = self.load_corporate_actions_path(
            directory.join("corporate_actions.csv"),
            &instruments_by_symbol,
        )?;
        let index_memberships = self.load_index_membership_path(
            directory.join("index_membership.csv"),
            &instruments_by_symbol,
        )?;
        let sector_mappings =
            self.load_sector_map_path(directory.join("sector_map.csv"), &instruments_by_symbol)?;

        Ok(InMemoryDataStore::new(
            self.source_name.clone(),
            self.data_regime,
            instruments,
            daily_bars,
            corporate_actions,
            index_memberships,
            sector_mappings,
            Vec::new(),
        ))
    }

    /// Loads instruments from a CSV path.
    pub fn load_instruments_path(
        &self,
        path: impl AsRef<Path>,
    ) -> Result<Vec<Instrument>, DataError> {
        let path = path.as_ref();
        let rows = self.deserialize_path::<InstrumentCsvRow>(path)?;
        rows.into_iter()
            .map(|(row_number, row)| self.instrument_from_row("instruments.csv", row_number, row))
            .collect()
    }

    /// Loads instruments from a reader. Useful for tests and custom embedding.
    pub fn load_instruments_reader<R>(
        &self,
        reader: R,
        dataset: impl Into<String>,
    ) -> Result<Vec<Instrument>, DataError>
    where
        R: std::io::Read,
    {
        let dataset = dataset.into();
        let rows = self.deserialize_reader::<R, InstrumentCsvRow>(reader, &dataset)?;
        rows.into_iter()
            .map(|(row_number, row)| self.instrument_from_row(&dataset, row_number, row))
            .collect()
    }

    /// Loads daily bars from a CSV path.
    pub fn load_daily_bars_path(
        &self,
        path: impl AsRef<Path>,
        instruments_by_symbol: &HashMap<String, Instrument>,
    ) -> Result<Vec<Bar>, DataError> {
        let path = path.as_ref();
        let rows = self.deserialize_path::<DailyBarCsvRow>(path)?;
        rows.into_iter()
            .map(|(row_number, row)| {
                self.daily_bar_from_row("daily_bars.csv", row_number, row, instruments_by_symbol)
            })
            .collect()
    }

    /// Loads daily bars from a reader. Useful for tests and custom embedding.
    pub fn load_daily_bars_reader<R>(
        &self,
        reader: R,
        dataset: impl Into<String>,
        instruments_by_symbol: &HashMap<String, Instrument>,
    ) -> Result<Vec<Bar>, DataError>
    where
        R: std::io::Read,
    {
        let dataset = dataset.into();
        let rows = self.deserialize_reader::<R, DailyBarCsvRow>(reader, &dataset)?;
        rows.into_iter()
            .map(|(row_number, row)| {
                self.daily_bar_from_row(&dataset, row_number, row, instruments_by_symbol)
            })
            .collect()
    }

    fn load_corporate_actions_path(
        &self,
        path: impl AsRef<Path>,
        instruments_by_symbol: &HashMap<String, Instrument>,
    ) -> Result<Vec<CorporateAction>, DataError> {
        let rows = self.deserialize_path::<CorporateActionCsvRow>(path.as_ref())?;
        rows.into_iter()
            .map(|(row_number, row)| {
                self.corporate_action_from_row(
                    "corporate_actions.csv",
                    row_number,
                    row,
                    instruments_by_symbol,
                )
            })
            .collect()
    }

    fn load_index_membership_path(
        &self,
        path: impl AsRef<Path>,
        instruments_by_symbol: &HashMap<String, Instrument>,
    ) -> Result<Vec<IndexMembership>, DataError> {
        let rows = self.deserialize_path::<IndexMembershipCsvRow>(path.as_ref())?;
        rows.into_iter()
            .map(|(row_number, row)| {
                self.index_membership_from_row(
                    "index_membership.csv",
                    row_number,
                    row,
                    instruments_by_symbol,
                )
            })
            .collect()
    }

    fn load_sector_map_path(
        &self,
        path: impl AsRef<Path>,
        instruments_by_symbol: &HashMap<String, Instrument>,
    ) -> Result<Vec<SectorMapping>, DataError> {
        let rows = self.deserialize_path::<SectorMapCsvRow>(path.as_ref())?;
        rows.into_iter()
            .map(|(row_number, row)| {
                self.sector_mapping_from_row(
                    "sector_map.csv",
                    row_number,
                    row,
                    instruments_by_symbol,
                )
            })
            .collect()
    }

    fn deserialize_path<T>(&self, path: &Path) -> Result<Vec<(usize, T)>, DataError>
    where
        T: for<'de> Deserialize<'de>,
    {
        let file = File::open(path).map_err(|source| DataError::Csv {
            path: path.display().to_string(),
            source: csv::Error::from(source),
        })?;
        self.deserialize_reader(file, path.to_string_lossy())
    }

    fn deserialize_reader<R, T>(
        &self,
        reader: R,
        dataset: impl AsRef<str>,
    ) -> Result<Vec<(usize, T)>, DataError>
    where
        R: std::io::Read,
        T: for<'de> Deserialize<'de>,
    {
        let dataset = dataset.as_ref();
        let mut csv_reader = csv::ReaderBuilder::new()
            .trim(csv::Trim::All)
            .from_reader(reader);

        csv_reader
            .deserialize()
            .enumerate()
            .map(|(index, row)| {
                let row_number = index + 2;
                row.map(|record| (row_number, record))
                    .map_err(|source| DataError::CsvRow {
                        dataset: dataset.to_string(),
                        row: row_number,
                        source,
                    })
            })
            .collect()
    }

    fn instrument_from_row(
        &self,
        dataset: &str,
        row_number: usize,
        row: InstrumentCsvRow,
    ) -> Result<Instrument, DataError> {
        ensure_synthetic(dataset, row_number, row.is_synthetic)?;
        let symbol = Symbol::new(row.symbol)?;
        let currency = parse_currency(dataset, row_number, &row.currency)?;
        let min_order_quantity = parse_optional_decimal(
            dataset,
            row_number,
            "min_order_quantity",
            row.min_order_quantity,
        )?
        .map(Quantity::new)
        .transpose()?;
        let price_tick = parse_optional_decimal(dataset, row_number, "price_tick", row.price_tick)?
            .map(|value| Price::new(value, currency))
            .transpose()?;

        let data_regime = parse_data_regime(dataset, row_number, &row.data_regime)?;
        validate_source_regime(dataset, row_number, self.data_regime, data_regime)?;

        Ok(Instrument {
            id: InstrumentId::new(row.instrument_id)?,
            symbol,
            isin: parse_optional_text(row.isin).map(ISIN::new).transpose()?,
            mic: MIC::new(row.mic)?,
            venue: parse_venue(dataset, row_number, &row.venue)?,
            segment: parse_market_segment(dataset, row_number, &row.segment)?,
            instrument_type: parse_instrument_type(dataset, row_number, &row.instrument_type)?,
            currency,
            name: parse_optional_text(row.name),
            min_order_quantity,
            price_tick,
        })
    }

    fn daily_bar_from_row(
        &self,
        dataset: &str,
        row_number: usize,
        row: DailyBarCsvRow,
        instruments_by_symbol: &HashMap<String, Instrument>,
    ) -> Result<Bar, DataError> {
        ensure_synthetic(dataset, row_number, row.is_synthetic)?;
        let symbol = Symbol::new(row.symbol)?;
        let instrument =
            instrument_for_symbol(dataset, row_number, &symbol, instruments_by_symbol)?;
        let currency = parse_currency(dataset, row_number, &row.currency)?;
        if currency != instrument.currency {
            return invalid_row(
                dataset,
                row_number,
                format!(
                    "bar currency {currency} does not match instrument currency {}",
                    instrument.currency
                ),
            );
        }

        let trading_date =
            parse_trading_date(dataset, row_number, "trading_date", &row.trading_date)?;
        let open = parse_price(dataset, row_number, "open", &row.open, currency)?;
        let high = parse_price(dataset, row_number, "high", &row.high, currency)?;
        let low = parse_price(dataset, row_number, "low", &row.low, currency)?;
        let close = parse_price(dataset, row_number, "close", &row.close, currency)?;
        let volume = parse_quantity(dataset, row_number, "volume", &row.volume)?;
        let data_regime = parse_data_regime(dataset, row_number, &row.data_regime)?;

        if high.value() < open.value() || high.value() < close.value() || high.value() < low.value()
        {
            return invalid_row(dataset, row_number, "high must be >= open, low, and close");
        }
        if low.value() > open.value() || low.value() > close.value() {
            return invalid_row(dataset, row_number, "low must be <= open and close");
        }

        Ok(Bar {
            instrument: instrument.clone(),
            start: trading_date_to_utc_start(trading_date),
            open,
            high,
            low,
            close,
            volume,
            data_regime,
        })
    }

    fn corporate_action_from_row(
        &self,
        dataset: &str,
        row_number: usize,
        row: CorporateActionCsvRow,
        instruments_by_symbol: &HashMap<String, Instrument>,
    ) -> Result<CorporateAction, DataError> {
        ensure_synthetic(dataset, row_number, row.is_synthetic)?;
        let symbol = Symbol::new(row.symbol)?;
        let instrument =
            instrument_for_symbol(dataset, row_number, &symbol, instruments_by_symbol)?;
        let currency = parse_currency(dataset, row_number, &row.currency)?;
        let amount = parse_optional_decimal(dataset, row_number, "amount", row.amount)?
            .map(|value| Money::new(value, currency));
        let ratio = parse_optional_decimal(dataset, row_number, "ratio", row.ratio)?;

        if amount.is_none() && ratio.is_none() {
            return invalid_row(
                dataset,
                row_number,
                "corporate action requires amount or ratio",
            );
        }
        if let Some(value) = ratio {
            if value <= Decimal::ZERO {
                return invalid_row(dataset, row_number, "ratio must be positive when present");
            }
        }

        Ok(CorporateAction {
            instrument_id: instrument.id.clone(),
            symbol,
            ex_date: parse_trading_date(dataset, row_number, "ex_date", &row.ex_date)?,
            action_type: parse_corporate_action_type(dataset, row_number, &row.action_type)?,
            amount,
            ratio,
            notes: parse_optional_text(row.notes),
            data_regime: parse_data_regime(dataset, row_number, &row.data_regime)?,
        })
    }

    fn index_membership_from_row(
        &self,
        dataset: &str,
        row_number: usize,
        row: IndexMembershipCsvRow,
        instruments_by_symbol: &HashMap<String, Instrument>,
    ) -> Result<IndexMembership, DataError> {
        ensure_synthetic(dataset, row_number, row.is_synthetic)?;
        let symbol = Symbol::new(row.symbol)?;
        let instrument =
            instrument_for_symbol(dataset, row_number, &symbol, instruments_by_symbol)?;
        let weight = parse_optional_decimal(dataset, row_number, "weight", row.weight)?;
        if let Some(value) = weight {
            if value < Decimal::ZERO || value > Decimal::ONE {
                return invalid_row(dataset, row_number, "weight must be between 0 and 1");
            }
        }

        Ok(IndexMembership {
            index_symbol: Symbol::new(row.index_symbol)?,
            instrument_id: instrument.id.clone(),
            symbol,
            weight,
            effective_date: parse_trading_date(
                dataset,
                row_number,
                "effective_date",
                &row.effective_date,
            )?,
            data_regime: parse_data_regime(dataset, row_number, &row.data_regime)?,
        })
    }

    fn sector_mapping_from_row(
        &self,
        dataset: &str,
        row_number: usize,
        row: SectorMapCsvRow,
        instruments_by_symbol: &HashMap<String, Instrument>,
    ) -> Result<SectorMapping, DataError> {
        ensure_synthetic(dataset, row_number, row.is_synthetic)?;
        let symbol = Symbol::new(row.symbol)?;
        let instrument =
            instrument_for_symbol(dataset, row_number, &symbol, instruments_by_symbol)?;
        let sector = required_text(dataset, row_number, "sector", row.sector)?;
        let industry = required_text(dataset, row_number, "industry", row.industry)?;

        Ok(SectorMapping {
            instrument_id: instrument.id.clone(),
            symbol,
            sector,
            industry,
            data_regime: parse_data_regime(dataset, row_number, &row.data_regime)?,
        })
    }
}

/// Returns the repository sample data directory for the current checkout.
#[must_use]
pub fn sample_data_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data/sample")
}

/// Loads the built-in synthetic sample data into memory.
pub fn load_synthetic_sample() -> Result<InMemoryDataStore, DataError> {
    CsvDataLoader::synthetic_sample().load_dir(sample_data_dir())
}

/// Stooq public-data import support.
#[cfg(feature = "stooq")]
pub mod stooq {
    use super::{
        invalid_row, trading_date_to_utc_start, DataError, DataMode, DataProvenance,
        PublicDataImport,
    };
    use chrono::{NaiveDate, Utc};
    use polquant_core::{
        Bar, Currency, DataRegime, Instrument, Price, Quantity, Symbol, TradingDate, Venue,
    };
    use rust_decimal::Decimal;
    use serde::Deserialize;
    use sha2::{Digest, Sha256};
    use std::collections::BTreeMap;

    const STOOQ_DOWNLOAD_BASE: &str = "https://stooq.com/q/d/l/";
    const STOOQ_PROVENANCE_URL: &str = "https://stooq.com/db/h/";

    /// Stooq import request.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct StooqImportRequest {
        /// Venue-local symbols to import.
        pub symbols: Vec<String>,
        /// Optional inclusive start date.
        pub from: Option<TradingDate>,
        /// Optional inclusive end date.
        pub to: Option<TradingDate>,
        /// Optional map from venue-local symbol to Stooq provider ticker.
        pub symbol_map: BTreeMap<String, String>,
    }

    impl StooqImportRequest {
        /// Creates a Stooq import request.
        #[must_use]
        pub fn new(
            symbols: Vec<String>,
            from: Option<TradingDate>,
            to: Option<TradingDate>,
        ) -> Self {
            Self {
                symbols,
                from,
                to,
                symbol_map: BTreeMap::new(),
            }
        }

        /// Creates a Stooq import request with explicit provider-symbol overrides.
        #[must_use]
        pub fn with_symbol_map(
            symbols: Vec<String>,
            from: Option<TradingDate>,
            to: Option<TradingDate>,
            symbol_map: BTreeMap<String, String>,
        ) -> Self {
            Self {
                symbols,
                from,
                to,
                symbol_map,
            }
        }
    }

    /// Async Stooq downloader.
    #[derive(Clone)]
    pub struct StooqClient {
        client: reqwest::Client,
    }

    impl StooqClient {
        /// Creates a Stooq client with cookie support for the verification retry.
        pub fn new() -> Result<Self, DataError> {
            let client = reqwest::Client::builder()
                .cookie_store(true)
                .user_agent("polquant/0.1 local research importer")
                .build()
                .map_err(|source| DataError::Http {
                    url: STOOQ_PROVENANCE_URL.to_string(),
                    message: source.to_string(),
                })?;
            Ok(Self { client })
        }

        /// Downloads and normalizes daily bars for the requested symbols.
        pub async fn import(
            &self,
            request: StooqImportRequest,
        ) -> Result<PublicDataImport, DataError> {
            if request.symbols.is_empty() {
                return invalid_row("stooq-import", 1, "at least one symbol is required");
            }

            let mut instruments = Vec::new();
            let mut daily_bars = Vec::new();
            let mut warnings = Vec::new();
            for raw_symbol in &request.symbols {
                let symbol = Symbol::new(raw_symbol)?;
                let provider_symbol = stooq_provider_symbol(symbol.as_str(), &request.symbol_map);
                let instrument = Instrument::polish_equity(symbol.clone(), Venue::GPWMain);
                let csv = self
                    .download_symbol(&provider_symbol, request.from, request.to)
                    .await?;
                let mut bars = parse_stooq_daily_csv(&csv, instrument.clone(), "stooq-download")?;
                if bars.is_empty() {
                    warnings.push(format!(
                        "Stooq returned no daily bars for {} using provider ticker {}",
                        symbol.as_str(),
                        provider_symbol
                    ));
                }
                instruments.push(instrument);
                daily_bars.append(&mut bars);
            }

            let imported_at = Utc::now();
            let source = DataProvenance {
                source_id: format!("stooq-{}", imported_at.timestamp()),
                source_type: "stooq".to_string(),
                label: "Stooq public historical daily bars".to_string(),
                provenance_url: Some(STOOQ_PROVENANCE_URL.to_string()),
                data_mode: DataMode::PublicStooq,
                record_count: instruments.len() + daily_bars.len(),
                imported_at,
                notes: Some(
                    "Public Stooq data imported for local research; not official GPW/WATS licensed data."
                        .to_string(),
                ),
            };

            Ok(PublicDataImport {
                source,
                instruments,
                daily_bars,
                warnings,
            })
        }

        async fn download_symbol(
            &self,
            symbol: &str,
            from: Option<TradingDate>,
            to: Option<TradingDate>,
        ) -> Result<String, DataError> {
            let url = stooq_download_url(symbol, from, to);
            let first = self.fetch_text(&url).await?;
            if !looks_like_verification_challenge(&first) {
                return Ok(first);
            }
            if let Some((challenge, difficulty)) = parse_verification_challenge(&first) {
                self.solve_verification(&challenge, difficulty).await?;
                let second = self.fetch_text(&url).await?;
                if looks_like_verification_challenge(&second) {
                    return Err(DataError::Http {
                        url,
                        message: "Stooq verification challenge remained after retry".to_string(),
                    });
                }
                return Ok(second);
            }
            Err(DataError::Http {
                url,
                message: "Stooq verification challenge could not be parsed".to_string(),
            })
        }

        async fn fetch_text(&self, url: &str) -> Result<String, DataError> {
            let response = self
                .client
                .get(url)
                .send()
                .await
                .map_err(|source| DataError::Http {
                    url: url.to_string(),
                    message: source.to_string(),
                })?;
            response.text().await.map_err(|source| DataError::Http {
                url: url.to_string(),
                message: source.to_string(),
            })
        }

        async fn solve_verification(
            &self,
            challenge: &str,
            difficulty: usize,
        ) -> Result<(), DataError> {
            let target = "0".repeat(difficulty);
            let mut nonce = 0_u64;
            loop {
                let mut hasher = Sha256::new();
                hasher.update(format!("{challenge}{nonce}"));
                let hash = hasher.finalize();
                let hex = hash
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect::<String>();
                if hex.starts_with(&target) {
                    break;
                }
                nonce += 1;
            }
            let response = self
                .client
                .post("https://stooq.com/__verify")
                .form(&[("c", challenge), ("n", &nonce.to_string())])
                .send()
                .await
                .map_err(|source| DataError::Http {
                    url: "https://stooq.com/__verify".to_string(),
                    message: source.to_string(),
                })?;
            if response.status().is_success() {
                Ok(())
            } else {
                Err(DataError::Http {
                    url: "https://stooq.com/__verify".to_string(),
                    message: format!("verification returned HTTP {}", response.status()),
                })
            }
        }
    }

    /// Resolves a venue-local symbol to the Stooq provider ticker.
    #[must_use]
    pub fn stooq_provider_symbol(
        venue_symbol: &str,
        symbol_map: &BTreeMap<String, String>,
    ) -> String {
        let trimmed = venue_symbol.trim();
        let uppercase = trimmed.to_ascii_uppercase();
        if let Some(mapped) = symbol_map
            .get(trimmed)
            .or_else(|| symbol_map.get(&uppercase))
            .map(|symbol| symbol.trim())
            .filter(|symbol| !symbol.is_empty())
        {
            return mapped.to_string();
        }
        if trimmed.contains('.') {
            trimmed.to_string()
        } else {
            format!("{trimmed}.pl")
        }
    }

    /// Builds the Stooq daily CSV URL for one symbol.
    #[must_use]
    pub fn stooq_download_url(
        symbol: &str,
        from: Option<TradingDate>,
        to: Option<TradingDate>,
    ) -> String {
        let mut url = format!(
            "{STOOQ_DOWNLOAD_BASE}?s={}&i=d",
            symbol.to_ascii_lowercase()
        );
        if let Some(from) = from {
            url.push_str("&d1=");
            url.push_str(&from.as_naive_date().format("%Y%m%d").to_string());
        }
        if let Some(to) = to {
            url.push_str("&d2=");
            url.push_str(&to.as_naive_date().format("%Y%m%d").to_string());
        }
        url
    }

    /// Parses Stooq daily CSV content into normalized bars.
    pub fn parse_stooq_daily_csv(
        csv_text: &str,
        instrument: Instrument,
        dataset: &str,
    ) -> Result<Vec<Bar>, DataError> {
        if looks_like_verification_challenge(csv_text) {
            return invalid_row(dataset, 1, "Stooq returned an HTML verification challenge");
        }
        if csv_text.trim().eq_ignore_ascii_case("Access denied") {
            return invalid_row(dataset, 1, "Stooq returned access denied");
        }
        if csv_text.trim().eq_ignore_ascii_case("No data") {
            return Ok(Vec::new());
        }
        let mut reader = csv::ReaderBuilder::new()
            .trim(csv::Trim::All)
            .from_reader(csv_text.as_bytes());
        let headers = reader.headers().map_err(|source| DataError::Csv {
            path: dataset.to_string(),
            source,
        })?;
        for field in ["Date", "Open", "High", "Low", "Close", "Volume"] {
            if !headers
                .iter()
                .any(|header| header.eq_ignore_ascii_case(field))
            {
                return invalid_row(dataset, 1, format!("missing Stooq CSV field `{field}`"));
            }
        }
        reader
            .deserialize::<StooqDailyRow>()
            .enumerate()
            .map(|(index, row)| {
                let row_number = index + 2;
                let row = row.map_err(|source| DataError::CsvRow {
                    dataset: dataset.to_string(),
                    row: row_number,
                    source,
                })?;
                daily_bar_from_stooq_row(dataset, row_number, &instrument, row)
            })
            .collect()
    }

    #[derive(Debug, Deserialize)]
    struct StooqDailyRow {
        #[serde(rename = "Date")]
        date: String,
        #[serde(rename = "Open")]
        open: String,
        #[serde(rename = "High")]
        high: String,
        #[serde(rename = "Low")]
        low: String,
        #[serde(rename = "Close")]
        close: String,
        #[serde(rename = "Volume")]
        volume: String,
    }

    fn daily_bar_from_stooq_row(
        dataset: &str,
        row_number: usize,
        instrument: &Instrument,
        row: StooqDailyRow,
    ) -> Result<Bar, DataError> {
        let date = NaiveDate::parse_from_str(row.date.trim(), "%Y-%m-%d").map_err(|source| {
            DataError::InvalidRow {
                dataset: dataset.to_string(),
                row: row_number,
                message: format!("invalid Date: {source}"),
            }
        })?;
        let open = parse_decimal(dataset, row_number, "Open", &row.open)?;
        let high = parse_decimal(dataset, row_number, "High", &row.high)?;
        let low = parse_decimal(dataset, row_number, "Low", &row.low)?;
        let close = parse_decimal(dataset, row_number, "Close", &row.close)?;
        let volume = parse_decimal(dataset, row_number, "Volume", &row.volume)?;
        if high < open || high < close || high < low {
            return invalid_row(dataset, row_number, "High must be >= open, low, and close");
        }
        if low > open || low > close {
            return invalid_row(dataset, row_number, "Low must be <= open and close");
        }
        Ok(Bar {
            instrument: instrument.clone(),
            start: trading_date_to_utc_start(TradingDate::new(date)),
            open: Price::new(open, Currency::Pln)?,
            high: Price::new(high, Currency::Pln)?,
            low: Price::new(low, Currency::Pln)?,
            close: Price::new(close, Currency::Pln)?,
            volume: Quantity::new(volume)?,
            data_regime: DataRegime::PreWats,
        })
    }

    fn parse_decimal(
        dataset: &str,
        row_number: usize,
        field: &'static str,
        value: &str,
    ) -> Result<Decimal, DataError> {
        value
            .trim()
            .parse::<Decimal>()
            .map_err(|source| DataError::InvalidRow {
                dataset: dataset.to_string(),
                row: row_number,
                message: format!("invalid {field}: {source}"),
            })
    }

    fn looks_like_verification_challenge(text: &str) -> bool {
        text.contains("/__verify") && text.contains("requires JavaScript")
    }

    fn parse_verification_challenge(text: &str) -> Option<(String, usize)> {
        let challenge_start = text.find("const c=\"")? + "const c=\"".len();
        let challenge_end = text[challenge_start..].find('"')? + challenge_start;
        let challenge = text[challenge_start..challenge_end].to_string();
        let difficulty_marker = ",d=";
        let difficulty_start = text[challenge_end..].find(difficulty_marker)?
            + challenge_end
            + difficulty_marker.len();
        let difficulty_end = text[difficulty_start..]
            .find(|ch: char| !ch.is_ascii_digit())
            .map_or(text.len(), |offset| difficulty_start + offset);
        let difficulty = text[difficulty_start..difficulty_end].parse().ok()?;
        Some((challenge, difficulty))
    }
}

/// DuckDB-backed local persistence for app state and imported public data.
#[cfg(feature = "duckdb")]
pub mod storage {
    use super::{DataError, DataMode, DataProvenance, InMemoryDataStore, PublicDataImport};
    use chrono::{DateTime, Utc};
    use duckdb::{params, Connection};
    use polquant_core::{Bar, DataRegime, Instrument};
    use serde::{Deserialize, Serialize};
    use std::fs;
    use std::path::{Path, PathBuf};

    /// Persisted backtest payload.
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct PersistedBacktest {
        /// Backtest id.
        pub id: String,
        /// Strategy label.
        pub strategy: String,
        /// Run status.
        pub status: String,
        /// Serialized summary.
        pub summary_json: String,
        /// Serialized full report.
        pub report_json: String,
        /// Completion timestamp.
        pub completed_at: DateTime<Utc>,
    }

    /// Local DuckDB store.
    #[derive(Debug, Clone)]
    pub struct LocalDuckDbStore {
        path: PathBuf,
    }

    impl LocalDuckDbStore {
        /// Opens or creates the local DuckDB database and initializes schema.
        pub fn new(path: impl AsRef<Path>) -> Result<Self, DataError> {
            let path = path.as_ref().to_path_buf();
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).map_err(|source| DataError::Storage {
                    message: format!("failed to create {}: {source}", parent.display()),
                })?;
            }
            let store = Self { path };
            store.init_schema()?;
            Ok(store)
        }

        /// Database path.
        #[must_use]
        pub fn path(&self) -> &Path {
            &self.path
        }

        /// Initializes schema idempotently.
        pub fn init_schema(&self) -> Result<(), DataError> {
            let conn = self.connection()?;
            conn.execute_batch(
                r#"
                CREATE TABLE IF NOT EXISTS data_sources (
                    source_id TEXT PRIMARY KEY,
                    source_type TEXT NOT NULL,
                    label TEXT NOT NULL,
                    provenance_url TEXT,
                    data_mode TEXT NOT NULL,
                    record_count UBIGINT NOT NULL,
                    imported_at TEXT NOT NULL,
                    notes TEXT
                );
                CREATE TABLE IF NOT EXISTS imported_instruments (
                    source_id TEXT NOT NULL,
                    symbol TEXT NOT NULL,
                    payload_json TEXT NOT NULL,
                    PRIMARY KEY (source_id, symbol)
                );
                CREATE TABLE IF NOT EXISTS imported_daily_bars (
                    source_id TEXT NOT NULL,
                    symbol TEXT NOT NULL,
                    trading_date TEXT NOT NULL,
                    payload_json TEXT NOT NULL,
                    PRIMARY KEY (source_id, symbol, trading_date)
                );
                CREATE TABLE IF NOT EXISTS backtest_results (
                    id TEXT PRIMARY KEY,
                    strategy TEXT NOT NULL,
                    status TEXT NOT NULL,
                    summary_json TEXT NOT NULL,
                    report_json TEXT NOT NULL,
                    completed_at TEXT NOT NULL
                );
                CREATE TABLE IF NOT EXISTS app_snapshots (
                    kind TEXT PRIMARY KEY,
                    payload_json TEXT NOT NULL,
                    updated_at TEXT NOT NULL
                );
                CREATE TABLE IF NOT EXISTS audit_events (
                    sequence UBIGINT PRIMARY KEY,
                    payload_json TEXT NOT NULL,
                    recorded_at TEXT NOT NULL
                );
                CREATE TABLE IF NOT EXISTS metrics_snapshots (
                    captured_at TEXT PRIMARY KEY,
                    payload_json TEXT NOT NULL
                );
                "#,
            )
            .map_err(storage_error)?;
            Ok(())
        }

        /// Persists an imported public dataset.
        pub fn persist_import(&self, import: &PublicDataImport) -> Result<(), DataError> {
            let conn = self.connection()?;
            conn.execute(
                "INSERT OR REPLACE INTO data_sources
                 (source_id, source_type, label, provenance_url, data_mode, record_count, imported_at, notes)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    import.source.source_id.as_str(),
                    import.source.source_type.as_str(),
                    import.source.label.as_str(),
                    import.source.provenance_url.as_deref(),
                    data_mode_label(import.source.data_mode),
                    import.source.record_count as u64,
                    import.source.imported_at.to_rfc3339(),
                    import.source.notes.as_deref(),
                ],
            )
            .map_err(storage_error)?;

            for instrument in &import.instruments {
                conn.execute(
                    "INSERT OR REPLACE INTO imported_instruments
                     (source_id, symbol, payload_json) VALUES (?1, ?2, ?3)",
                    params![
                        import.source.source_id.as_str(),
                        instrument.symbol.as_str(),
                        serde_json::to_string(instrument).map_err(json_storage_error)?,
                    ],
                )
                .map_err(storage_error)?;
            }
            for bar in &import.daily_bars {
                conn.execute(
                    "INSERT OR REPLACE INTO imported_daily_bars
                     (source_id, symbol, trading_date, payload_json) VALUES (?1, ?2, ?3, ?4)",
                    params![
                        import.source.source_id.as_str(),
                        bar.instrument.symbol.as_str(),
                        bar.start.date_naive().to_string(),
                        serde_json::to_string(bar).map_err(json_storage_error)?,
                    ],
                )
                .map_err(storage_error)?;
            }
            Ok(())
        }

        /// Loads the latest imported public dataset, if any.
        pub fn load_latest_imported_store(&self) -> Result<Option<InMemoryDataStore>, DataError> {
            let Some(source) = self.latest_public_source()? else {
                return Ok(None);
            };
            let conn = self.connection()?;
            let instruments = query_json_payloads::<Instrument>(
                &conn,
                "SELECT payload_json FROM imported_instruments WHERE source_id = ?1 ORDER BY symbol",
                &source.source_id,
            )?;
            let daily_bars = query_json_payloads::<Bar>(
                &conn,
                "SELECT payload_json FROM imported_daily_bars WHERE source_id = ?1 ORDER BY trading_date, symbol",
                &source.source_id,
            )?;
            Ok(Some(InMemoryDataStore::new(
                source.label,
                DataRegime::PreWats,
                instruments,
                daily_bars,
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
            )))
        }

        /// Loads all known data sources, most recent first.
        pub fn data_sources(&self) -> Result<Vec<DataProvenance>, DataError> {
            let conn = self.connection()?;
            let mut stmt = conn
                .prepare(
                    "SELECT source_id, source_type, label, provenance_url, data_mode, record_count, imported_at, notes
                     FROM data_sources ORDER BY imported_at DESC",
                )
                .map_err(storage_error)?;
            let rows = stmt
                .query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, Option<String>>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, u64>(5)?,
                        row.get::<_, String>(6)?,
                        row.get::<_, Option<String>>(7)?,
                    ))
                })
                .map_err(storage_error)?;
            let mut sources = Vec::new();
            for row in rows {
                let (
                    source_id,
                    source_type,
                    label,
                    provenance_url,
                    data_mode,
                    record_count,
                    imported_at,
                    notes,
                ) = row.map_err(storage_error)?;
                sources.push(DataProvenance {
                    source_id,
                    source_type,
                    label,
                    provenance_url,
                    data_mode: parse_data_mode(&data_mode),
                    record_count: record_count as usize,
                    imported_at: parse_rfc3339(&imported_at)?,
                    notes,
                });
            }
            Ok(sources)
        }

        /// Persists a completed backtest.
        pub fn persist_backtest(&self, backtest: &PersistedBacktest) -> Result<(), DataError> {
            self.connection()?
                .execute(
                    "INSERT OR REPLACE INTO backtest_results
                     (id, strategy, status, summary_json, report_json, completed_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![
                        backtest.id,
                        backtest.strategy,
                        backtest.status,
                        backtest.summary_json,
                        backtest.report_json,
                        backtest.completed_at.to_rfc3339(),
                    ],
                )
                .map_err(storage_error)?;
            Ok(())
        }

        /// Loads persisted backtest rows.
        pub fn load_backtests(&self) -> Result<Vec<PersistedBacktest>, DataError> {
            let conn = self.connection()?;
            let mut stmt = conn
                .prepare(
                    "SELECT id, strategy, status, summary_json, report_json, completed_at
                     FROM backtest_results ORDER BY completed_at",
                )
                .map_err(storage_error)?;
            let rows = stmt
                .query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, String>(5)?,
                    ))
                })
                .map_err(storage_error)?;
            let mut backtests = Vec::new();
            for row in rows {
                let (id, strategy, status, summary_json, report_json, completed_at) =
                    row.map_err(storage_error)?;
                backtests.push(PersistedBacktest {
                    id,
                    strategy,
                    status,
                    summary_json,
                    report_json,
                    completed_at: parse_rfc3339(&completed_at)?,
                });
            }
            Ok(backtests)
        }

        /// Persists a named JSON app snapshot.
        pub fn persist_snapshot(&self, kind: &str, payload_json: &str) -> Result<(), DataError> {
            self.connection()?
                .execute(
                    "INSERT OR REPLACE INTO app_snapshots
                     (kind, payload_json, updated_at) VALUES (?1, ?2, ?3)",
                    params![kind, payload_json, Utc::now().to_rfc3339()],
                )
                .map_err(storage_error)?;
            Ok(())
        }

        /// Loads a named JSON app snapshot.
        pub fn load_snapshot(&self, kind: &str) -> Result<Option<String>, DataError> {
            let conn = self.connection()?;
            let mut stmt = conn
                .prepare("SELECT payload_json FROM app_snapshots WHERE kind = ?1")
                .map_err(storage_error)?;
            let mut rows = stmt.query(params![kind]).map_err(storage_error)?;
            if let Some(row) = rows.next().map_err(storage_error)? {
                Ok(Some(row.get::<_, String>(0).map_err(storage_error)?))
            } else {
                Ok(None)
            }
        }

        /// Persists an audit event JSON payload.
        pub fn persist_audit_event(
            &self,
            sequence: u64,
            payload_json: &str,
        ) -> Result<(), DataError> {
            self.connection()?
                .execute(
                    "INSERT OR REPLACE INTO audit_events
                     (sequence, payload_json, recorded_at) VALUES (?1, ?2, ?3)",
                    params![sequence, payload_json, Utc::now().to_rfc3339()],
                )
                .map_err(storage_error)?;
            Ok(())
        }

        /// Persists a metrics snapshot JSON payload.
        pub fn persist_metrics_snapshot(&self, payload_json: &str) -> Result<(), DataError> {
            self.connection()?
                .execute(
                    "INSERT OR REPLACE INTO metrics_snapshots
                     (captured_at, payload_json) VALUES (?1, ?2)",
                    params![Utc::now().to_rfc3339(), payload_json],
                )
                .map_err(storage_error)?;
            Ok(())
        }

        fn latest_public_source(&self) -> Result<Option<DataProvenance>, DataError> {
            Ok(self
                .data_sources()?
                .into_iter()
                .find(|source| source.data_mode == DataMode::PublicStooq))
        }

        fn connection(&self) -> Result<Connection, DataError> {
            Connection::open(&self.path).map_err(storage_error)
        }
    }

    fn query_json_payloads<T>(
        conn: &Connection,
        sql: &str,
        source_id: &str,
    ) -> Result<Vec<T>, DataError>
    where
        T: for<'de> Deserialize<'de>,
    {
        let mut stmt = conn.prepare(sql).map_err(storage_error)?;
        let rows = stmt
            .query_map(params![source_id], |row| row.get::<_, String>(0))
            .map_err(storage_error)?;
        let mut values = Vec::new();
        for row in rows {
            let payload = row.map_err(storage_error)?;
            values.push(serde_json::from_str(&payload).map_err(json_storage_error)?);
        }
        Ok(values)
    }

    fn data_mode_label(mode: DataMode) -> &'static str {
        match mode {
            DataMode::SyntheticSample => "SyntheticSample",
            DataMode::PublicStooq => "PublicStooq",
        }
    }

    fn parse_data_mode(value: &str) -> DataMode {
        match value {
            "PublicStooq" => DataMode::PublicStooq,
            _ => DataMode::SyntheticSample,
        }
    }

    fn parse_rfc3339(value: &str) -> Result<DateTime<Utc>, DataError> {
        DateTime::parse_from_rfc3339(value)
            .map(|date| date.with_timezone(&Utc))
            .map_err(|source| DataError::Storage {
                message: format!("invalid stored timestamp `{value}`: {source}"),
            })
    }

    fn storage_error(source: duckdb::Error) -> DataError {
        DataError::Storage {
            message: source.to_string(),
        }
    }

    fn json_storage_error(source: serde_json::Error) -> DataError {
        DataError::Storage {
            message: source.to_string(),
        }
    }
}

/// Provider-neutral historical data access retained for the initial demo crates.
#[async_trait]
pub trait MarketDataProvider: Send + Sync {
    /// Human-readable provider name.
    fn name(&self) -> &'static str;

    /// Returns historical bars for the request.
    async fn historical_bars(&self, request: HistoryRequest) -> Result<Vec<Bar>, DataError>;
}

/// In-memory mock data provider backed by fabricated bars.
#[derive(Debug, Clone)]
pub struct MockDataProvider {
    bars: Vec<Bar>,
}

impl MockDataProvider {
    /// Creates a provider from explicit bars.
    #[must_use]
    pub fn new(bars: Vec<Bar>) -> Self {
        Self { bars }
    }

    /// Empty mock provider.
    #[must_use]
    pub fn empty() -> Self {
        Self::new(Vec::new())
    }

    /// Fabricated GPW-scope sample, safe for public repositories.
    pub fn gpw_equities_sample() -> Result<Self, DataError> {
        let instrument = Instrument::polish_equity(Symbol::new("PQL")?, Venue::GpwMainMarket);
        let start = Utc
            .with_ymd_and_hms(2026, 1, 2, 8, 0, 0)
            .single()
            .ok_or(DataError::InvalidFixtureTimestamp)?;

        let bars = vec![
            build_bar(
                instrument.clone(),
                start,
                Decimal::new(10_000, 2),
                Decimal::new(10_120, 2),
                Decimal::new(9_940, 2),
                Decimal::new(10_080, 2),
                Decimal::new(12_000, 0),
            )?,
            build_bar(
                instrument,
                start + Duration::days(1),
                Decimal::new(10_080, 2),
                Decimal::new(10_210, 2),
                Decimal::new(10_010, 2),
                Decimal::new(10_170, 2),
                Decimal::new(15_000, 0),
            )?,
        ];

        Ok(Self::new(bars))
    }
}

#[async_trait]
impl MarketDataProvider for MockDataProvider {
    fn name(&self) -> &'static str {
        "mock"
    }

    async fn historical_bars(&self, request: HistoryRequest) -> Result<Vec<Bar>, DataError> {
        debug!(
            provider = self.name(),
            symbol = %request.instrument.symbol,
            "serving mock historical bars"
        );

        let bars = self
            .bars
            .iter()
            .filter(|bar| {
                bar.instrument == request.instrument
                    && bar.start >= request.start
                    && bar.start < request.end
            })
            .cloned()
            .collect();

        Ok(bars)
    }
}

#[derive(Debug, Deserialize)]
struct InstrumentCsvRow {
    instrument_id: String,
    symbol: String,
    isin: Option<String>,
    mic: String,
    venue: String,
    segment: String,
    instrument_type: String,
    currency: String,
    name: Option<String>,
    min_order_quantity: Option<String>,
    price_tick: Option<String>,
    data_regime: String,
    is_synthetic: bool,
}

#[derive(Debug, Deserialize)]
struct DailyBarCsvRow {
    symbol: String,
    trading_date: String,
    open: String,
    high: String,
    low: String,
    close: String,
    volume: String,
    currency: String,
    data_regime: String,
    is_synthetic: bool,
}

#[derive(Debug, Deserialize)]
struct CorporateActionCsvRow {
    symbol: String,
    ex_date: String,
    action_type: String,
    amount: Option<String>,
    ratio: Option<String>,
    currency: String,
    notes: Option<String>,
    data_regime: String,
    is_synthetic: bool,
}

#[derive(Debug, Deserialize)]
struct IndexMembershipCsvRow {
    index_symbol: String,
    symbol: String,
    effective_date: String,
    weight: Option<String>,
    data_regime: String,
    is_synthetic: bool,
}

#[derive(Debug, Deserialize)]
struct SectorMapCsvRow {
    symbol: String,
    sector: String,
    industry: String,
    data_regime: String,
    is_synthetic: bool,
}

fn build_bar(
    instrument: Instrument,
    start: DateTime<Utc>,
    open: Decimal,
    high: Decimal,
    low: Decimal,
    close: Decimal,
    volume: Decimal,
) -> Result<Bar, CoreError> {
    Ok(Bar {
        instrument,
        start,
        open: Price::pln(open)?,
        high: Price::pln(high)?,
        low: Price::pln(low)?,
        close: Price::pln(close)?,
        volume: Quantity::new(volume)?,
        data_regime: DataRegime::PreWats,
    })
}

fn index_instruments(
    instruments: &[Instrument],
    dataset: &str,
) -> Result<HashMap<String, Instrument>, DataError> {
    let mut by_symbol = HashMap::new();
    for (index, instrument) in instruments.iter().enumerate() {
        let row_number = index + 2;
        let symbol = instrument.symbol.as_str().to_string();
        if by_symbol
            .insert(symbol.clone(), instrument.clone())
            .is_some()
        {
            return invalid_row(dataset, row_number, format!("duplicate symbol `{symbol}`"));
        }
    }
    Ok(by_symbol)
}

fn instrument_for_symbol<'a>(
    dataset: &str,
    row_number: usize,
    symbol: &Symbol,
    instruments_by_symbol: &'a HashMap<String, Instrument>,
) -> Result<&'a Instrument, DataError> {
    instruments_by_symbol
        .get(symbol.as_str())
        .ok_or_else(|| DataError::UnknownInstrument {
            dataset: dataset.to_string(),
            row: row_number,
            symbol: symbol.as_str().to_string(),
        })
}

fn parse_optional_text(value: Option<String>) -> Option<String> {
    value
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
}

fn required_text(
    dataset: &str,
    row_number: usize,
    field: &'static str,
    value: String,
) -> Result<String, DataError> {
    let trimmed = value.trim().to_string();
    if trimmed.is_empty() {
        return invalid_row(dataset, row_number, format!("{field} cannot be empty"));
    }
    Ok(trimmed)
}

fn ensure_synthetic(dataset: &str, row_number: usize, is_synthetic: bool) -> Result<(), DataError> {
    if !is_synthetic {
        return invalid_row(
            dataset,
            row_number,
            "sample CSV rows must be marked is_synthetic=true",
        );
    }
    Ok(())
}

fn validate_source_regime(
    dataset: &str,
    row_number: usize,
    expected: DataRegime,
    actual: DataRegime,
) -> Result<(), DataError> {
    if expected != actual {
        return invalid_row(
            dataset,
            row_number,
            format!("data_regime {actual:?} does not match loader regime {expected:?}"),
        );
    }
    Ok(())
}

fn parse_decimal(
    dataset: &str,
    row_number: usize,
    field: &'static str,
    value: &str,
) -> Result<Decimal, DataError> {
    value.trim().parse::<Decimal>().map_err(|source| {
        invalid_row_value(
            dataset,
            row_number,
            format!("{field} must be a decimal: {source}"),
        )
    })
}

fn parse_optional_decimal(
    dataset: &str,
    row_number: usize,
    field: &'static str,
    value: Option<String>,
) -> Result<Option<Decimal>, DataError> {
    match parse_optional_text(value) {
        Some(value) => parse_decimal(dataset, row_number, field, &value).map(Some),
        None => Ok(None),
    }
}

fn parse_price(
    dataset: &str,
    row_number: usize,
    field: &'static str,
    value: &str,
    currency: Currency,
) -> Result<Price, DataError> {
    Price::new(parse_decimal(dataset, row_number, field, value)?, currency).map_err(|source| {
        invalid_row_value(dataset, row_number, format!("{field} is invalid: {source}"))
    })
}

fn parse_quantity(
    dataset: &str,
    row_number: usize,
    field: &'static str,
    value: &str,
) -> Result<Quantity, DataError> {
    Quantity::new(parse_decimal(dataset, row_number, field, value)?).map_err(|source| {
        invalid_row_value(dataset, row_number, format!("{field} is invalid: {source}"))
    })
}

fn parse_trading_date(
    dataset: &str,
    row_number: usize,
    field: &'static str,
    value: &str,
) -> Result<TradingDate, DataError> {
    let date = NaiveDate::parse_from_str(value.trim(), "%Y-%m-%d").map_err(|source| {
        invalid_row_value(
            dataset,
            row_number,
            format!("{field} must be YYYY-MM-DD: {source}"),
        )
    })?;
    Ok(TradingDate::new(date))
}

fn trading_date_to_utc_start(trading_date: TradingDate) -> DateTime<Utc> {
    let naive = trading_date
        .as_naive_date()
        .and_hms_opt(0, 0, 0)
        .unwrap_or_else(|| trading_date.as_naive_date().and_time(Default::default()));
    DateTime::from_naive_utc_and_offset(naive, Utc)
}

fn parse_currency(dataset: &str, row_number: usize, value: &str) -> Result<Currency, DataError> {
    match normalize_code(value).as_str() {
        "PLN" => Ok(Currency::Pln),
        "EUR" => Ok(Currency::Eur),
        "USD" => Ok(Currency::Usd),
        "CHF" => Ok(Currency::Chf),
        "GBP" => Ok(Currency::Gbp),
        "UNKNOWN" => Ok(Currency::Unknown),
        other => invalid_row(
            dataset,
            row_number,
            format!("unsupported currency `{other}`"),
        ),
    }
}

fn parse_venue(dataset: &str, row_number: usize, value: &str) -> Result<Venue, DataError> {
    match normalize_code(value).as_str() {
        "GPWMAIN" | "GPW_MAIN" | "GPW" => Ok(Venue::GPWMain),
        "NEWCONNECT" | "NEW_CONNECT" => Ok(Venue::NewConnect),
        "CATALYST" => Ok(Venue::Catalyst),
        "BONDSPOT" | "BOND_SPOT" => Ok(Venue::BondSpot),
        "UNKNOWN" => Ok(Venue::Unknown),
        other => invalid_row(dataset, row_number, format!("unsupported venue `{other}`")),
    }
}

fn parse_market_segment(
    dataset: &str,
    row_number: usize,
    value: &str,
) -> Result<MarketSegment, DataError> {
    match normalize_code(value).as_str() {
        "MAINMARKET" | "MAIN_MARKET" => Ok(MarketSegment::MainMarket),
        "NEWCONNECT" | "NEW_CONNECT" => Ok(MarketSegment::NewConnect),
        "CATALYST" => Ok(MarketSegment::Catalyst),
        "BONDSPOT" | "BOND_SPOT" => Ok(MarketSegment::BondSpot),
        "DERIVATIVES" => Ok(MarketSegment::Derivatives),
        "INDICES" => Ok(MarketSegment::Indices),
        "UNKNOWN" => Ok(MarketSegment::Unknown),
        other => invalid_row(
            dataset,
            row_number,
            format!("unsupported market segment `{other}`"),
        ),
    }
}

fn parse_instrument_type(
    dataset: &str,
    row_number: usize,
    value: &str,
) -> Result<InstrumentType, DataError> {
    match normalize_code(value).as_str() {
        "EQUITY" => Ok(InstrumentType::Equity),
        "ETF" => Ok(InstrumentType::ETF),
        "ETC" => Ok(InstrumentType::ETC),
        "ETN" => Ok(InstrumentType::ETN),
        "FUTURE" => Ok(InstrumentType::Future),
        "OPTION" => Ok(InstrumentType::Option),
        "BOND" => Ok(InstrumentType::Bond),
        "INDEX" => Ok(InstrumentType::Index),
        "WARRANT" => Ok(InstrumentType::Warrant),
        "CERTIFICATE" => Ok(InstrumentType::Certificate),
        "UNKNOWN" => Ok(InstrumentType::Unknown),
        other => invalid_row(
            dataset,
            row_number,
            format!("unsupported instrument type `{other}`"),
        ),
    }
}

fn parse_data_regime(
    dataset: &str,
    row_number: usize,
    value: &str,
) -> Result<DataRegime, DataError> {
    match normalize_code(value).as_str() {
        "PREWATS" | "PRE_WATS" => Ok(DataRegime::PreWats),
        "WATSREHEARSAL" | "WATS_REHEARSAL" => Ok(DataRegime::WatsRehearsal),
        "POSTWATS" | "POST_WATS" => Ok(DataRegime::PostWats),
        "UNKNOWN" => Ok(DataRegime::Unknown),
        other => invalid_row(
            dataset,
            row_number,
            format!("unsupported data regime `{other}`"),
        ),
    }
}

fn parse_corporate_action_type(
    dataset: &str,
    row_number: usize,
    value: &str,
) -> Result<CorporateActionType, DataError> {
    match normalize_code(value).as_str() {
        "DIVIDEND" => Ok(CorporateActionType::Dividend),
        "SPLIT" => Ok(CorporateActionType::Split),
        "RIGHTSISSUE" | "RIGHTS_ISSUE" => Ok(CorporateActionType::RightsIssue),
        "SPINOFF" | "SPIN_OFF" => Ok(CorporateActionType::SpinOff),
        "MERGER" => Ok(CorporateActionType::Merger),
        "OTHER" => Ok(CorporateActionType::Other),
        other => invalid_row(
            dataset,
            row_number,
            format!("unsupported corporate action type `{other}`"),
        ),
    }
}

fn normalize_code(value: &str) -> String {
    value
        .trim()
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect::<String>()
        .to_ascii_uppercase()
}

fn invalid_row<T>(
    dataset: &str,
    row_number: usize,
    message: impl Into<String>,
) -> Result<T, DataError> {
    Err(invalid_row_value(dataset, row_number, message))
}

fn invalid_row_value(dataset: &str, row_number: usize, message: impl Into<String>) -> DataError {
    DataError::InvalidRow {
        dataset: dataset.to_string(),
        row: row_number,
        message: message.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[tokio::test]
    async fn mock_provider_filters_bars() -> Result<(), DataError> {
        let provider = MockDataProvider::gpw_equities_sample()?;
        let instrument = Instrument::polish_equity(Symbol::new("PQL")?, Venue::GpwMainMarket);
        let start = Utc
            .with_ymd_and_hms(2026, 1, 2, 0, 0, 0)
            .single()
            .ok_or(DataError::InvalidFixtureTimestamp)?;
        let end = start + Duration::days(1);
        let request = HistoryRequest::new(instrument, start, end)?;

        let bars = provider.historical_bars(request).await?;

        assert_eq!(bars.len(), 1);
        assert_eq!(bars[0].instrument.symbol.as_str(), "PQL");
        Ok(())
    }

    #[tokio::test]
    async fn loads_sample_instruments_and_bars() -> Result<(), DataError> {
        let store = load_synthetic_sample()?;

        assert_eq!(store.instruments().len(), 10);
        assert_eq!(store.daily_bar_records().len(), 20);

        let pko_bars = store
            .daily_bars(HistoricalBarQuery::for_symbol(Symbol::new("PKO")?))
            .await?;
        assert_eq!(pko_bars.len(), 2);
        assert!(pko_bars
            .iter()
            .all(|bar| bar.data_regime == DataRegime::PreWats));
        Ok(())
    }

    #[test]
    fn invalid_bar_rows_include_dataset_and_row() -> Result<(), DataError> {
        let loader = CsvDataLoader::synthetic_sample();
        let instruments =
            loader.load_instruments_reader(SAMPLE_INSTRUMENT_CSV.as_bytes(), "instruments-test")?;
        let instruments_by_symbol = index_instruments(&instruments, "instruments-test")?;
        let error = loader
            .load_daily_bars_reader(
                INVALID_BAR_CSV.as_bytes(),
                "bars-test",
                &instruments_by_symbol,
            )
            .err()
            .ok_or(DataError::InvalidFixtureTimestamp)?;

        assert!(matches!(
            error,
            DataError::InvalidRow {
                ref dataset,
                row: 2,
                ..
            } if dataset == "bars-test"
        ));
        Ok(())
    }

    #[cfg(feature = "stooq")]
    #[test]
    fn stooq_parser_accepts_daily_csv() -> Result<(), DataError> {
        let instrument = Instrument::polish_equity(Symbol::new("PKO")?, Venue::GPWMain);
        let bars = stooq::parse_stooq_daily_csv(STOOQ_DAILY_CSV, instrument, "stooq-test")?;

        assert_eq!(bars.len(), 2);
        assert_eq!(bars[0].instrument.symbol.as_str(), "PKO");
        assert_eq!(bars[0].close.value(), Decimal::new(10044, 2));
        assert_eq!(bars[0].data_regime, DataRegime::PreWats);
        Ok(())
    }

    #[cfg(feature = "stooq")]
    #[test]
    fn stooq_parser_rejects_invalid_daily_csv() -> Result<(), DataError> {
        let instrument = Instrument::polish_equity(Symbol::new("PKO")?, Venue::GPWMain);
        let error = stooq::parse_stooq_daily_csv(
            "Date,Open,High,Low,Close,Volume\n2026-06-09,100,99,98,100,1000\n",
            instrument,
            "bad-stooq",
        )
        .err()
        .ok_or(DataError::InvalidFixtureTimestamp)?;

        assert!(matches!(
            error,
            DataError::InvalidRow {
                ref dataset,
                row: 2,
                ..
            } if dataset == "bad-stooq"
        ));
        Ok(())
    }

    #[cfg(feature = "stooq")]
    #[test]
    fn stooq_parser_rejects_access_denied() -> Result<(), DataError> {
        let instrument = Instrument::polish_equity(Symbol::new("PKO")?, Venue::GPWMain);
        let error = stooq::parse_stooq_daily_csv("Access denied", instrument, "stooq-denied")
            .err()
            .ok_or(DataError::InvalidFixtureTimestamp)?;

        assert!(matches!(
            error,
            DataError::InvalidRow {
                ref dataset,
                row: 1,
                ..
            } if dataset == "stooq-denied"
        ));
        Ok(())
    }

    #[cfg(feature = "stooq")]
    #[test]
    fn stooq_provider_symbol_uses_default_and_overrides() {
        let empty = BTreeMap::new();
        assert_eq!(stooq::stooq_provider_symbol("PKO", &empty), "PKO.pl");
        assert_eq!(stooq::stooq_provider_symbol("KGH.pl", &empty), "KGH.pl");

        let mut overrides = BTreeMap::new();
        overrides.insert("PKO".to_string(), "custom.pko".to_string());
        assert_eq!(
            stooq::stooq_provider_symbol("PKO", &overrides),
            "custom.pko"
        );
    }

    #[cfg(all(feature = "duckdb", feature = "stooq"))]
    #[test]
    fn duckdb_storage_survives_reopen() -> Result<(), DataError> {
        let dir = tempfile::tempdir().map_err(|source| DataError::Storage {
            message: source.to_string(),
        })?;
        let db_path = dir.path().join("polquant.duckdb");
        let instrument = Instrument::polish_equity(Symbol::new("PKO")?, Venue::GPWMain);
        let bars = stooq::parse_stooq_daily_csv(STOOQ_DAILY_CSV, instrument.clone(), "stooq-test")?;
        let import = PublicDataImport {
            source: DataProvenance {
                source_id: "stooq-test".to_string(),
                source_type: "stooq".to_string(),
                label: "Stooq test".to_string(),
                provenance_url: Some("https://stooq.com/db/h/".to_string()),
                data_mode: DataMode::PublicStooq,
                record_count: 3,
                imported_at: Utc::now(),
                notes: Some("test import".to_string()),
            },
            instruments: vec![instrument],
            daily_bars: bars,
            warnings: Vec::new(),
        };

        {
            let store = storage::LocalDuckDbStore::new(&db_path)?;
            store.init_schema()?;
            store.persist_import(&import)?;
            store.persist_snapshot("orders", "{\"orders\":[]}")?;
        }
        let reopened = storage::LocalDuckDbStore::new(&db_path)?;
        let loaded = reopened
            .load_latest_imported_store()?
            .ok_or(DataError::InvalidFixtureTimestamp)?;

        assert_eq!(loaded.instruments().len(), 1);
        assert_eq!(loaded.daily_bar_records().len(), 2);
        assert_eq!(
            reopened.load_snapshot("orders")?,
            Some("{\"orders\":[]}".to_string())
        );
        Ok(())
    }

    const SAMPLE_INSTRUMENT_CSV: &str = "\
instrument_id,symbol,isin,mic,venue,segment,instrument_type,currency,name,min_order_quantity,price_tick,data_regime,is_synthetic
SYN-PKO,PKO,PLPKO0000008,XWAR,GPWMain,MainMarket,Equity,PLN,Synthetic PKO,1,0.01,PreWats,true
";

    const INVALID_BAR_CSV: &str = "\
symbol,trading_date,open,high,low,close,volume,currency,data_regime,is_synthetic
PKO,2026-01-02,100.00,99.00,98.00,100.50,1000,PLN,PreWats,true
";

    const STOOQ_DAILY_CSV: &str = "\
Date,Open,High,Low,Close,Volume
2026-06-09,99.99,101.40,98.79,100.44,1307535
2026-06-10,100.10,100.10,97.82,98.57,1080753
";
}
