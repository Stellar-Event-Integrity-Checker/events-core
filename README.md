# events-core

[![CI](https://github.com/Stellar-Event-Integrity-Checker/events-core/actions/workflows/ci.yml/badge.svg)](https://github.com/Stellar-Event-Integrity-Checker/events-core/actions/workflows/ci.yml)

A Rust command-line tool and library that checks whether Stellar RPC
`getEvents` returned **every** event a Soroban contract emitted.

## Why

Indexers, wallets and dashboards build their view of a contract from its
events. If the event feed silently misses some, everything downstream is
wrong and nobody notices.

This has happened. In late 2025 a bug in the Protocol 23 state archival code
caused some events to be left out of the network's ledger metadata between
Protocol 23 (ledger 58762517) and Protocol 24 (ledger 59501299). See SDF's
[state archival post-mortem](https://stellar.org/blog/foundation-news/state-archival-issue-post-mortem)
and [Reconciling Stellar Events](https://stellar.org/blog/developers/reconciling-stellar-events).

`events-core` compares two independent sources for the same contract and
ledger range:

| Source | How we get it |
|---|---|
| A. Event feed | RPC `getEvents`, filtered by contract ID and ledger range |
| B. Transaction metadata | RPC `getTransactions` for the same ledgers; each `resultMetaXdr` is decoded with the [`stellar-xdr`](https://crates.io/crates/stellar-xdr) crate and the contract's events are pulled out |

Each event is identified by **(ledger, transaction hash, event id)**, where
the event id is the RPC's `<TOID>-<event index>`. `src/meta.rs` computes the
same id for events found in metadata, following the RPC's own rules, so the
two lists can be compared exactly.

## How it integrates with Stellar

`events-core` is the engine of the
[Stellar Event Integrity Checker](https://github.com/Stellar-Event-Integrity-Checker).
It talks to the Stellar network only through
[Stellar RPC](https://developers.stellar.org/docs/data/apis/rpc), read-only:
it holds no keys, signs nothing and deploys no contracts.

```mermaid
flowchart LR
  user([User in a browser]) --> web["events-web<br/>static page"]
  dev([Developer / CI]) --> cli["events-core CLI"]
  web -- "POST /v1/check<br/>GET /v1/health" --> api["events-api<br/>Rust / Axum"]
  web -- "getLatestLedger" --> rpc[("Stellar RPC<br/>testnet / mainnet")]
  web -. "ledger and tx links" .-> expert["StellarExpert explorer"]
  api -- "events_core::check()" --> core["events-core library"]
  cli --> core
  core -- "getHealth<br/>getEvents<br/>getTransactions" --> rpc
  rpc --- net[["Stellar network<br/>ledgers + transaction metadata"]]
```

| Repository | Role |
|---|---|
| **events-core** (this repo) | Fetches and decodes Stellar data, compares the two sources |
| [events-api-docs](https://github.com/Stellar-Event-Integrity-Checker/events-api-docs) | HTTP API around this library (`POST /v1/check`), plus the docs |
| [events-web](https://github.com/Stellar-Event-Integrity-Checker/events-web) | Web page that calls the API |

### RPC methods used

| Method | Parameters we send | What we use from the answer |
|---|---|---|
| [`getHealth`](https://developers.stellar.org/docs/data/apis/rpc/api-reference/methods/getHealth) | none | `oldestLedger`, `latestLedger`: is the requested range still stored? If not, stop with a clear error before fetching anything |
| [`getEvents`](https://developers.stellar.org/docs/data/apis/rpc/api-reference/methods/getEvents) | `filters: [{type: "contract", contractIds: [<C...>]}]`, `startLedger`, `endLedger` (= `--to` + 1, it is exclusive), `pagination.limit` 1000, then `pagination.cursor` | Every event of the contract: `id`, `ledger`, `txHash`, `topic`, `value` (source A) |
| [`getTransactions`](https://developers.stellar.org/docs/data/apis/rpc/api-reference/methods/getTransactions) | `startLedger`, `pagination.limit` 200, then `pagination.cursor` (no end parameter: we stop past `--to`) | `txHash`, `applicationOrder`, `ledger`, `resultMetaXdr` of every transaction (source B) |

The RPC rejects ranges outside its history with code `-32600`; that answer
is reported as a retention error and not retried. Network errors, HTTP 429
and 5xx are retried with exponential backoff.

### XDR decoding

`resultMetaXdr` is base64 XDR of a `TransactionMeta`, decoded with the
official [`stellar-xdr`](https://crates.io/crates/stellar-xdr) crate
(version 30, matching protocol 30):

| `TransactionMeta` | Where contract events are |
|---|---|
| V0, V1, V2 | none (before Soroban) |
| V3 (protocol 20 to 22) | `soroban_meta.events` |
| V4 (protocol 23 and later) | `operations[i].events`, plus transaction-level `events` tagged with a stage (`BeforeAllTxs`, `AfterTx`, `AfterAllTxs`) — the unified events of [CAP-67](https://github.com/stellar/stellar-protocol/blob/master/core/cap-0067.md), such as the fee events of the native XLM token |

Only events of type `Contract` emitted by the requested contract are kept,
the same set `getEvents` returns for a contract filter.

### Event ids

Both sources must name an event the same way. The RPC's event id is
`<TOID>-<event index>` (`%019d-%010d`), where the TOID
([SEP-35](https://github.com/stellar/stellar-protocol/blob/master/ecosystem/sep-0035.md))
packs `ledger << 32 | transaction << 12 | operation`. `src/meta.rs` rebuilds
the id from metadata with the rules stellar-rpc itself uses:

| Event | Transaction part | Operation part | Event index |
|---|---|---|---|
| Operation event | application order | operation index | position within the operation |
| Stage `BeforeAllTxs` | 0 | 0 | counter over the ledger |
| Stage `AfterTx` | application order | 4095 | counter within the transaction |
| Stage `AfterAllTxs` | 1048575 | 0 | counter over the ledger |

Tests check this against real testnet data for every stage
(`tests/check.rs`, `src/meta.rs`).

### Networks

| Network | Passphrase | RPC tested | Result |
|---|---|---|---|
| Testnet | `Test SDF Network ; September 2015` | `https://soroban-testnet.stellar.org` | clean, see [docs/example-report.md](docs/example-report.md) |
| Mainnet | `Public Global Stellar Network ; September 2015` | `https://mainnet.sorobanrpc.com` | clean, see [docs/example-report-mainnet.md](docs/example-report-mainnet.md) |

Both ran protocol 30 and stellar-rpc 30.0.1 on 2026-12-04. Any Stellar RPC
works; public providers are listed in the
[Stellar docs](https://developers.stellar.org/docs/data/apis/rpc/providers)
and in [rpc-providers.md](https://github.com/Stellar-Event-Integrity-Checker/events-api-docs/blob/main/docs/rpc-providers.md).
Full details: [DEPLOYMENTS.md](DEPLOYMENTS.md).

## Findings

| Finding | Meaning |
|---|---|
| `MISSING_IN_RPC` | In the transaction metadata, but `getEvents` did not return it |
| `MISSING_IN_META` | Returned by `getEvents`, but not in the transaction metadata |
| `DUPLICATE` | The same event returned more than once by one source |
| `OUT_OF_ORDER` | `getEvents` returned an event after one that should come later |

Every finding lists the ledger, transaction hash and event index.

## Install

Needs a recent stable Rust toolchain ([rustup.rs](https://rustup.rs)).

```bash
git clone https://github.com/Stellar-Event-Integrity-Checker/events-core
cd events-core
cargo install --path .
```

## Usage

```bash
events-core check --rpc <URL> --contract <C...> --from <LEDGER> --to <LEDGER> [--format json|md] [--output <FILE>]
```

- `--to` is inclusive.
- The summary always goes to the terminal. `--format` also writes the full
  report to a file (default `events-report.json` or `events-report.md`).
- Exit code: `0` the sources agree, `1` the check could not run, `2` findings.

The example report in [`docs/example-report.md`](docs/example-report.md) was
produced on testnet with exactly this command:

```bash
cargo run --release -- check \
  --rpc https://soroban-testnet.stellar.org \
  --contract CB4AKMZANAGL7VLHPWMEAUC6YYAXJPROMLBHKJNOEAMHUEYRLR2DYKAG \
  --from 6075156 --to 6075255 \
  --format md --output docs/example-report.md
```

The same check on **mainnet** ([`docs/example-report-mainnet.md`](docs/example-report-mainnet.md):
3467 transactions, 5763 = 5763 events of the native XLM token):

```bash
cargo run --release -- check \
  --rpc https://mainnet.sorobanrpc.com \
  --contract CAS3J7GYLGXMF6TDJBBYYSE3HQ6BBSMLNUQ34T6TZMYMW2EVH34XOWMA \
  --from 65823355 --to 65823364 \
  --format md --output docs/example-report-mainnet.md
```

Testnet RPC keeps about 7 days of ledgers, so pick a recent range (see
`getLatestLedger`) to run it yourself.

### RPC history limits

Public RPC servers keep a limited window of recent ledgers (the stock default
is 120960 ledgers, about 7 days). Before fetching anything, `events-core`
asks the server (`getHealth`) which ledgers it has and stops with a clear
message if your range is outside them. To audit older ledgers, use an RPC
provider that offers longer retention.

Network errors, HTTP 429 and 5xx answers are retried with exponential backoff
(4 attempts). Both list methods are paginated until the whole range is covered.

## Library

The CLI is a thin wrapper; other programs (like the
[events API](https://github.com/Stellar-Event-Integrity-Checker/events-api-docs))
call the library directly:

```rust
use events_core::{check, rpc::RpcClient};

let client = RpcClient::new("https://soroban-testnet.stellar.org")?;
let report = check(&client, "C...", 6075156, 6075255).await?;
println!("{}", report.to_text());      // or to_json() / to_markdown()
```

| Module | What it does |
|---|---|
| `rpc` | JSON-RPC client: `getHealth`, `getEvents`, `getTransactions`, retention check, pagination, retries |
| `meta` | Decodes `resultMetaXdr` and extracts contract events with RPC-compatible ids |
| `reconcile` | Compares both lists and produces findings |
| `report` | The `Report` type and its text, JSON and Markdown renderings |

## Development

```bash
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --all-targets
```

Tests replay real testnet responses stored in `fixtures/rpc/` (recorded with
`scripts/record_rpc_fixtures.py`) through a local fake server, so they run
offline. See [CONTRIBUTING.md](CONTRIBUTING.md).

## License

MIT
