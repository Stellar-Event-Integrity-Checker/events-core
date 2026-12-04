//! Tests for `RpcClient` against a local fake server (wiremock).
//!
//! The fake server replays responses recorded from the real Stellar testnet
//! RPC (see `scripts/record_rpc_fixtures.py`). Each mock only answers if our
//! request body is exactly the recorded request, so these tests also prove we
//! send the same requests that produced the real responses.

use std::time::Duration;

use events_core::rpc::{RetryPolicy, RpcClient, RpcError};
use serde_json::Value;
use wiremock::matchers::{body_json, method};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// Read a recorded testnet file from `fixtures/rpc/`.
fn fixture(name: &str) -> String {
    let path = format!("{}/fixtures/rpc/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {path}: {e}"))
}

/// Make the fake server answer `<name>.request.json` with `<name>.json`,
/// and expect that request exactly `times` times.
async fn replay(server: &MockServer, name: &str, times: u64) {
    let request: Value = serde_json::from_str(&fixture(&format!("{name}.request.json"))).unwrap();
    Mock::given(method("POST"))
        .and(body_json(request))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(fixture(&format!("{name}.json")), "application/json"),
        )
        .expect(times)
        .mount(server)
        .await;
}

/// A client with tiny retry delays so the tests stay fast.
fn client(server_url: &str) -> RpcClient {
    RpcClient::new(server_url)
        .unwrap()
        .with_retry_policy(RetryPolicy {
            max_attempts: 3,
            base_delay: Duration::from_millis(1),
        })
}

#[tokio::test]
async fn ensure_range_available_rejects_old_range() {
    let server = MockServer::start().await;
    replay(&server, "get_health", 1).await;

    let error = client(&server.uri())
        .ensure_range_available(10, 20)
        .await
        .unwrap_err();

    assert!(
        matches!(error, RpcError::OutOfRetention { .. }),
        "{error:?}"
    );
}

#[tokio::test]
async fn retries_server_errors_then_succeeds() {
    let server = MockServer::start().await;
    // First two calls fail with 503, the third gets the real answer.
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(503))
        .up_to_n_times(2)
        .expect(2)
        .mount(&server)
        .await;
    replay(&server, "get_health", 1).await;

    let health = client(&server.uri()).get_health().await.unwrap();

    assert_eq!(health.latest_ledger, 6074516);
}

#[tokio::test]
async fn gives_up_after_max_attempts() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(503))
        .expect(3) // max_attempts in `client()`
        .mount(&server)
        .await;

    let error = client(&server.uri()).get_health().await.unwrap_err();

    assert_eq!(error, RpcError::HttpStatus(503));
}

#[tokio::test]
async fn does_not_retry_client_errors() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(404))
        .expect(1)
        .mount(&server)
        .await;

    let error = client(&server.uri()).get_health().await.unwrap_err();

    assert_eq!(error, RpcError::HttpStatus(404));
}

#[tokio::test]
async fn unreachable_server_is_a_network_error() {
    // Ask the OS for a free port, then close it so nothing listens there.
    // (wiremock keeps its servers alive in a pool, so we cannot use one here.)
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);

    let error = client(&url).get_health().await.unwrap_err();

    assert!(matches!(error, RpcError::Network(_)), "{error:?}");
}
