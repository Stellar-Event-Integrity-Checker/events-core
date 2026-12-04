//! `events-core` audits Stellar/Soroban contract event completeness.
//!
//! It compares the events returned by Soroban RPC `getEvents` with the events
//! found inside transaction metadata, and reports any differences.
