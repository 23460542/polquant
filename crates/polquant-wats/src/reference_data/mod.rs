//! Reference-data helpers for deterministic WATS fixtures.

use crate::WatsResult;
use chrono::{TimeZone, Utc};
use polquant_core::{
    DataRegime, Instrument, InstrumentId, InstrumentType, MarketSegment, ReferenceDataSnapshot,
    Symbol, TradingDate, Venue, ISIN, MIC,
};

/// Builds a tiny synthetic reference-data snapshot for WATS mock fixtures.
pub fn synthetic_reference_data_snapshot(
    snapshot_id: impl Into<String>,
    data_regime: DataRegime,
) -> WatsResult<ReferenceDataSnapshot> {
    let symbol = Symbol::new("PKO")?;
    let instrument = Instrument {
        id: InstrumentId::new("SYN-GPW-PKO")?,
        symbol,
        isin: Some(ISIN::new("PLPKO0000008")?),
        mic: MIC::new("XWAR")?,
        venue: Venue::GPWMain,
        segment: MarketSegment::MainMarket,
        instrument_type: InstrumentType::Equity,
        currency: polquant_core::Currency::Pln,
        name: Some("Synthetic PKO Bank".to_string()),
        min_order_quantity: None,
        price_tick: None,
    };

    Ok(ReferenceDataSnapshot {
        snapshot_id: snapshot_id.into(),
        trading_date: TradingDate::from_ymd(2026, 7, 1)?,
        as_of: Utc
            .with_ymd_and_hms(2026, 7, 1, 6, 0, 0)
            .single()
            .ok_or(crate::WatsError::NotImplemented)?,
        data_regime,
        instruments: vec![instrument],
        source: Some("synthetic-wats-mock".to_string()),
    })
}
