//! Risk gateway boundary types.

use crate::WatsRejectReason;
use serde::{Deserialize, Serialize};

/// Result of a WATS-side risk check after normalization.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum WatsRiskDecision {
    /// Order may proceed.
    Approved,
    /// Order should be rejected.
    Rejected(WatsRejectReason),
}
