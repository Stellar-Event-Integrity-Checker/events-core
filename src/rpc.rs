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

use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use thiserror::Error;

/// Page size for `getEvents`. The RPC allows 1 to 10000 (default 100).
pub const DEFAULT_EVENTS_PAGE_LIMIT: u32 = 1000;

/// Page size for `getTransactions`. The RPC allows 1 to 200 (default 50).
pub const DEFAULT_TRANSACTIONS_PAGE_LIMIT: u32 = 200;

/// How long one HTTP request may take before we give up on it.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// JSON-RPC error code the Stellar RPC uses for "invalid request",
/// which includes "your ledger range is outside my history".
const INVALID_REQUEST_CODE: i64 = -32600;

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

/// Result of `getHealth`: which ledgers the server currently keeps.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthInfo {
    pub status: String,
    pub latest_ledger: u32,
    pub oldest_ledger: u32,
    pub ledger_retention_window: u32,
}

/// One event as returned by `getEvents` (the `Event` schema in the spec).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RpcEvent {
    /// "contract" or "system". `type` is a Rust keyword, hence the rename.
    #[serde(rename = "type")]
    pub event_type: String,
    pub ledger: u32,
    pub ledger_closed_at: String,
    pub contract_id: String,
    /// Unique id: 19-digit TOID, a hyphen, then a 10-digit event index.
    pub id: String,
    /// Optional because older RPC versions did not send it.
    pub transaction_index: Option<u32>,
    /// Optional because older RPC versions did not send it.
    pub operation_index: Option<u32>,
    /// Topics, each a base64-encoded XDR `ScVal`.
    pub topic: Vec<String>,
    /// Event data, a base64-encoded XDR `ScVal`.
    pub value: String,
    pub tx_hash: String,
}

/// One page of `getEvents` results.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventsPage {
    pub events: Vec<RpcEvent>,
    pub cursor: String,
    pub latest_ledger: u32,
    pub oldest_ledger: u32,
}

/// One transaction as returned by `getTransactions`. Only the fields this
/// tool uses are kept; serde ignores the rest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RpcTransaction {
    /// "SUCCESS" or "FAILED".
    pub status: String,
    pub tx_hash: String,
    /// 1-based position of the transaction inside its ledger.
    pub application_order: u32,
    pub ledger: u32,
    /// Base64-encoded XDR `TransactionMeta`; decoded later in `meta.rs`.
    pub result_meta_xdr: String,
}

/// One page of `getTransactions` results.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransactionsPage {
    pub transactions: Vec<RpcTransaction>,
    pub cursor: String,
    pub latest_ledger: u32,
    pub oldest_ledger: u32,
}

/// How often, and how patiently, to retry a failed request.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RetryPolicy {
    /// Total tries, including the first one. 1 means "never retry".
    pub max_attempts: u32,
    /// Wait before the first retry; it doubles before each following retry.
    pub base_delay: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        RetryPolicy {
            max_attempts: 4,
            base_delay: Duration::from_millis(500),
        }
    }
}

/// How long to wait before retry number `retry_number` (1 = first retry).
///
/// Exponential backoff: base, 2×base, 4×base, ... The exponent is capped at
/// 10 so a large retry count cannot overflow.
pub fn backoff_delay(policy: &RetryPolicy, retry_number: u32) -> Duration {
    let exponent = retry_number.saturating_sub(1).min(10);
    let factor = 2u32.pow(exponent);
    policy.base_delay.saturating_mul(factor)
}

/// Check that `from..=to` is a sensible range that the server still keeps.
///
/// `to` is inclusive everywhere in this crate.
pub fn check_range(from: u32, to: u32, health: &HealthInfo) -> Result<(), RpcError> {
    if from == 0 {
        return Err(RpcError::InvalidRange(
            "ledger numbers start at 1".to_string(),
        ));
    }
    if from > to {
        return Err(RpcError::InvalidRange(format!(
            "from ({from}) is greater than to ({to})"
        )));
    }
    if from < health.oldest_ledger || to > health.latest_ledger {
        return Err(RpcError::OutOfRetention {
            from,
            to,
            oldest: health.oldest_ledger,
            latest: health.latest_ledger,
        });
    }
    Ok(())
}

/// Read the ledger number out of a pagination cursor.
///
/// Both cursor styles start with a TOID (SEP-35 "total order id"):
/// - `getEvents`:       "0026088958500859904-0000000000" (TOID, '-', event index)
/// - `getTransactions`: "26088958500839425"              (TOID only)
///
/// A TOID packs the ledger number into its top 32 bits, so shifting right by
/// 32 gives the ledger back.
pub fn cursor_ledger(cursor: &str) -> Result<u32, RpcError> {
    let toid_text = cursor.split('-').next().unwrap_or_default();
    let toid: u64 = toid_text
        .parse()
        .map_err(|_| RpcError::InvalidResponse(format!("cannot read cursor '{cursor}'")))?;
    let ledger = toid >> 32;
    u32::try_from(ledger)
        .map_err(|_| RpcError::InvalidResponse(format!("cursor '{cursor}' has no valid ledger")))
}

/// Does this cursor mean "scanned to the very end of its ledger"?
///
/// When a `getEvents` page is not full, the RPC returns a special cursor
/// whose TOID has the largest possible transaction (20 bits) and operation
/// (12 bits) parts, e.g. "0026088962795765759-4294967295". No real event has
/// that position, so it can only mean the whole ledger was scanned.
pub fn cursor_ends_ledger(cursor: &str) -> bool {
    let toid_text = cursor.split('-').next().unwrap_or_default();
    match toid_text.parse::<u64>() {
        Ok(toid) => (toid >> 12) & 0xF_FFFF == 0xF_FFFF && toid & 0xFFF == 0xFFF,
        Err(_) => false,
    }
}

/// Decide whether a page was the last one we need.
///
/// - `page_ledgers`: the ledger of every item on the page.
/// - `cursor`: the cursor the server returned with this page.
/// - `previous_cursor`: the cursor we sent to get this page (`None` on the first page).
/// - `to`: last ledger we care about (inclusive).
///
/// The server's cursor marks how far it has scanned. The server also stops
/// scanning after a fixed number of ledgers per request, so an empty page
/// does not by itself mean "finished".
pub fn is_last_page(
    page_ledgers: &[u32],
    cursor: &str,
    previous_cursor: Option<&str>,
    to: u32,
) -> Result<bool, RpcError> {
    // We already see items past the range: everything inside it is fetched.
    if page_ledgers.iter().any(|ledger| *ledger > to) {
        return Ok(true);
    }
    // The cursor did not move: the server has nothing newer (we are at the tip).
    if previous_cursor == Some(cursor) {
        return Ok(true);
    }
    let scanned_up_to = cursor_ledger(cursor)?;
    // The server has scanned past our last ledger.
    if scanned_up_to > to {
        return Ok(true);
    }
    // The scan reached the very end of our last ledger.
    if scanned_up_to >= to && cursor_ends_ledger(cursor) {
        return Ok(true);
    }
    // Empty page and the scan reached our last ledger: nothing left in range.
    if page_ledgers.is_empty() && scanned_up_to >= to {
        return Ok(true);
    }
    // Otherwise there may be more items in range (even in ledger `to` itself).
    Ok(false)
}

/// Build the `params` object for one `getEvents` request.
///
/// The first page uses a ledger range; later pages use only the cursor (the
/// RPC rejects requests that set both). `endLedger` is exclusive in the RPC,
/// so we send `to + 1` to include ledger `to`.
pub fn events_params(
    contract_id: &str,
    from: u32,
    to: u32,
    cursor: Option<&str>,
    limit: u32,
) -> Value {
    let filters = json!([{ "type": "contract", "contractIds": [contract_id] }]);
    match cursor {
        None => json!({
            "startLedger": from,
            "endLedger": to.saturating_add(1),
            "filters": filters,
            "pagination": { "limit": limit },
        }),
        Some(cursor) => json!({
            "filters": filters,
            "pagination": { "cursor": cursor, "limit": limit },
        }),
    }
}

/// Build the `params` object for one `getTransactions` request.
///
/// `getTransactions` has no end ledger parameter: it keeps going until the
/// page is full, so the caller stops paging itself (see [`is_last_page`]).
pub fn transactions_params(from: u32, cursor: Option<&str>, limit: u32) -> Value {
    match cursor {
        None => json!({
            "startLedger": from,
            "pagination": { "limit": limit },
        }),
        Some(cursor) => json!({
            "pagination": { "cursor": cursor, "limit": limit },
        }),
    }
}

/// The JSON-RPC response envelope: exactly one of `result` / `error` is set.
#[derive(Deserialize)]
struct Envelope {
    result: Option<Value>,
    error: Option<ErrorBody>,
}

#[derive(Deserialize)]
struct ErrorBody {
    code: i64,
    message: String,
}

/// Turn a JSON-RPC error object into an [`RpcError`].
///
/// Retention problems get their own variant so users see a clear message.
/// The RPC reports them with code -32600 and messages such as
/// "startLedger must be within the ledger range: 5953557 - 6074516" or
/// "start ledger (10) must be between the oldest ledger: ... and the latest ledger: ...".
fn classify_error(code: i64, message: String) -> RpcError {
    let is_range_message =
        message.contains("ledger range") || message.contains("must be between the oldest ledger");
    if code == INVALID_REQUEST_CODE && is_range_message {
        RpcError::RetentionRejected(message)
    } else {
        RpcError::JsonRpc { code, message }
    }
}

/// Parse the body of a JSON-RPC response into the expected result type `T`.
pub fn parse_response<T: DeserializeOwned>(body: &str) -> Result<T, RpcError> {
    let envelope: Envelope = serde_json::from_str(body)
        .map_err(|e| RpcError::InvalidResponse(format!("not a JSON-RPC response: {e}")))?;
    if let Some(error) = envelope.error {
        return Err(classify_error(error.code, error.message));
    }
    let result = envelope
        .result
        .ok_or_else(|| RpcError::InvalidResponse("response has no result".to_string()))?;
    serde_json::from_value(result)
        .map_err(|e| RpcError::InvalidResponse(format!("result has an unexpected shape: {e}")))
}

/// A connection to one Soroban RPC server.
#[derive(Debug, Clone)]
pub struct RpcClient {
    url: String,
    http: reqwest::Client,
    retry: RetryPolicy,
    events_page_limit: u32,
    transactions_page_limit: u32,
}

impl RpcClient {
    /// Create a client for the RPC at `url` with default settings.
    pub fn new(url: &str) -> Result<Self, RpcError> {
        let http = reqwest::Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .build()
            .map_err(|e| RpcError::Network(e.to_string()))?;
        Ok(RpcClient {
            url: url.to_string(),
            http,
            retry: RetryPolicy::default(),
            events_page_limit: DEFAULT_EVENTS_PAGE_LIMIT,
            transactions_page_limit: DEFAULT_TRANSACTIONS_PAGE_LIMIT,
        })
    }

    /// The URL of the RPC server this client talks to.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Use a different retry policy (tests use tiny delays).
    pub fn with_retry_policy(mut self, retry: RetryPolicy) -> Self {
        self.retry = retry;
        self
    }

    /// Send one JSON-RPC request, once, and parse the answer.
    async fn call_once<T: DeserializeOwned>(
        &self,
        method: &str,
        params: Option<&Value>,
    ) -> Result<T, RpcError> {
        let mut body = json!({ "jsonrpc": "2.0", "id": 1, "method": method });
        if let Some(params) = params {
            body["params"] = params.clone();
        }
        let response = self
            .http
            .post(&self.url)
            .json(&body)
            .send()
            .await
            .map_err(|e| RpcError::Network(e.to_string()))?;
        let status = response.status();
        if !status.is_success() {
            return Err(RpcError::HttpStatus(status.as_u16()));
        }
        let text = response
            .text()
            .await
            .map_err(|e| RpcError::Network(e.to_string()))?;
        parse_response(&text)
    }

    /// Send a JSON-RPC request, retrying temporary failures with backoff.
    async fn call<T: DeserializeOwned>(
        &self,
        method: &str,
        params: Option<&Value>,
    ) -> Result<T, RpcError> {
        let mut attempt = 1;
        loop {
            match self.call_once(method, params).await {
                Ok(result) => return Ok(result),
                Err(error) if error.is_retryable() && attempt < self.retry.max_attempts => {
                    tokio::time::sleep(backoff_delay(&self.retry, attempt)).await;
                    attempt += 1;
                }
                Err(error) => return Err(error),
            }
        }
    }

    /// `getHealth`: which ledgers does the server currently keep?
    pub async fn get_health(&self) -> Result<HealthInfo, RpcError> {
        self.call("getHealth", None).await
    }

    /// Fetch the health info and check that `from..=to` can be served.
    pub async fn ensure_range_available(&self, from: u32, to: u32) -> Result<(), RpcError> {
        let health = self.get_health().await?;
        check_range(from, to, &health)
    }

    /// Use a different page size for `getEvents` (1 to 10000).
    pub fn with_events_page_limit(mut self, limit: u32) -> Self {
        self.events_page_limit = limit;
        self
    }

    /// All events emitted by `contract_id` in ledgers `from..=to`, in RPC order.
    ///
    /// Checks retention first, then follows the cursor page by page.
    pub async fn fetch_events(
        &self,
        contract_id: &str,
        from: u32,
        to: u32,
    ) -> Result<Vec<RpcEvent>, RpcError> {
        self.ensure_range_available(from, to).await?;
        let mut all_events = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let params = events_params(
                contract_id,
                from,
                to,
                cursor.as_deref(),
                self.events_page_limit,
            );
            let page: EventsPage = self.call("getEvents", Some(&params)).await?;
            let ledgers: Vec<u32> = page.events.iter().map(|e| e.ledger).collect();
            let finished = is_last_page(&ledgers, &page.cursor, cursor.as_deref(), to)?;
            // Later pages can run past `to`; keep only what is in range.
            let in_range = page
                .events
                .into_iter()
                .filter(|e| e.ledger >= from && e.ledger <= to);
            all_events.extend(in_range);
            if finished {
                return Ok(all_events);
            }
            cursor = Some(page.cursor);
        }
    }

    /// Use a different page size for `getTransactions` (1 to 200).
    pub fn with_transactions_page_limit(mut self, limit: u32) -> Self {
        self.transactions_page_limit = limit;
        self
    }

    /// All transactions in ledgers `from..=to`, in ledger order.
    ///
    /// Checks retention first, then follows the cursor page by page.
    pub async fn fetch_transactions(
        &self,
        from: u32,
        to: u32,
    ) -> Result<Vec<RpcTransaction>, RpcError> {
        self.ensure_range_available(from, to).await?;
        let mut all_transactions = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let params = transactions_params(from, cursor.as_deref(), self.transactions_page_limit);
            let page: TransactionsPage = self.call("getTransactions", Some(&params)).await?;
            let ledgers: Vec<u32> = page.transactions.iter().map(|t| t.ledger).collect();
            let finished = is_last_page(&ledgers, &page.cursor, cursor.as_deref(), to)?;
            // The last page usually runs past `to`; keep only what is in range.
            let in_range = page
                .transactions
                .into_iter()
                .filter(|t| t.ledger >= from && t.ledger <= to);
            all_transactions.extend(in_range);
            if finished {
                return Ok(all_transactions);
            }
            cursor = Some(page.cursor);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Read a recorded testnet file from `fixtures/rpc/`.
    fn fixture(name: &str) -> String {
        let path = format!("{}/fixtures/rpc/{name}", env!("CARGO_MANIFEST_DIR"));
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {path}: {e}"))
    }

    /// The `params` of a recorded request, to compare with what we build.
    fn recorded_params(name: &str) -> Value {
        let request: Value = serde_json::from_str(&fixture(name)).unwrap();
        request["params"].clone()
    }

    fn health(oldest: u32, latest: u32) -> HealthInfo {
        HealthInfo {
            status: "healthy".to_string(),
            latest_ledger: latest,
            oldest_ledger: oldest,
            ledger_retention_window: 120960,
        }
    }

    const CONTRACT: &str = "CB4AKMZANAGL7VLHPWMEAUC6YYAXJPROMLBHKJNOEAMHUEYRLR2DYKAG";

    #[test]
    fn cursor_ledger_reads_event_cursor() {
        // Real getEvents id from ledger 6074309.
        assert_eq!(
            cursor_ledger("0026088958500839424-0000000000").unwrap(),
            6074309
        );
    }

    #[test]
    fn cursor_ledger_reads_transaction_cursor() {
        // Real getTransactions cursor from ledger 6074309.
        assert_eq!(cursor_ledger("26088958500839425").unwrap(), 6074309);
    }

    #[test]
    fn cursor_ledger_rejects_garbage() {
        assert!(matches!(
            cursor_ledger("not-a-cursor"),
            Err(RpcError::InvalidResponse(_))
        ));
        assert!(matches!(
            cursor_ledger(""),
            Err(RpcError::InvalidResponse(_))
        ));
    }

    #[test]
    fn events_params_first_page_matches_recorded_request() {
        let built = events_params(CONTRACT, 6074300, 6074390, None, 4);
        assert_eq!(built, recorded_params("get_events_page_1.request.json"));
    }

    #[test]
    fn events_params_cursor_page_matches_recorded_request() {
        let built = events_params(
            CONTRACT,
            6074300,
            6074390,
            Some("0026088958500859904-0000000000"),
            4,
        );
        assert_eq!(built, recorded_params("get_events_page_2.request.json"));
    }

    #[test]
    fn transactions_params_match_recorded_requests() {
        assert_eq!(
            transactions_params(6074309, None, 10),
            recorded_params("get_transactions_page_1.request.json")
        );
        assert_eq!(
            transactions_params(6074309, Some("26088958500839425"), 10),
            recorded_params("get_transactions_page_2.request.json")
        );
    }

    #[test]
    fn last_page_when_items_go_past_range() {
        let cursor = "0026089422357307392-0000000000"; // ledger 6074417
        assert!(is_last_page(&[6074381, 6074417], cursor, Some("x"), 6074390).unwrap());
    }

    #[test]
    fn last_page_when_cursor_does_not_move() {
        let cursor = "26088958500839425"; // ledger 6074309
        assert!(is_last_page(&[], cursor, Some(cursor), 6074400).unwrap());
    }

    #[test]
    fn last_page_when_cursor_passed_range() {
        let cursor = "26088962795769857"; // ledger 6074310
        assert!(is_last_page(&[6074309], cursor, None, 6074309).unwrap());
    }

    #[test]
    fn last_page_when_empty_and_scan_reached_end() {
        let cursor = "0026088958500839424-0000000000"; // ledger 6074309
        assert!(is_last_page(&[], cursor, None, 6074309).unwrap());
    }

    #[test]
    fn not_last_page_when_full_page_ends_inside_range() {
        // Page ends in ledger 6074309 but the range goes to 6074390.
        let cursor = "0026088958500859904-0000000000";
        assert!(!is_last_page(&[6074309, 6074309], cursor, None, 6074390).unwrap());
    }

    #[test]
    fn not_last_page_when_page_ends_on_last_ledger() {
        // More items could still be waiting inside ledger `to` itself.
        let cursor = "0026088958500859904-0000000000"; // ledger 6074309
        assert!(!is_last_page(&[6074309], cursor, None, 6074309).unwrap());
    }

    #[test]
    fn not_last_page_when_empty_but_scan_window_ended_early() {
        // The RPC scans a limited number of ledgers per request.
        let cursor = "0026088958500839424-0000000000"; // ledger 6074309
        assert!(!is_last_page(&[], cursor, None, 6084309).unwrap());
    }

    #[test]
    fn end_of_ledger_cursor_is_recognised() {
        // Real cursor returned with a non-full page for ledger 6074309.
        assert!(cursor_ends_ledger("0026088962795765759-4294967295"));
        // A real event id and a transactions cursor are not end markers.
        assert!(!cursor_ends_ledger("0026088962795761664-0000000019"));
        assert!(!cursor_ends_ledger("26088958500839425"));
        assert!(!cursor_ends_ledger("garbage"));
    }

    #[test]
    fn last_page_when_cursor_marks_end_of_last_ledger() {
        // Non-empty, not-full page: the scan covered all of ledger 6074309.
        let cursor = "0026088962795765759-4294967295";
        assert!(is_last_page(&[6074309], cursor, None, 6074309).unwrap());
        // ...but not if the range continues past that ledger.
        assert!(!is_last_page(&[6074309], cursor, None, 6074310).unwrap());
    }

    #[test]
    fn backoff_doubles_each_retry() {
        let policy = RetryPolicy {
            max_attempts: 5,
            base_delay: Duration::from_millis(100),
        };
        assert_eq!(backoff_delay(&policy, 1), Duration::from_millis(100));
        assert_eq!(backoff_delay(&policy, 2), Duration::from_millis(200));
        assert_eq!(backoff_delay(&policy, 3), Duration::from_millis(400));
        // Capped exponent: no overflow for silly retry numbers.
        assert_eq!(backoff_delay(&policy, 1000), Duration::from_millis(102_400));
    }

    #[test]
    fn check_range_accepts_range_inside_history() {
        assert_eq!(check_range(100, 200, &health(50, 300)), Ok(()));
        assert_eq!(check_range(50, 300, &health(50, 300)), Ok(()));
    }

    #[test]
    fn check_range_rejects_too_old_or_too_new() {
        let expected = RpcError::OutOfRetention {
            from: 10,
            to: 200,
            oldest: 50,
            latest: 300,
        };
        assert_eq!(check_range(10, 200, &health(50, 300)), Err(expected));
        assert!(matches!(
            check_range(100, 301, &health(50, 300)),
            Err(RpcError::OutOfRetention { .. })
        ));
    }

    #[test]
    fn check_range_rejects_backwards_or_zero() {
        assert!(matches!(
            check_range(200, 100, &health(50, 300)),
            Err(RpcError::InvalidRange(_))
        ));
        assert!(matches!(
            check_range(0, 100, &health(0, 300)),
            Err(RpcError::InvalidRange(_))
        ));
    }

    #[test]
    fn parses_real_health_response() {
        let health: HealthInfo = parse_response(&fixture("get_health.json")).unwrap();
        assert_eq!(health.status, "healthy");
        assert_eq!(health.oldest_ledger, 5953557);
        assert_eq!(health.latest_ledger, 6074516);
        assert_eq!(health.ledger_retention_window, 120960);
    }

    #[test]
    fn parses_real_events_page() {
        let page: EventsPage = parse_response(&fixture("get_events_page_1.json")).unwrap();
        assert_eq!(page.events.len(), 4);
        assert_eq!(page.cursor, "0026088958500859904-0000000000");
        let first = &page.events[0];
        assert_eq!(first.event_type, "contract");
        assert_eq!(first.ledger, 6074309);
        assert_eq!(first.contract_id, CONTRACT);
        assert_eq!(first.id, "0026088958500839424-0000000000");
        assert_eq!(first.operation_index, Some(0));
        assert_eq!(first.tx_hash.len(), 64);
        assert!(!first.topic.is_empty());
    }

    #[test]
    fn parses_real_transactions_page() {
        let page: TransactionsPage =
            parse_response(&fixture("get_transactions_page_1.json")).unwrap();
        assert_eq!(page.transactions.len(), 10);
        assert_eq!(page.cursor, "26088958500839425");
        let first = &page.transactions[0];
        assert_eq!(first.ledger, 6074309);
        assert_eq!(first.application_order, 1);
        assert_eq!(first.tx_hash.len(), 64);
        assert!(!first.result_meta_xdr.is_empty());
    }

    #[test]
    fn real_retention_errors_are_recognised() {
        // Both wordings the testnet RPC actually uses.
        for name in [
            "get_events_out_of_retention.json",
            "get_transactions_out_of_retention.json",
        ] {
            let result: Result<Value, RpcError> = parse_response(&fixture(name));
            assert!(
                matches!(result, Err(RpcError::RetentionRejected(_))),
                "{name}: {result:?}"
            );
        }
    }

    #[test]
    fn other_rpc_errors_stay_generic() {
        // Real message the testnet RPC returns for a bad contract id.
        let body = r#"{"jsonrpc":"2.0","id":1,"error":{"code":-32602,"message":"filter 1 invalid: contract ID 1 invalid"}}"#;
        let result: Result<Value, RpcError> = parse_response(body);
        assert_eq!(
            result,
            Err(RpcError::JsonRpc {
                code: -32602,
                message: "filter 1 invalid: contract ID 1 invalid".to_string()
            })
        );
    }

    #[test]
    fn malformed_responses_are_invalid() {
        let not_json: Result<HealthInfo, RpcError> = parse_response("<html>502</html>");
        assert!(matches!(not_json, Err(RpcError::InvalidResponse(_))));
        let no_result: Result<HealthInfo, RpcError> = parse_response(r#"{"jsonrpc":"2.0","id":1}"#);
        assert!(matches!(no_result, Err(RpcError::InvalidResponse(_))));
        let wrong_shape: Result<HealthInfo, RpcError> =
            parse_response(r#"{"jsonrpc":"2.0","id":1,"result":{"status":1}}"#);
        assert!(matches!(wrong_shape, Err(RpcError::InvalidResponse(_))));
    }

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
