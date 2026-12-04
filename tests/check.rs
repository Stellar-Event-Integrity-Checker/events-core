//! End-to-end test of `events_core::check` against recorded testnet data.
//!
//! A local fake server replays the real responses for ledger 6074309: the
//! native XLM token's events from `getEvents`, and every transaction of the
//! ledger from `getTransactions`.

use std::time::Duration;

use events_core::reconcile::FindingKind;
use events_core::rpc::{RetryPolicy, RpcClient, RpcError};
use events_core::{check, CheckError};
use serde_json::Value;
use wiremock::matchers::{body_json, body_partial_json, method};
use wiremock::{Mock, MockServer, ResponseTemplate};

const XLM_SAC: &str = "CDLZFC3SYJYDZT7K67VZ75HPJVIEUVNIXF47ZG2FB2RMQQVU2HHGCYSC";
const LEDGER: u32 = 6074309;

fn fixture(name: &str) -> String {
    let path = format!("{}/fixtures/rpc/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {path}: {e}"))
}

/// Answer `<name>.request.json` with `<name>.json`.
async fn replay(server: &MockServer, name: &str) {
    let request: Value = serde_json::from_str(&fixture(&format!("{name}.request.json"))).unwrap();
    Mock::given(method("POST"))
        .and(body_json(request))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(fixture(&format!("{name}.json")), "application/json"),
        )
        .mount(server)
        .await;
}

/// Page sizes match the recorded requests: 10000 events, 10 transactions.
fn client(url: &str) -> RpcClient {
    RpcClient::new(url)
        .unwrap()
        .with_retry_policy(RetryPolicy {
            max_attempts: 1,
            base_delay: Duration::from_millis(1),
        })
        .with_events_page_limit(10000)
        .with_transactions_page_limit(10)
}

async fn recorded_server() -> MockServer {
    let server = MockServer::start().await;
    replay(&server, "get_health").await;
    replay(&server, "get_events_xlm_sac_one_ledger").await;
    for page in 1..=3 {
        replay(&server, &format!("get_transactions_page_{page}")).await;
    }
    server
}

#[tokio::test]
async fn real_ledger_reconciles_cleanly() {
    let server = recorded_server().await;

    let report = check(&client(&server.uri()), XLM_SAC, LEDGER, LEDGER)
        .await
        .unwrap();

    assert_eq!(report.transactions_scanned, 29);
    assert_eq!(report.rpc_events, 56);
    assert_eq!(report.meta_events, 56);
    assert!(report.is_clean(), "{}", report.to_text());
    assert_eq!(report.rpc_url, server.uri());
}

#[tokio::test]
async fn rpc_that_drops_events_is_caught() {
    // Serve a copy of the real getEvents answer with its first event removed,
    // like an RPC affected by a missing-events bug.
    let mut answer: Value =
        serde_json::from_str(&fixture("get_events_xlm_sac_one_ledger.json")).unwrap();
    let dropped = answer["result"]["events"].as_array_mut().unwrap().remove(0);
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(body_partial_json(
            serde_json::json!({ "method": "getEvents" }),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(answer))
        .mount(&server)
        .await;
    replay(&server, "get_health").await;
    for page in 1..=3 {
        replay(&server, &format!("get_transactions_page_{page}")).await;
    }

    let report = check(&client(&server.uri()), XLM_SAC, LEDGER, LEDGER)
        .await
        .unwrap();

    assert_eq!(report.summary.missing_in_rpc, 1);
    assert_eq!(report.findings[0].kind, FindingKind::MissingInRpc);
    assert_eq!(report.findings[0].event_id, dropped["id"].as_str().unwrap());
}

#[tokio::test]
async fn old_range_is_a_clear_error() {
    let server = recorded_server().await;

    let error = check(&client(&server.uri()), XLM_SAC, 10, 20)
        .await
        .unwrap_err();

    assert!(
        matches!(error, CheckError::Rpc(RpcError::OutOfRetention { .. })),
        "{error:?}"
    );
}
