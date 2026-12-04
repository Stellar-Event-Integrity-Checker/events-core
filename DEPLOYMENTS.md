# Deployments

`events-core` deploys **no smart contracts** and runs no servers of its own:
it is a read-only client of Stellar RPC. This file records where the tool and
its companion service run, and which networks it has been verified against.

## Networks verified

| Network | RPC endpoint | Protocol | Date | Result |
|---|---|---|---|---|
| Testnet | `https://soroban-testnet.stellar.org` (stellar-rpc 30.0.1) | 30 | 2026-12-04 | Ledgers 6075156–6075255, contract `CB4AKMZANAGL7VLHPWMEAUC6YYAXJPROMLBHKJNOEAMHUEYRLR2DYKAG`: 1883 transactions, 16 = 16 events, clean. See [docs/example-report.md](docs/example-report.md). |
| Testnet | same | 30 | 2026-12-04 | Ledger 6074309, native XLM token `CDLZFC3SYJYDZT7K67VZ75HPJVIEUVNIXF47ZG2FB2RMQQVU2HHGCYSC`: all 56 events (including BeforeAllTxs, AfterTx and AfterAllTxs fee events) matched. Recorded in `fixtures/rpc/`, checked by `tests/check.rs`. |
| Mainnet | `https://mainnet.sorobanrpc.com` (stellar-rpc 30.0.1) | 30 | 2026-12-04 | Ledgers 65823355–65823364, native XLM token `CAS3J7GYLGXMF6TDJBBYYSE3HQ6BBSMLNUQ34T6TZMYMW2EVH34XOWMA`: 3467 transactions, 5763 = 5763 events, clean. See [docs/example-report-mainnet.md](docs/example-report-mainnet.md). |

Add a row when you verify another network or RPC provider, with the exact
command you ran.

## Releases

Install from source with `cargo install --path .` (see the README). No
binaries are published yet; tagged releases will be listed here.

## Services that use events-core

| Service | Repository | Status |
|---|---|---|
| HTTP API (`POST /v1/check`) | [events-api-docs](https://github.com/Stellar-Event-Integrity-Checker/events-api-docs) | In development, not yet deployed |
| Web app | [events-web](https://github.com/Stellar-Event-Integrity-Checker/events-web) | In development, not yet deployed |
