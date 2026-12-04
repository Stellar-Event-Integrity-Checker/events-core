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
