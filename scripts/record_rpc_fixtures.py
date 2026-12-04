"""Record real Stellar testnet RPC responses into fixture files.

Usage: python3 scripts/record_rpc_fixtures.py fixtures/rpc

Every response body is saved unchanged (plus a final newline) as `<name>.json`,
next to the exact request that produced it (`<name>.request.json`). The Rust
tests replay these through a local fake server.

Testnet only keeps about 7 days of ledgers, so the FROM/TO/TX_LEDGER values
below must be moved to recent ledgers before re-recording.
"""
import json, sys, urllib.request, os

RPC = "https://soroban-testnet.stellar.org"
OUT = sys.argv[1]
CONTRACT = "CB4AKMZANAGL7VLHPWMEAUC6YYAXJPROMLBHKJNOEAMHUEYRLR2DYKAG"
FROM, TO = 6074300, 6074390
TX_LEDGER = 6074309

def call(method, params=None):
    body = {"jsonrpc": "2.0", "id": 1, "method": method}
    if params is not None:
        body["params"] = params
    req = urllib.request.Request(RPC, data=json.dumps(body).encode(),
                                 headers={"Content-Type": "application/json", "User-Agent": "events-core-fixture-recorder"})
    raw = urllib.request.urlopen(req, timeout=60).read().decode()
    return body, raw

def save(name, req, raw):
    with open(os.path.join(OUT, name + ".request.json"), "w") as f:
        json.dump(req, f, indent=2); f.write("\n")
    with open(os.path.join(OUT, name + ".json"), "w") as f:
        f.write(raw if raw.endswith("\n") else raw + "\n")

def toid_ledger(cursor):
    return int(cursor.split("-")[0]) >> 32

req, raw = call("getHealth"); save("get_health", req, raw)
req, raw = call("getEvents", {"startLedger": 10, "filters": [{"type": "contract", "contractIds": [CONTRACT]}], "pagination": {"limit": 4}})
save("get_events_out_of_retention", req, raw)
req, raw = call("getTransactions", {"startLedger": 10, "pagination": {"limit": 10}})
save("get_transactions_out_of_retention", req, raw)

# Native XLM token (SAC) events for one ledger: it emits fee events at the
# transaction level (CAP-67), which exercises every event-id rule in meta.rs.
XLM_SAC = "CDLZFC3SYJYDZT7K67VZ75HPJVIEUVNIXF47ZG2FB2RMQQVU2HHGCYSC"
req, raw = call("getEvents", {"startLedger": TX_LEDGER, "endLedger": TX_LEDGER + 1,
                              "filters": [{"type": "contract", "contractIds": [XLM_SAC]}],
                              "pagination": {"limit": 10000}})
save("get_events_xlm_sac_one_ledger", req, raw)

# getEvents pagination, same stop rule the Rust client uses.
filt = [{"type": "contract", "contractIds": [CONTRACT]}]
params = {"startLedger": FROM, "endLedger": TO + 1, "filters": filt, "pagination": {"limit": 4}}
prev, page = None, 1
while True:
    req, raw = call("getEvents", params); save(f"get_events_page_{page}", req, raw)
    res = json.loads(raw)["result"]; cur = res["cursor"]
    evs = res["events"]
    print("events page", page, [(e["ledger"], e["id"]) for e in evs], cur)
    if any(e["ledger"] > TO for e in evs) or cur == prev or toid_ledger(cur) > TO or (not evs and toid_ledger(cur) >= TO):
        break
    prev, page = cur, page + 1
    params = {"filters": filt, "pagination": {"cursor": cur, "limit": 4}}

params = {"startLedger": TX_LEDGER, "pagination": {"limit": 10}}
prev, page = None, 1
while True:
    req, raw = call("getTransactions", params); save(f"get_transactions_page_{page}", req, raw)
    res = json.loads(raw)["result"]; cur = res["cursor"]; txs = res["transactions"]
    print("tx page", page, [t["ledger"] for t in txs], cur, len(raw))
    if any(t["ledger"] > TX_LEDGER for t in txs) or cur == prev or toid_ledger(cur) > TX_LEDGER or (not txs and toid_ledger(cur) >= TX_LEDGER):
        break
    prev, page = cur, page + 1
    params = {"pagination": {"cursor": cur, "limit": 10}}
