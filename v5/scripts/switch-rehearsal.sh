#!/usr/bin/env bash
# v4 -> v5 切换/回滚演练：只读复制真实 v4 库，不改动生产目录。
# 用法: bash scripts/switch-rehearsal.sh
# 环境: V4_DATA=<v4 数据目录>  V4_BIN=<v4 二进制>  V5_BIN=<v5 二进制>  KEEP=1 保留现场
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
V4_DATA="${V4_DATA:-$HOME/Library/Application Support/VoucherStudio}"
V4_BIN="${V4_BIN:-$ROOT/../target/debug/center-server}"
V5_BIN="${V5_BIN:-$ROOT/target/debug/center-server}"
WORK="$(mktemp -d "${TMPDIR:-/tmp}/v5-switch.XXXXXX")"
V4_PORT=8799
V5_PORT=8798
V4_PID=""
V5_PID=""

say() { printf '== %s\n' "$*"; }
fail() {
  printf 'FAIL: %s\n' "$*" >&2
  exit 1
}
cleanup() {
  [[ -n "$V4_PID" ]] && kill "$V4_PID" 2>/dev/null || true
  [[ -n "$V5_PID" ]] && kill "$V5_PID" 2>/dev/null || true
  if [[ "${KEEP:-0}" == "1" ]]; then
    say "现场保留在 $WORK"
  else
    rm -rf "$WORK"
  fi
}
trap cleanup EXIT

wait_health() {
  local url="$1" tries=40
  while ((tries-- > 0)); do
    if curl -fsS -m 2 "$url/api/health" >/dev/null 2>&1; then return 0; fi
    sleep 0.25
  done
  return 1
}

json_field() {
  python3 -c "import json,sys;print(json.load(sys.stdin)$1)"
}

[[ -f "$V4_DATA/voucher.db" ]] || fail "v4 DB not found: $V4_DATA/voucher.db (set V4_DATA)"
[[ -x "$V4_BIN" ]] || fail "v4 binary not found: $V4_BIN (set V4_BIN)"
[[ -x "$V5_BIN" ]] || fail "v5 binary not found: $V5_BIN (set V5_BIN, run cargo build -p center-server)"

say "1/6 snapshot v4 (read-only) -> $WORK/v4"
mkdir -p "$WORK/v4"
# A cleanly stopped WAL DB has no -shm; a read-only URI cannot open it. Copy it instead.
if [[ -f "$V4_DATA/voucher.db-wal" ]]; then
  sqlite3 "file:$V4_DATA/voucher.db?mode=ro" ".backup '$WORK/v4/voucher.db'"
else
  cp -p "$V4_DATA/voucher.db" "$WORK/v4/voucher.db"
fi
[[ "$(sqlite3 "$WORK/v4/voucher.db" 'PRAGMA integrity_check;')" == "ok" ]] || fail "v4 snapshot integrity"
BEFORE="$(shasum -a 256 "$WORK/v4/voucher.db" | awk '{print $1}')"
say "v4 snapshot sha256 $BEFORE"

say "2/6 rollback baseline: start v4 against the copy"
CENTER_AUTH=off CENTER_DATA_DIR="$WORK/v4" CENTER_ADDR="127.0.0.1:$V4_PORT" \
  "$V4_BIN" >"$WORK/v4.log" 2>&1 &
V4_PID=$!
wait_health "http://127.0.0.1:$V4_PORT" || fail "v4 did not become healthy"
V4_VERSION="$(curl -fsS "http://127.0.0.1:$V4_PORT/api/health" | json_field "['version']")"
kill "$V4_PID" 2>/dev/null || true
wait "$V4_PID" 2>/dev/null || true
V4_PID=""
say "v4 healthy (version $V4_VERSION)"

say "3/6 v5 first start on a fresh data dir"
mkdir -p "$WORK/v5-data"
CENTER_AUTH=off CENTER_SEED_DEMO=0 CENTER_SEED_MASTER=1 \
  CENTER_BACKUP_INTERVAL_HOURS=0 CENTER_COOKIE_SECURE=0 \
  CENTER_DATA_DIR="$WORK/v5-data" CENTER_ADDR="127.0.0.1:$V5_PORT" \
  "$V5_BIN" >"$WORK/v5.log" 2>&1 &
V5_PID=$!
wait_health "http://127.0.0.1:$V5_PORT" || fail "v5 did not become healthy"
HEALTH="$(curl -fsS "http://127.0.0.1:$V5_PORT/api/health")"
TABLES="$(printf '%s' "$HEALTH" | json_field "['tables']")"
VIEWS="$(printf '%s' "$HEALTH" | json_field "['views']")"
[[ "$TABLES" == "31" && "$VIEWS" == "7" ]] || fail "unexpected schema: $TABLES/$VIEWS"
DOCS="$(curl -fsS "http://127.0.0.1:$V5_PORT/api/bootstrap?period=2026-10" | json_field "['documents'].__len__()")"
[[ "$DOCS" == "0" ]] || fail "demo documents leaked into production seed: $DOCS"
say "v5 healthy: 31 tables / 7 views / 0 demo documents"

say "4/6 v5 backup -> tar.gz -> archive restore -> restart"
STAMP="$(curl -fsS -X POST "http://127.0.0.1:$V5_PORT/api/backup" | json_field "['backup']")"
ARCHIVES="$(curl -fsS "http://127.0.0.1:$V5_PORT/api/backup/archives")"
printf '%s' "$ARCHIVES" | grep -q "$STAMP" || fail "archive $STAMP not listed"
curl -fsS -X POST "http://127.0.0.1:$V5_PORT/api/restore/archive" \
  -H 'content-type: application/json' -d "{\"archive\":\"$STAMP\"}" \
  | grep -q '"staged":true' || fail "archive restore was not staged"
kill "$V5_PID" 2>/dev/null || true
wait "$V5_PID" 2>/dev/null || true
V5_PID=""
[[ "$(sqlite3 "$WORK/v5-data/backups/archive-$STAMP/voucher.db" 'PRAGMA integrity_check;')" == "ok" ]] || fail "extracted archive integrity"

CENTER_AUTH=off CENTER_SEED_DEMO=0 CENTER_SEED_MASTER=1 \
  CENTER_BACKUP_INTERVAL_HOURS=0 CENTER_COOKIE_SECURE=0 \
  CENTER_DATA_DIR="$WORK/v5-data" CENTER_ADDR="127.0.0.1:$V5_PORT" \
  "$V5_BIN" >"$WORK/v5-restart.log" 2>&1 &
V5_PID=$!
wait_health "http://127.0.0.1:$V5_PORT" || fail "v5 restart after restore failed"
say "v5 restore round-trip ok ($STAMP)"

say "5/6 rollback: stop v5, confirm v4 snapshot untouched, start v4 again"
kill "$V5_PID" 2>/dev/null || true
wait "$V5_PID" 2>/dev/null || true
V5_PID=""
AFTER="$(shasum -a 256 "$WORK/v4/voucher.db" | awk '{print $1}')"
[[ "$BEFORE" == "$AFTER" ]] || fail "v4 snapshot changed during v5 run"
CENTER_AUTH=off CENTER_DATA_DIR="$WORK/v4" CENTER_ADDR="127.0.0.1:$V4_PORT" \
  "$V4_BIN" >"$WORK/v4-rollback.log" 2>&1 &
V4_PID=$!
wait_health "http://127.0.0.1:$V4_PORT" || fail "v4 rollback failed"
say "rollback ok: v4 still healthy on the original snapshot"

say "6/6 summary"
printf 'v4 version      : %s\n' "$V4_VERSION"
printf 'v5 schema       : %s tables / %s views\n' "$TABLES" "$VIEWS"
printf 'v5 demo docs    : %s\n' "$DOCS"
printf 'v5 backup stamp : %s\n' "$STAMP"
printf 'v4 checksum     : %s (unchanged)\n' "$BEFORE"
say "PASS: switch and rollback rehearsal"
