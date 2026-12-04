//! Tests of the `events-core` binary against a fake RPC that replays real
//! testnet responses for ledger 6074309.

use std::process::{Command, Output};

use serde_json::json;
use wiremock::matchers::{body_partial_json, method};
use wiremock::{Mock, MockServer, ResponseTemplate};

const BINARY: &str = env!("CARGO_BIN_EXE_events-core");
const XLM_SAC: &str = "CDLZFC3SYJYDZT7K67VZ75HPJVIEUVNIXF47ZG2FB2RMQQVU2HHGCYSC";

fn fixture(name: &str) -> String {
    let path = format!("{}/fixtures/rpc/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {path}: {e}"))
}

/// Serve `file` to every request whose body contains `matcher`.
async fn serve(server: &MockServer, matcher: serde_json::Value, file: &str) {
    Mock::given(method("POST"))
        .and(body_partial_json(matcher))
        .respond_with(ResponseTemplate::new(200).set_body_raw(fixture(file), "application/json"))
        .mount(server)
        .await;
}

/// A fake RPC with the real recorded answers. Matching ignores page sizes,
/// because the binary uses its default limits.
async fn fake_rpc() -> MockServer {
    let server = MockServer::start().await;
    serve(&server, json!({ "method": "getHealth" }), "get_health.json").await;
    serve(
        &server,
        json!({ "method": "getEvents" }),
        "get_events_xlm_sac_one_ledger.json",
    )
    .await;
    serve(
        &server,
        json!({ "method": "getTransactions", "params": { "startLedger": 6074309 } }),
        "get_transactions_page_1.json",
    )
    .await;
    serve(
        &server,
        json!({ "params": { "pagination": { "cursor": "26088958500839425" } } }),
        "get_transactions_page_2.json",
    )
    .await;
    serve(
        &server,
        json!({ "params": { "pagination": { "cursor": "26088958500880385" } } }),
        "get_transactions_page_3.json",
    )
    .await;
    server
}

/// Run the binary with `args` (blocking; the fake server runs on other threads).
fn run(args: &[&str]) -> Output {
    Command::new(BINARY).args(args).output().unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn clean_check_prints_ok_and_exits_0() {
    let server = fake_rpc().await;
    let url = server.uri();
    let output = run(&[
        "check",
        "--rpc",
        &url,
        "--contract",
        XLM_SAC,
        "--from",
        "6074309",
        "--to",
        "6074309",
    ]);

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(
        output.status.code(),
        Some(0),
        "{stdout}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(stdout.contains("29 transactions, 56 events from getEvents, 56 events from metadata"));
    assert!(stdout.contains("OK: getEvents and transaction metadata agree."));
}

#[tokio::test(flavor = "multi_thread")]
async fn out_of_retention_range_exits_1_with_a_clear_error() {
    let server = fake_rpc().await;
    let url = server.uri();
    let output = run(&[
        "check",
        "--rpc",
        &url,
        "--contract",
        XLM_SAC,
        "--from",
        "10",
        "--to",
        "20",
    ]);

    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("outside this RPC's history"), "{stderr}");
}

#[tokio::test(flavor = "multi_thread")]
async fn writes_markdown_and_json_reports() {
    let server = fake_rpc().await;
    let url = server.uri();
    let dir = std::env::temp_dir().join(format!("events-core-cli-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();

    for (format, name) in [("md", "report.md"), ("json", "report.json")] {
        let path = dir.join(name);
        let path_text = path.to_str().unwrap();
        let output = run(&[
            "check",
            "--rpc",
            &url,
            "--contract",
            XLM_SAC,
            "--from",
            "6074309",
            "--to",
            "6074309",
            "--format",
            format,
            "--output",
            path_text,
        ]);
        assert_eq!(output.status.code(), Some(0));
        assert!(String::from_utf8_lossy(&output.stdout)
            .contains(&format!("report written to {path_text}")));
        let written = std::fs::read_to_string(&path).unwrap();
        if format == "md" {
            assert!(written.starts_with("# Event completeness report"));
        } else {
            let json: serde_json::Value = serde_json::from_str(&written).unwrap();
            assert_eq!(json["rpc_events"], 56);
        }
    }
    std::fs::remove_dir_all(&dir).unwrap();
}
