# Contributing to events-core

Thanks for helping make Stellar event data trustworthy.

## Ground rules

- Keep the code beginner-friendly: plain loops and `match` over clever tricks,
  and a short comment on every non-trivial function.
- One logical change per commit, with a
  [conventional commit](https://www.conventionalcommits.org/) message
  (`feat(meta): ...`, `fix(rpc): ...`, `docs: ...`, `test: ...`).
- Everything you add must compile and come with a test. No `todo!()`,
  `unimplemented!()` or TODO comments.
- Do not invent RPC or XDR field names: check the
  [Stellar RPC OpenRPC spec](https://github.com/stellar/stellar-docs/tree/main/openrpc)
  and the [`stellar-xdr` docs](https://docs.rs/stellar-xdr).

## Before you open a pull request

```bash
cargo fmt --all
cargo clippy --all-targets -- -D warnings
cargo test --all-targets
```

CI runs the same three commands and must be green.

## Test data

Tests never call a live network. They replay real testnet responses from
`fixtures/rpc/`, served by a local fake server
([wiremock](https://crates.io/crates/wiremock)).

- Never hand-write or edit a fixture: record it with
  `python3 scripts/record_rpc_fixtures.py fixtures/rpc`. Testnet only keeps
  about 7 days of ledgers, so update the ledger numbers at the top of the
  script to recent ones first.
- Each `<name>.json` response sits next to `<name>.request.json`, the exact
  request that produced it. Integration tests only answer a request that
  matches, which proves the client sends what the real RPC was asked.
- Hand-made data is fine in unit tests of pure logic (see `reconcile.rs`),
  as long as it is clearly built inside the test.

## Where things live

| Path | Contents |
|---|---|
| `src/rpc.rs` | RPC client, pagination stop rule, retries, retention check |
| `src/meta.rs` | Metadata decoding and RPC-compatible event ids |
| `src/reconcile.rs` | The four finding types |
| `src/report.rs` | Report type and its renderings |
| `src/lib.rs` | `check()`, the public entry point |
| `src/main.rs` | The CLI |
| `tests/` | Integration tests (client, `check()`, CLI binary) |

## Reporting a discrepancy

If `events-core` reports `MISSING_IN_RPC` or `MISSING_IN_META` on a public
network, open an issue with the JSON report (`--format json`), the RPC URL
and the exact command. Re-run once first: the RPC's history window moves,
and a range near its edge can change between runs.
