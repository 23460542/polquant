//! Drop-copy gateway boundary.

use polquant_core::ExecutionReport;
use serde::{Deserialize, Serialize};

/// In-memory drop-copy batch for mock and future adapter tests.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DropCopyBatch {
    /// Normalized execution reports.
    pub reports: Vec<ExecutionReport>,
}
