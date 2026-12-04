//! Extract contract events from transaction metadata.
//!
//! Every transaction returned by `getTransactions` carries `resultMetaXdr`: a
//! base64-encoded XDR `TransactionMeta`. It records everything the
//! transaction changed, including the contract events it emitted. This is
//! our second, independent source of events, to compare with `getEvents`.
//!
//! To compare the two we give each event found here the same id Stellar RPC
//! would give it (`<TOID>-<event index>`). The rules below copy the RPC's
//! (stellar-rpc `sqlitedb/event.go` and `store.StageSentinels`):
//!
//! | Where the event is in the meta          | TOID tx part       | TOID op part | event index                      |
//! |-----------------------------------------|--------------------|--------------|----------------------------------|
//! | operation `i`, event `j`                | application order  | `i`          | `j`                              |
//! | transaction event, stage BeforeAllTxs   | 0                  | 0            | counter over the whole ledger    |
//! | transaction event, stage AfterTx        | application order  | 4095 (max)   | counter within the transaction   |
//! | transaction event, stage AfterAllTxs    | 1048575 (max)      | 0            | counter over the whole ledger    |
//!
//! Transaction-level events (fees, refunds) only exist in `TransactionMeta`
//! V4 (protocol 23+). In V3 the contract events live in `soroban_meta.events`
//! and belong to operation 0 (a Soroban transaction has one operation).

use serde::{Deserialize, Serialize};
use stellar_xdr::{
    ContractEvent, ContractEventBody, ContractEventType, Limits, ReadXdr, TransactionEventStage,
    TransactionMeta, WriteXdr,
};
use thiserror::Error;

use crate::rpc::RpcTransaction;

/// Largest value of the 20-bit transaction part of a TOID (SEP-35).
pub const TOID_TX_MAX: u32 = 0xF_FFFF;

/// Largest value of the 12-bit operation part of a TOID (SEP-35).
pub const TOID_OP_MAX: u32 = 0xFFF;

/// Something in the metadata could not be decoded.
#[derive(Debug, Error, PartialEq)]
#[error("cannot decode metadata of transaction {tx_hash}: {reason}")]
pub struct MetaError {
    pub tx_hash: String,
    pub reason: String,
}

/// A contract event found in transaction metadata.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MetaEvent {
    pub ledger: u32,
    pub tx_hash: String,
    /// The id Stellar RPC gives this event (see the module docs).
    pub id: String,
    /// StrKey of the contract that emitted the event ("C...").
    pub contract_id: String,
    /// Topics, each a base64-encoded XDR `ScVal` (same format as `getEvents`).
    pub topic: Vec<String>,
    /// Event data, a base64-encoded XDR `ScVal` (same format as `getEvents`).
    pub value: String,
}

/// Build an event id exactly like Stellar RPC: a 19-digit zero-padded TOID,
/// a hyphen, and a 10-digit zero-padded event index.
///
/// A TOID packs three numbers into one: ledger (top 32 bits), transaction
/// (next 20 bits) and operation (low 12 bits).
pub fn event_id(ledger: u32, tx: u32, op: u32, event_index: u32) -> String {
    let toid = (u64::from(ledger) << 32)
        | (u64::from(tx & TOID_TX_MAX) << 12)
        | u64::from(op & TOID_OP_MAX);
    format!("{toid:019}-{event_index:010}")
}

/// Decode a transaction's base64 `resultMetaXdr`.
pub fn decode_meta(tx_hash: &str, meta_xdr: &str) -> Result<TransactionMeta, MetaError> {
    TransactionMeta::from_xdr_base64(meta_xdr, Limits::none()).map_err(|e| MetaError {
        tx_hash: tx_hash.to_string(),
        reason: e.to_string(),
    })
}

/// Operation-level events: `(operation index, event index, event)` for every
/// contract event emitted by an operation, in order.
pub fn operation_events(meta: &TransactionMeta) -> Vec<(u32, u32, &ContractEvent)> {
    let mut found = Vec::new();
    match meta {
        TransactionMeta::V3(v3) => {
            if let Some(soroban) = &v3.soroban_meta {
                for (event_index, event) in soroban.events.iter().enumerate() {
                    found.push((0, event_index as u32, event));
                }
            }
        }
        TransactionMeta::V4(v4) => {
            for (op_index, operation) in v4.operations.iter().enumerate() {
                for (event_index, event) in operation.events.iter().enumerate() {
                    found.push((op_index as u32, event_index as u32, event));
                }
            }
        }
        // V0, V1 and V2 come from before Soroban: no contract events.
        _ => {}
    }
    found
}

/// Transaction-level events (V4 only): `(stage, event)` in order.
pub fn transaction_events(meta: &TransactionMeta) -> Vec<(TransactionEventStage, &ContractEvent)> {
    match meta {
        TransactionMeta::V4(v4) => v4.events.iter().map(|e| (e.stage, &e.event)).collect(),
        _ => Vec::new(),
    }
}

/// The contract StrKey of an event, if it has one.
fn contract_of(event: &ContractEvent) -> Option<String> {
    event.contract_id.as_ref().map(|id| id.to_string())
}

/// Turn an XDR event into a [`MetaEvent`] with the given position.
fn to_meta_event(
    event: &ContractEvent,
    tx: &RpcTransaction,
    id: String,
    contract_id: String,
) -> Result<MetaEvent, MetaError> {
    let encode_error = |e: stellar_xdr::Error| MetaError {
        tx_hash: tx.tx_hash.clone(),
        reason: e.to_string(),
    };
    let ContractEventBody::V0(body) = &event.body;
    let topic = body
        .topics
        .iter()
        .map(|t| t.to_xdr_base64(Limits::none()))
        .collect::<Result<Vec<String>, _>>()
        .map_err(encode_error)?;
    let value = body
        .data
        .to_xdr_base64(Limits::none())
        .map_err(encode_error)?;
    Ok(MetaEvent {
        ledger: tx.ledger,
        tx_hash: tx.tx_hash.clone(),
        id,
        contract_id,
        topic,
        value,
    })
}

/// Should this event be reported? Only `contract`-type events (what
/// `getEvents` returns for our filter) emitted by the contract we audit.
fn wanted(event: &ContractEvent, contract_id: &str) -> Option<String> {
    if event.type_ != ContractEventType::Contract {
        return None;
    }
    contract_of(event).filter(|c| c == contract_id)
}

/// All contract events emitted by `contract_id` in the given transactions.
///
/// `transactions` must hold *every* transaction of each ledger, in
/// application order (as `getTransactions` returns them): two of the id
/// rules count events across the whole ledger, so skipping a transaction
/// would shift the ids of later ones.
pub fn extract_contract_events(
    transactions: &[RpcTransaction],
    contract_id: &str,
) -> Result<Vec<MetaEvent>, MetaError> {
    let mut found = Vec::new();
    let mut current_ledger: Option<u32> = None;
    // Ledger-wide counters for the BeforeAllTxs and AfterAllTxs stages.
    let mut before_all_count = 0;
    let mut after_all_count = 0;

    for tx in transactions {
        if current_ledger != Some(tx.ledger) {
            current_ledger = Some(tx.ledger);
            before_all_count = 0;
            after_all_count = 0;
        }
        let meta = decode_meta(&tx.tx_hash, &tx.result_meta_xdr)?;

        // Transaction-level events first, the same order the RPC uses.
        // Counters advance for every event, wanted or not, like the RPC's.
        let mut after_tx_count = 0;
        for (stage, event) in transaction_events(&meta) {
            let id = match stage {
                TransactionEventStage::BeforeAllTxs => {
                    before_all_count += 1;
                    event_id(tx.ledger, 0, 0, before_all_count - 1)
                }
                TransactionEventStage::AfterTx => {
                    after_tx_count += 1;
                    event_id(
                        tx.ledger,
                        tx.application_order,
                        TOID_OP_MAX,
                        after_tx_count - 1,
                    )
                }
                TransactionEventStage::AfterAllTxs => {
                    after_all_count += 1;
                    event_id(tx.ledger, TOID_TX_MAX, 0, after_all_count - 1)
                }
            };
            if let Some(contract) = wanted(event, contract_id) {
                found.push(to_meta_event(event, tx, id, contract)?);
            }
        }

        for (op_index, event_index, event) in operation_events(&meta) {
            if let Some(contract) = wanted(event, contract_id) {
                let id = event_id(tx.ledger, tx.application_order, op_index, event_index);
                found.push(to_meta_event(event, tx, id, contract)?);
            }
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rpc::{parse_response, EventsPage, TransactionsPage};

    const CONTRACT: &str = "CB4AKMZANAGL7VLHPWMEAUC6YYAXJPROMLBHKJNOEAMHUEYRLR2DYKAG";
    const XLM_SAC: &str = "CDLZFC3SYJYDZT7K67VZ75HPJVIEUVNIXF47ZG2FB2RMQQVU2HHGCYSC";
    const LEDGER: u32 = 6074309;

    fn fixture(name: &str) -> String {
        let path = format!("{}/fixtures/rpc/{name}", env!("CARGO_MANIFEST_DIR"));
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {path}: {e}"))
    }

    /// Every recorded transaction of ledger 6074309, in application order.
    fn ledger_transactions() -> Vec<RpcTransaction> {
        let mut all = Vec::new();
        for page in 1..=3 {
            let name = format!("get_transactions_page_{page}.json");
            let page: TransactionsPage = parse_response(&fixture(&name)).unwrap();
            all.extend(page.transactions.into_iter().filter(|t| t.ledger == LEDGER));
        }
        all
    }

    /// The events `getEvents` returned for `contract` in ledger 6074309.
    fn rpc_events(files: &[&str]) -> Vec<(String, String, Vec<String>, String)> {
        let mut all = Vec::new();
        for name in files {
            let page: EventsPage = parse_response(&fixture(name)).unwrap();
            for e in page.events.into_iter().filter(|e| e.ledger == LEDGER) {
                all.push((e.id, e.tx_hash, e.topic, e.value));
            }
        }
        all.sort();
        all
    }

    fn as_tuples(events: Vec<MetaEvent>) -> Vec<(String, String, Vec<String>, String)> {
        let mut all: Vec<_> = events
            .into_iter()
            .map(|e| (e.id, e.tx_hash, e.topic, e.value))
            .collect();
        all.sort();
        all
    }

    #[test]
    fn event_id_matches_rpc_format() {
        // Real ids from the recorded getEvents responses.
        assert_eq!(event_id(LEDGER, 10, 0, 0), "0026088958500839424-0000000000");
        assert_eq!(event_id(LEDGER, 0, 0, 2), "0026088958500798464-0000000002");
        assert_eq!(
            event_id(LEDGER, TOID_TX_MAX, 0, 19),
            "0026088962795761664-0000000019"
        );
    }

    #[test]
    fn decodes_real_metadata_as_v4() {
        let tx = &ledger_transactions()[0];
        let meta = decode_meta(&tx.tx_hash, &tx.result_meta_xdr).unwrap();
        assert!(matches!(meta, TransactionMeta::V4(_)));
    }

    #[test]
    fn bad_metadata_is_an_error_naming_the_transaction() {
        let error = decode_meta("abc123", "not base64 xdr").unwrap_err();
        assert_eq!(error.tx_hash, "abc123");
    }

    #[test]
    fn older_metadata_versions_have_no_events() {
        let meta = TransactionMeta::V0(Default::default());
        assert!(operation_events(&meta).is_empty());
        assert!(transaction_events(&meta).is_empty());
    }

    #[test]
    fn operation_events_of_real_metadata() {
        // Transaction 10 of the ledger called our contract once.
        let tx = ledger_transactions()
            .into_iter()
            .find(|t| t.application_order == 10)
            .unwrap();
        let meta = decode_meta(&tx.tx_hash, &tx.result_meta_xdr).unwrap();
        let events = operation_events(&meta);
        assert!(events
            .iter()
            .any(|(op, _, e)| *op == 0 && contract_of(e).as_deref() == Some(CONTRACT)));
    }

    #[test]
    fn transaction_events_of_real_metadata_include_the_fee() {
        let tx = &ledger_transactions()[0];
        let meta = decode_meta(&tx.tx_hash, &tx.result_meta_xdr).unwrap();
        let events = transaction_events(&meta);
        assert!(events
            .iter()
            .any(|(stage, e)| *stage == TransactionEventStage::BeforeAllTxs
                && contract_of(e).as_deref() == Some(XLM_SAC)));
    }

    #[test]
    fn meta_matches_rpc_for_a_contract_with_operation_events() {
        let from_meta = extract_contract_events(&ledger_transactions(), CONTRACT).unwrap();
        let from_rpc = rpc_events(&["get_events_page_1.json", "get_events_page_2.json"]);
        assert_eq!(from_rpc.len(), 5);
        assert_eq!(as_tuples(from_meta), from_rpc);
    }

    #[test]
    fn meta_matches_rpc_for_fee_events_at_every_stage() {
        // The XLM token emits BeforeAllTxs, AfterTx and AfterAllTxs events.
        let from_meta = extract_contract_events(&ledger_transactions(), XLM_SAC).unwrap();
        let from_rpc = rpc_events(&["get_events_xlm_sac_one_ledger.json"]);
        assert_eq!(from_rpc.len(), 56);
        assert_eq!(as_tuples(from_meta), from_rpc);
    }

    #[test]
    fn other_contracts_are_ignored() {
        let unknown = "CAS3J7GYLGXMF6TDJBBYYSE3HQ6BBSMLNUQ34T6TZMYMW2EVH34XOWMA";
        assert!(extract_contract_events(&ledger_transactions(), unknown)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn ledger_counters_restart_on_each_ledger() {
        // Same transactions labelled as two different ledgers: the first
        // BeforeAllTxs event of each "ledger" must get index 0.
        let mut transactions = ledger_transactions();
        let mut second = transactions[0].clone();
        second.ledger = LEDGER + 1;
        transactions.truncate(1);
        transactions.push(second);
        let events = extract_contract_events(&transactions, XLM_SAC).unwrap();
        let ids: Vec<&str> = events.iter().map(|e| e.id.as_str()).collect();
        assert!(ids.contains(&event_id(LEDGER, 0, 0, 0).as_str()));
        assert!(ids.contains(&event_id(LEDGER + 1, 0, 0, 0).as_str()));
    }
}
