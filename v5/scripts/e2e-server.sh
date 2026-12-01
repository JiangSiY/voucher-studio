#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

cargo build -p center-server >/dev/null
rm -rf .e2e-data
mkdir -p .e2e-data

export CENTER_AUTH=off
export CENTER_SEED_DEMO=1
export CENTER_DATA_DIR="$PWD/.e2e-data"
export CENTER_ADDR="127.0.0.1:8791"
export CENTER_BACKUP_INTERVAL_HOURS=0
export CENTER_LOG="warn"

exec ./target/debug/center-server
