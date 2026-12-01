#!/usr/bin/env bash
# Install Voucher Studio V5 as a launchd service on this Mac.
# Tailscale HTTPS is intentionally external: run `tailscale serve --bg 8788` once.
set -euo pipefail

LABEL="com.voucherstudio.v5"
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DATA_DIR="${CENTER_DATA_DIR:-$HOME/Library/Application Support/VoucherStudioV5}"
BACKUP_EXTERNAL="${CENTER_BACKUP_EXTERNAL_DIR:-}"
WEBDAV_URL="${CENTER_WEBDAV_URL:-}"
WEBDAV_USER="${CENTER_WEBDAV_USER:-}"
BIN_DIR="$DATA_DIR/bin"
WEB_DIR="$DATA_DIR/web"
LOG_DIR="$DATA_DIR/logs"
PLIST="$HOME/Library/LaunchAgents/$LABEL.plist"
PREV_BIN="$BIN_DIR/center-server.prev"
PREV_WEB="$DATA_DIR/web.prev"
PREV_PLIST="$PLIST.prev"
TEMPLATE="$REPO/deploy/com.voucherstudio.v5.plist.in"

NO_BUILD=0
DRY_RUN=0
MODE="install"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --no-build) NO_BUILD=1 ;;
    --dry-run) DRY_RUN=1 ;;
    --rollback) MODE="rollback" ;;
    --uninstall) MODE="uninstall" ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
  shift
done

say() { printf '\033[1;32m==>\033[0m %s\n' "$*"; }
warn() { printf '\033[1;33m!!\033[0m %s\n' "$*"; }

if [[ "$MODE" == "uninstall" ]]; then
  launchctl bootout "gui/$UID/$LABEL" 2>/dev/null || true
  rm -f "$PLIST"
  say "uninstalled $LABEL; data remains at $DATA_DIR"
  exit 0
fi

if [[ "$MODE" == "rollback" ]]; then
  launchctl bootout "gui/$UID/$LABEL" 2>/dev/null || true
  [[ -f "$PREV_BIN" ]] && cp -p "$PREV_BIN" "$BIN_DIR/center-server"
  [[ -f "$PREV_PLIST" ]] && cp -p "$PREV_PLIST" "$PLIST"
  [[ -d "$PREV_WEB" ]] && rsync -a --delete "$PREV_WEB/" "$WEB_DIR/"
  launchctl bootstrap "gui/$UID" "$PLIST"
  say "rolled back $LABEL"
  exit 0
fi

if [[ "$DRY_RUN" == "1" ]]; then
  say "dry-run: data=$DATA_DIR bin=$BIN_DIR web=$WEB_DIR"
  say "dry-run: would build $REPO (release), copy dist, install $PLIST"
  exit 0
fi

mkdir -p "$BIN_DIR" "$WEB_DIR" "$LOG_DIR" "$(dirname "$PLIST")"

if [[ "$NO_BUILD" == "0" ]]; then
  say "building center-server (release)"
  (cd "$REPO" && cargo build --release -p center-server)
  say "building web"
  (cd "$REPO" && npm run build)
fi

[[ -x "$REPO/target/release/center-server" ]] || { warn "missing $REPO/target/release/center-server"; exit 1; }
[[ -f "$REPO/dist/index.html" ]] || { warn "missing $REPO/dist/index.html"; exit 1; }

[[ -f "$BIN_DIR/center-server" ]] && cp -p "$BIN_DIR/center-server" "$PREV_BIN"
[[ -f "$PLIST" ]] && cp -p "$PLIST" "$PREV_PLIST"
[[ -d "$WEB_DIR" ]] && rsync -a --delete "$WEB_DIR/" "$PREV_WEB/" || true

cp -p "$REPO/target/release/center-server" "$BIN_DIR/center-server"
rsync -a --delete "$REPO/dist/" "$WEB_DIR/"
sed -e "s|__BIN__|$BIN_DIR/center-server|g" \
    -e "s|__DATA_DIR__|$DATA_DIR|g" \
    -e "s|__BACKUP_EXTERNAL__|$BACKUP_EXTERNAL|g" \
    -e "s|__WEBDAV_URL__|$WEBDAV_URL|g" \
    -e "s|__WEBDAV_USER__|$WEBDAV_USER|g" "$TEMPLATE" > "$PLIST"

launchctl bootout "gui/$UID/$LABEL" 2>/dev/null || true
launchctl bootstrap "gui/$UID" "$PLIST"
launchctl enable "gui/$UID/$LABEL" 2>/dev/null || true
sleep 1

if curl -sf "http://127.0.0.1:8788/api/health" >/dev/null; then
  say "V5 is up: http://127.0.0.1:8788"
else
  warn "V5 did not answer /api/health; check $LOG_DIR/v5.err.log"
  exit 1
fi

say "next: tailscale serve --bg 8788"
say "WebDAV password: security add-generic-password -U -s com.voucherstudio.v5 -a webdav_password -w '<app-password>'"
say "open: https://<this-mac>.<tailnet>.ts.net/"
