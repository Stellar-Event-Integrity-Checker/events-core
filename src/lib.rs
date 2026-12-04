//! `events-core` audits Stellar/Soroban contract event completeness.
//!
//! It compares the events returned by Soroban RPC `getEvents` with the events
//! found inside transaction metadata, and reports any differences.
//!
//! Start with [`check`]: it runs a whole audit and returns a [`report::Report`].
//!
//! Modules:
//! - [`meta`]: extracts contract events from transaction metadata XDR.
//! - [`reconcile`]: compares both sources and lists the differences.
//! - [`report`]: the result of a check, rendered as text, JSON or Markdown.
//! - [`rpc`]: talks to a Soroban RPC server (requests, pagination, retries).

pub mod meta;
pub mod reconcile;
pub mod report;
pub mod rpc;

use thiserror::Error;

use crate::meta::MetaError;
use crate::report::{Report, Summary};
use crate::rpc::{RpcClient, RpcError};

/// Anything that can stop a check from finishing.
#[derive(Debug, Error, PartialEq)]
pub enum CheckError {
    /// Talking to the RPC failed (network, retention, bad response...).
    #[error(transparent)]
    Rpc(#[from] RpcError),
    /// A transaction's metadata could not be decoded.
    #[error(transparent)]
    Meta(#[from] MetaError),
}

/// Audit the events of `contract_id` in ledgers `from..=to` (inclusive).
///
/// 1. fetch the events from `getEvents`;
/// 2. fetch every transaction of those ledgers and pull the contract's
///    events out of their metadata;
/// 3. compare the two lists and build a [`Report`].
///
/// This is the main entry point of the library: the CLI and the HTTP API
/// both call it.
pub async fn check(
    client: &RpcClient,
    contract_id: &str,
    from: u32,
    to: u32,
) -> Result<Report, CheckError> {
    let rpc_events = client.fetch_events(contract_id, from, to).await?;
    let transactions = client.fetch_transactions(from, to).await?;
    let meta_events = meta::extract_contract_events(&transactions, contract_id)?;
    let findings = reconcile::reconcile(&rpc_events, &meta_events);
    Ok(Report {
        contract_id: contract_id.to_string(),
        rpc_url: client.url().to_string(),
        from_ledger: from,
        to_ledger: to,
        transactions_scanned: transactions.len(),
        rpc_events: rpc_events.len(),
        meta_events: meta_events.len(),
        summary: Summary::from_findings(&findings),
        findings,
    })
}
