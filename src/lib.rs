//! `events-core` audits Stellar/Soroban contract event completeness.
//!
//! It compares the events returned by Soroban RPC `getEvents` with the events
//! found inside transaction metadata, and reports any differences.
//!
//! Modules:
//! - [`meta`]: extracts contract events from transaction metadata XDR.
//! - [`reconcile`]: compares both sources and lists the differences.
//! - [`rpc`]: talks to a Soroban RPC server (requests, pagination, retries).

pub mod meta;
pub mod reconcile;
pub mod rpc;
