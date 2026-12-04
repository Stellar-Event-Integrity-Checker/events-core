//! Compare the events from both sources and list every difference.
//!
//! Each event is identified by its ledger, its transaction hash and its
//! event id (`<TOID>-<event index>`, the format Stellar RPC uses). `meta.rs`
//! computes the same id for events found in transaction metadata, so an
//! event present in both sources has the same key in both.

use serde::{Deserialize, Serialize};

/// The four kinds of problem this tool reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum FindingKind {
    /// In the transaction metadata, but `getEvents` did not return it.
    MissingInRpc,
    /// Returned by `getEvents`, but not in the transaction metadata.
    MissingInMeta,
    /// Returned more than once by the same source.
    Duplicate,
    /// `getEvents` returned it before an event that should come first.
    OutOfOrder,
}

impl FindingKind {
    /// The name used in reports, e.g. `MISSING_IN_RPC`.
    pub fn as_str(&self) -> &'static str {
        match self {
            FindingKind::MissingInRpc => "MISSING_IN_RPC",
            FindingKind::MissingInMeta => "MISSING_IN_META",
            FindingKind::Duplicate => "DUPLICATE",
            FindingKind::OutOfOrder => "OUT_OF_ORDER",
        }
    }
}

/// One problem found while comparing the two sources.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub kind: FindingKind,
    pub ledger: u32,
    pub tx_hash: String,
    /// Full event id, `<TOID>-<event index>`.
    pub event_id: String,
    /// The event index part of the id (the number after the hyphen).
    pub event_index: u32,
    /// A sentence explaining the problem.
    pub detail: String,
}

/// The event index part of an id: "0026088958500839424-0000000003" -> 3.
/// Returns 0 if the id has no valid index part.
pub fn event_index(event_id: &str) -> u32 {
    event_id
        .split('-')
        .nth(1)
        .and_then(|index| index.parse().ok())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_index_reads_the_part_after_the_hyphen() {
        assert_eq!(event_index("0026088958500839424-0000000003"), 3);
        assert_eq!(event_index("0026088958500839424-4294967295"), u32::MAX);
        assert_eq!(event_index("garbage"), 0);
    }

    #[test]
    fn kinds_have_report_names() {
        assert_eq!(FindingKind::MissingInRpc.as_str(), "MISSING_IN_RPC");
        assert_eq!(FindingKind::MissingInMeta.as_str(), "MISSING_IN_META");
        assert_eq!(FindingKind::Duplicate.as_str(), "DUPLICATE");
        assert_eq!(FindingKind::OutOfOrder.as_str(), "OUT_OF_ORDER");
        let json = serde_json::to_string(&FindingKind::MissingInRpc).unwrap();
        assert_eq!(json, "\"MISSING_IN_RPC\"");
    }
}
