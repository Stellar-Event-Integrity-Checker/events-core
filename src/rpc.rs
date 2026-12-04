//! Client for a Soroban (Stellar) RPC server.
//!
//! It speaks JSON-RPC 2.0 over HTTP and covers the three methods this tool
//! needs: `getHealth`, `getEvents` and `getTransactions`. Field names follow
//! the official Stellar RPC OpenRPC spec (stellar/stellar-docs, `openrpc/`).
//!
//! On top of single requests it adds:
//! - a retention check: RPC servers only keep recent ledgers, so we check the
//!   range first and return a clear error instead of a confusing failure;
//! - pagination: both list methods return pages plus a `cursor` for the next;
//! - retries with exponential backoff for network errors and busy servers.

use thiserror::Error;

/// Everything that can go wrong while talking to the RPC.
#[derive(Debug, Error, PartialEq)]
pub enum RpcError {
    /// Could not reach the server, or the connection broke / timed out.
    #[error("network error talking to the RPC: {0}")]
    Network(String),

    /// The server answered with a non-2xx HTTP status.
    #[error("the RPC answered with HTTP status {0}")]
    HttpStatus(u16),

    /// The server answered with a JSON-RPC `error` object.
    #[error("the RPC returned error {code}: {message}")]
    JsonRpc { code: i64, message: String },

    /// The requested range is not inside the ledgers this server keeps.
    #[error(
        "ledgers {from}..={to} are outside this RPC's history (it keeps ledgers {oldest}..={latest}). \
         RPC servers only keep recent history: pick a newer range or use an RPC with longer retention."
    )]
    OutOfRetention {
        from: u32,
        to: u32,
        oldest: u32,
        latest: u32,
    },

    /// The server itself rejected the range as outside its history. This can
    /// happen mid-run, because the oldest kept ledger moves forward over time.
    #[error("the RPC no longer has part of this range in its history: {0}")]
    RetentionRejected(String),

    /// The range given by the caller makes no sense (e.g. `from > to`).
    #[error("invalid ledger range: {0}")]
    InvalidRange(String),

    /// The server answered, but not with something we understand.
    #[error("unexpected response from the RPC: {0}")]
    InvalidResponse(String),
}

impl RpcError {
    /// Is it worth trying the same request again?
    ///
    /// Yes for network problems, "too many requests" (429) and server errors
    /// (5xx): these are usually temporary. No for everything else: sending the
    /// same bad request again would give the same answer.
    pub fn is_retryable(&self) -> bool {
        match self {
            RpcError::Network(_) => true,
            RpcError::HttpStatus(status) => *status == 429 || *status >= 500,
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_temporary_errors_are_retryable() {
        assert!(RpcError::Network("reset".into()).is_retryable());
        assert!(RpcError::HttpStatus(503).is_retryable());
        assert!(RpcError::HttpStatus(429).is_retryable());
        assert!(!RpcError::HttpStatus(404).is_retryable());
        assert!(!RpcError::RetentionRejected("x".into()).is_retryable());
        assert!(!RpcError::JsonRpc {
            code: -32602,
            message: "x".into()
        }
        .is_retryable());
    }
}
