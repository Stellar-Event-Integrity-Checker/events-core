//! Compare the events from both sources and list every difference.
//!
//! Each event is identified by its ledger, its transaction hash and its
//! event id (`<TOID>-<event index>`, the format Stellar RPC uses). `meta.rs`
//! computes the same id for events found in transaction metadata, so an
//! event present in both sources has the same key in both.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::meta::MetaEvent;
use crate::rpc::RpcEvent;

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

/// What identifies an event: (ledger, transaction hash, event id).
type EventKey = (u32, String, String);

fn rpc_key(event: &RpcEvent) -> EventKey {
    (event.ledger, event.tx_hash.clone(), event.id.clone())
}

fn meta_key(event: &MetaEvent) -> EventKey {
    (event.ledger, event.tx_hash.clone(), event.id.clone())
}

/// Build a finding for the event with the given key.
fn finding(kind: FindingKind, key: &EventKey, detail: String) -> Finding {
    let (ledger, tx_hash, event_id) = key;
    Finding {
        kind,
        ledger: *ledger,
        tx_hash: tx_hash.clone(),
        event_id: event_id.clone(),
        event_index: event_index(event_id),
        detail,
    }
}

/// Events that one source has and the other does not.
///
/// Uses sets of keys, so each missing event is reported once even if the
/// other source has it twice (that case is a `DUPLICATE`, reported separately).
pub fn find_missing(rpc: &[RpcEvent], meta: &[MetaEvent]) -> Vec<Finding> {
    let rpc_keys: BTreeSet<EventKey> = rpc.iter().map(rpc_key).collect();
    let meta_keys: BTreeSet<EventKey> = meta.iter().map(meta_key).collect();
    let mut findings = Vec::new();
    for key in meta_keys.difference(&rpc_keys) {
        let detail = "event is in the transaction metadata but getEvents did not return it";
        findings.push(finding(FindingKind::MissingInRpc, key, detail.to_string()));
    }
    for key in rpc_keys.difference(&meta_keys) {
        let detail = "getEvents returned this event but it is not in the transaction metadata";
        findings.push(finding(FindingKind::MissingInMeta, key, detail.to_string()));
    }
    findings
}

/// Keys that appear more than once in a list, each reported once, in order.
fn repeated_keys(keys: Vec<EventKey>) -> Vec<(EventKey, usize)> {
    let mut counts: BTreeMap<EventKey, usize> = BTreeMap::new();
    for key in keys {
        *counts.entry(key).or_insert(0) += 1;
    }
    counts.into_iter().filter(|(_, count)| *count > 1).collect()
}

/// Events that a source returned more than once.
///
/// A duplicate in `getEvents` usually means pages overlapped (an indexer
/// that does not deduplicate would count the event twice). A duplicate in
/// the metadata would mean two events got the same id, which points to a
/// bug in this tool's id rules.
pub fn find_duplicates(rpc: &[RpcEvent], meta: &[MetaEvent]) -> Vec<Finding> {
    let mut findings = Vec::new();
    for (key, count) in repeated_keys(rpc.iter().map(rpc_key).collect()) {
        let detail = format!("getEvents returned this event {count} times");
        findings.push(finding(FindingKind::Duplicate, &key, detail));
    }
    for (key, count) in repeated_keys(meta.iter().map(meta_key).collect()) {
        let detail = format!("the transaction metadata contains this event id {count} times");
        findings.push(finding(FindingKind::Duplicate, &key, detail));
    }
    findings
}

/// `getEvents` results that break the expected order.
///
/// The RPC promises events in id order (ledger, then transaction, then
/// operation, then event index). Ids are zero-padded, so comparing them as
/// text gives that same order. An event whose id is *smaller* than the one
/// before it is out of order; an equal id is a duplicate, not reported here.
pub fn find_out_of_order(rpc: &[RpcEvent]) -> Vec<Finding> {
    let mut findings = Vec::new();
    for pair in rpc.windows(2) {
        let (previous, current) = (&pair[0], &pair[1]);
        if current.id < previous.id {
            let detail = format!("getEvents returned this event after {}", previous.id);
            findings.push(finding(FindingKind::OutOfOrder, &rpc_key(current), detail));
        }
    }
    findings
}

/// Compare both sources and return every finding, sorted by ledger, then
/// event id, then kind, so reports are stable and easy to read.
pub fn reconcile(rpc: &[RpcEvent], meta: &[MetaEvent]) -> Vec<Finding> {
    let mut findings = find_missing(rpc, meta);
    findings.extend(find_duplicates(rpc, meta));
    findings.extend(find_out_of_order(rpc));
    findings.sort_by(|a, b| (a.ledger, &a.event_id, a.kind).cmp(&(b.ledger, &b.event_id, b.kind)));
    findings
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

    const TX_A: &str = "aaaa000000000000000000000000000000000000000000000000000000000000";
    const TX_B: &str = "bbbb000000000000000000000000000000000000000000000000000000000000";

    /// A hand-made `getEvents` event at the given position.
    fn rpc_event(ledger: u32, tx_hash: &str, id: &str) -> RpcEvent {
        RpcEvent {
            event_type: "contract".to_string(),
            ledger,
            ledger_closed_at: "2026-12-04T14:41:00Z".to_string(),
            contract_id: "CB4AKMZANAGL7VLHPWMEAUC6YYAXJPROMLBHKJNOEAMHUEYRLR2DYKAG".to_string(),
            id: id.to_string(),
            transaction_index: None,
            operation_index: None,
            topic: vec![],
            value: String::new(),
            tx_hash: tx_hash.to_string(),
        }
    }

    /// A hand-made metadata event at the given position.
    fn meta_event(ledger: u32, tx_hash: &str, id: &str) -> MetaEvent {
        MetaEvent {
            ledger,
            tx_hash: tx_hash.to_string(),
            id: id.to_string(),
            contract_id: "CB4AKMZANAGL7VLHPWMEAUC6YYAXJPROMLBHKJNOEAMHUEYRLR2DYKAG".to_string(),
            topic: vec![],
            value: String::new(),
        }
    }

    const ID_1: &str = "0000000429496770560-0000000000"; // ledger 100
    const ID_2: &str = "0000000429496770560-0000000001";
    const ID_3: &str = "0000000433791737856-0000000000"; // ledger 101

    #[test]
    fn same_events_in_both_sources_are_not_missing() {
        let rpc = vec![rpc_event(100, TX_A, ID_1), rpc_event(100, TX_A, ID_2)];
        let meta = vec![meta_event(100, TX_A, ID_2), meta_event(100, TX_A, ID_1)];
        assert!(find_missing(&rpc, &meta).is_empty());
    }

    #[test]
    fn event_only_in_meta_is_missing_in_rpc() {
        let rpc = vec![rpc_event(100, TX_A, ID_1)];
        let meta = vec![meta_event(100, TX_A, ID_1), meta_event(101, TX_B, ID_3)];
        let findings = find_missing(&rpc, &meta);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].kind, FindingKind::MissingInRpc);
        assert_eq!(findings[0].ledger, 101);
        assert_eq!(findings[0].tx_hash, TX_B);
        assert_eq!(findings[0].event_id, ID_3);
        assert_eq!(findings[0].event_index, 0);
    }

    #[test]
    fn event_only_in_rpc_is_missing_in_meta() {
        let rpc = vec![rpc_event(100, TX_A, ID_1), rpc_event(100, TX_A, ID_2)];
        let meta = vec![meta_event(100, TX_A, ID_1)];
        let findings = find_missing(&rpc, &meta);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].kind, FindingKind::MissingInMeta);
        assert_eq!(findings[0].event_index, 1);
    }

    #[test]
    fn same_id_in_another_transaction_is_a_different_event() {
        let rpc = vec![rpc_event(100, TX_A, ID_1)];
        let meta = vec![meta_event(100, TX_B, ID_1)];
        let kinds: Vec<FindingKind> = find_missing(&rpc, &meta).iter().map(|f| f.kind).collect();
        assert_eq!(
            kinds,
            vec![FindingKind::MissingInRpc, FindingKind::MissingInMeta]
        );
    }

    #[test]
    fn no_duplicates_in_distinct_events() {
        let rpc = vec![rpc_event(100, TX_A, ID_1), rpc_event(100, TX_A, ID_2)];
        let meta = vec![meta_event(100, TX_A, ID_1), meta_event(100, TX_A, ID_2)];
        assert!(find_duplicates(&rpc, &meta).is_empty());
    }

    #[test]
    fn event_returned_twice_by_rpc_is_a_duplicate() {
        // Pagination overlap: the last event of one page repeated as the
        // first event of the next page.
        let rpc = vec![
            rpc_event(100, TX_A, ID_1),
            rpc_event(100, TX_A, ID_2),
            rpc_event(100, TX_A, ID_2),
            rpc_event(101, TX_B, ID_3),
        ];
        let findings = find_duplicates(&rpc, &[]);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].kind, FindingKind::Duplicate);
        assert_eq!(findings[0].event_id, ID_2);
        assert_eq!(findings[0].detail, "getEvents returned this event 2 times");
    }

    #[test]
    fn duplicate_in_meta_is_reported_too() {
        let meta = vec![meta_event(101, TX_B, ID_3); 3];
        let findings = find_duplicates(&[], &meta);
        assert_eq!(findings.len(), 1);
        assert!(findings[0].detail.contains("3 times"));
    }

    #[test]
    fn events_in_id_order_are_fine() {
        let rpc = vec![
            rpc_event(100, TX_A, ID_1),
            rpc_event(100, TX_A, ID_2),
            rpc_event(101, TX_B, ID_3),
        ];
        assert!(find_out_of_order(&rpc).is_empty());
    }

    #[test]
    fn event_after_a_later_one_is_out_of_order() {
        let rpc = vec![
            rpc_event(101, TX_B, ID_3),
            rpc_event(100, TX_A, ID_1),
            rpc_event(100, TX_A, ID_2),
        ];
        let findings = find_out_of_order(&rpc);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].kind, FindingKind::OutOfOrder);
        assert_eq!(findings[0].event_id, ID_1);
        assert_eq!(
            findings[0].detail,
            format!("getEvents returned this event after {ID_3}")
        );
    }

    #[test]
    fn repeated_event_is_not_out_of_order() {
        let rpc = vec![rpc_event(100, TX_A, ID_1), rpc_event(100, TX_A, ID_1)];
        assert!(find_out_of_order(&rpc).is_empty());
    }

    #[test]
    fn empty_range_has_no_findings() {
        assert!(reconcile(&[], &[]).is_empty());
    }

    #[test]
    fn findings_of_every_kind_come_back_sorted() {
        let rpc = vec![
            rpc_event(101, TX_B, ID_3),
            rpc_event(100, TX_A, ID_2),
            rpc_event(100, TX_A, ID_2),
        ];
        let meta = vec![meta_event(100, TX_A, ID_1), meta_event(100, TX_A, ID_2)];
        let found: Vec<(u32, FindingKind)> = reconcile(&rpc, &meta)
            .iter()
            .map(|f| (f.ledger, f.kind))
            .collect();
        assert_eq!(
            found,
            vec![
                (100, FindingKind::MissingInRpc),  // ID_1
                (100, FindingKind::Duplicate),     // ID_2
                (100, FindingKind::OutOfOrder),    // ID_2 after ID_3
                (101, FindingKind::MissingInMeta), // ID_3
            ]
        );
    }

    /// Real recorded testnet data: `getEvents` pages and the metadata of
    /// every transaction in ledger 6074309.
    fn real_ledger_6074309() -> (Vec<RpcEvent>, Vec<MetaEvent>) {
        use crate::rpc::{parse_response, EventsPage, TransactionsPage};
        let read = |name: &str| {
            let path = format!("{}/fixtures/rpc/{name}", env!("CARGO_MANIFEST_DIR"));
            std::fs::read_to_string(path).unwrap()
        };
        let mut rpc = Vec::new();
        for page in 1..=2 {
            let page: EventsPage =
                parse_response(&read(&format!("get_events_page_{page}.json"))).unwrap();
            rpc.extend(page.events.into_iter().filter(|e| e.ledger == 6074309));
        }
        let mut transactions = Vec::new();
        for page in 1..=3 {
            let page: TransactionsPage =
                parse_response(&read(&format!("get_transactions_page_{page}.json"))).unwrap();
            transactions.extend(
                page.transactions
                    .into_iter()
                    .filter(|t| t.ledger == 6074309),
            );
        }
        let contract = "CB4AKMZANAGL7VLHPWMEAUC6YYAXJPROMLBHKJNOEAMHUEYRLR2DYKAG";
        let meta = crate::meta::extract_contract_events(&transactions, contract).unwrap();
        (rpc, meta)
    }

    #[test]
    fn real_paginated_data_reconciles_cleanly() {
        // The 5 events of this ledger came back over two getEvents pages.
        let (rpc, meta) = real_ledger_6074309();
        assert_eq!(rpc.len(), 5);
        assert!(reconcile(&rpc, &meta).is_empty());
    }

    #[test]
    fn real_data_with_a_dropped_event_is_caught() {
        // Simulate an RPC that silently lost one event (the failure mode
        // this tool exists to catch).
        let (mut rpc, meta) = real_ledger_6074309();
        let lost = rpc.remove(2);
        let findings = reconcile(&rpc, &meta);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].kind, FindingKind::MissingInRpc);
        assert_eq!(findings[0].event_id, lost.id);
        assert_eq!(findings[0].tx_hash, lost.tx_hash);
    }
}
