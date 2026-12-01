#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

BIN="${CENTER_BIN:-${CARGO_TARGET_DIR:-target}/debug/center-server}"
if [[ ! -x "$BIN" ]]; then
  (cd "$(dirname "$0")/.." && cargo build -p center-server)
fi
DATA="$(mktemp -d)"
PORT="${CENTER_SMOKE_PORT:-8899}"
LOG="$(mktemp)"

CENTER_AUTH=off CENTER_SEED_DEMO=1 CENTER_DATA_DIR="$DATA" CENTER_ADDR="127.0.0.1:$PORT" "$BIN" >"$LOG" 2>&1 &
PID=$!
cleanup() {
  kill "$PID" 2>/dev/null || true
  rm -rf "$DATA" "$LOG"
}
trap cleanup EXIT

for _ in $(seq 1 50); do
  if curl -sf "http://127.0.0.1:$PORT/api/health" >/dev/null 2>&1; then break; fi
  sleep 0.2
done
curl -sf "http://127.0.0.1:$PORT/api/health" >/dev/null

export BASE="http://127.0.0.1:$PORT"
python3 - <<'PY'
import json, os, urllib.request

base = os.environ["BASE"]

def req(path, method="GET", body=None):
    data = json.dumps(body).encode() if body is not None else None
    r = urllib.request.Request(base + path, data=data, method=method,
                               headers={"content-type": "application/json"})
    with urllib.request.urlopen(r) as resp:
        return json.loads(resp.read().decode())

health = req("/api/health")
assert health["ok"] and health["schemaVersion"] == 5 and health["tables"] == 31
meta = req("/api/meta")
assert "invoice" in [x["value"] for x in meta["docKinds"]]
boot = req("/api/bootstrap?period=2026-10")
assert len(boot["documents"]) == 14
assert len(boot["payments"]) == 10
assert len(boot["trialBalance"]) > 0

doc = req("/api/documents", "POST", {
    "docDate": "2026-10-31", "docKind": "invoice", "direction": "receivable",
    "bizType": "工商业安装款", "amountCents": 10000, "summary": "smoke",
})
assert doc["docNo"] == "DOC-2026-0015" and doc["status"] == "draft"
reviewed = req(f"/api/documents/{doc['docNo']}/review", "POST")
assert reviewed["status"] == "reviewed"

payment = req("/api/payments", "POST", {
    "direction": "in", "payDate": "2026-10-31", "account": "银行转账",
    "amountCents": 10000, "note": "smoke",
})
assert payment["paymentNo"] == "PAY-2026-0011"
settled = req("/api/settlements", "POST", {
    "paymentNo": payment["paymentNo"],
    "allocations": [{"documentNo": doc["docNo"], "amountCents": 10000}],
})
assert settled and settled[0]["amountCents"] == 10000
updated = req(f"/api/documents/{doc['docNo']}")
assert updated["settledCents"] == 10000 and updated["settlementStatus"] == "已结清"

trial = req("/api/accounting/trial-balance?period=2026-10")
assert sum(x["closingDebitCents"] for x in trial) == sum(x["closingCreditCents"] for x in trial)
periods = req("/api/accounting/periods")
assert any(p["period"] == "2026-10" for p in periods)
print("smoke ok:", health, "docs", len(boot["documents"]), "trial", len(trial))
PY
