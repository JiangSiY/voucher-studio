#!/usr/bin/env bash
# 把 center-server 装成常驻服务（launchd），并挂上 Tailscale 私网 HTTPS。
#
# 用法：
#   bash deploy/install-macos.sh                # 构建 release + 前端（过期时）+ 安装
#   bash deploy/install-macos.sh --no-build     # 用已构建好的 Rust 二进制
#   bash deploy/install-macos.sh --no-web-build # 不重建前端（dist 过期会拒绝安装）
#   bash deploy/install-macos.sh --dry-run      # 只检查/打印，不落位、不碰 launchd
#   bash deploy/install-macos.sh --rollback     # 恢复到最近一次 .prev
#   bash deploy/install-macos.sh --uninstall    # 卸载（保留数据）
#
# 说明：
# - 数据目录默认 ~/Library/Application Support/VoucherStudio（与桌面版一致，可迁移）
# - 改过前端要重新 npm run build；本脚本会在 dist 过期时自动构建（可用 --no-web-build 跳过）
# - 不碰系统代理、不开公网端口：只监听 127.0.0.1，外部经 Tailscale 访问
set -euo pipefail

LABEL="com.center.server"
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DATA_DIR="${CENTER_DATA_DIR:-$HOME/Library/Application Support/VoucherStudio}"
BIN_DIR="$HOME/Library/Application Support/Center/bin"
LOG_DIR="$DATA_DIR/logs"
PLIST="$HOME/Library/LaunchAgents/$LABEL.plist"
PREV_BIN="$BIN_DIR/center-server.prev"
PREV_PLIST="$PLIST.prev"
PREV_WEB="$DATA_DIR/web.prev"
# 前端要落到数据目录里再被服务端读取，不能直接指向仓库（通常是 ~/Downloads）。
# macOS 的 TCC 会拦住 launchd 后台代理读 ~/Downloads：请求会挂住不返回（2026-11-25 实测：
# 静态资源全部超时，/api 正常），且没有任何报错。故此处先同步到 $DATA_DIR/web。
SRC_WEB_DIR="$REPO/dist"
WEB_DIR="$DATA_DIR/web"

NO_BUILD=0
NO_WEB_BUILD=0
DRY_RUN=0
MODE="install"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --no-build) NO_BUILD=1 ;;
    --no-web-build) NO_WEB_BUILD=1 ;;
    --dry-run) DRY_RUN=1 ;;
    --rollback) MODE="rollback" ;;
    --uninstall) MODE="uninstall" ;;
    *) echo "未知参数：$1" >&2; exit 2 ;;
  esac
  shift
done

say() { printf '\033[1;32m==>\033[0m %s\n' "$*"; }
warn() { printf '\033[1;33m!!\033[0m %s\n' "$*"; }

uninstall() {
  say "停止并卸载 $LABEL"
  launchctl bootout "gui/$UID/$LABEL" 2>/dev/null || true
  rm -f "$PLIST"
  say "已卸载；数据仍在 $DATA_DIR"
}

rollback() {
  set +e
  trap - ERR
  warn "安装失败，回滚到 .prev"
  if [[ -f "$PREV_BIN" ]]; then
    cp -p "$PREV_BIN" "$BIN_DIR/center-server"
    if command -v codesign >/dev/null 2>&1; then
      codesign --force --sign - "$BIN_DIR/center-server" >/dev/null 2>&1 || true
    fi
  else
    warn "没有旧二进制 ${PREV_BIN}，保留新二进制并停止服务"
    launchctl bootout "gui/$UID/$LABEL" 2>/dev/null || true
    return 1
  fi
  if [[ -f "$PREV_PLIST" ]]; then
    cp -p "$PREV_PLIST" "$PLIST"
  fi
  if [[ -d "$PREV_WEB" ]]; then
    rsync -a --delete "$PREV_WEB/" "$WEB_DIR/"
  fi
  launchctl bootout "gui/$UID/$LABEL" 2>/dev/null || true
  sleep 1
  launchctl bootstrap "gui/$UID" "$PLIST" 2>/dev/null || true
  launchctl enable "gui/$UID/$LABEL" 2>/dev/null || true
  for _ in $(seq 1 10); do
    if curl -fsS http://127.0.0.1:8787/api/health >/dev/null 2>&1; then
      say "回滚成功，服务已恢复"
      return 0
    fi
    sleep 1
  done
  warn "回滚后健康检查仍失败；手动恢复：$PREV_BIN / $PREV_WEB / $PREV_PLIST"
  return 1
}

if [[ "$MODE" == "uninstall" ]]; then uninstall; exit 0; fi
if [[ "$MODE" == "rollback" ]]; then rollback; exit $?; fi

# 1) 构建
if [[ "$NO_BUILD" == "0" ]]; then
  say "构建 release 二进制（首次约 3–6 分钟）"
  . "$HOME/.cargo/env"
  # 本机沙箱无法解包新依赖：仓库内 .cargo-home 是绕行法（见 docs/开发方案.md §5.7.2）
  if [[ -d "$REPO/.cargo-home" ]]; then
    ( cd "$REPO" && CARGO_HOME="$REPO/.cargo-home" cargo build --release -p center-server --locked )
  else
    ( cd "$REPO" && cargo build --release -p center-server --locked )
  fi
fi

SRC="$REPO/target/release/center-server"
[[ -x "$SRC" ]] || { warn "没找到 ${SRC}，先构建或去掉 --no-build"; exit 1; }

# 2) 前端新鲜度：dist 比源文件旧就重建（避免“改了前端但装的是旧 chunk”）
needs_web_build() {
  [[ -f "$SRC_WEB_DIR/index.html" ]] || return 0
  if find "$REPO/src" "$REPO/public" "$REPO/index.html" "$REPO/vite.config.ts" \
    "$REPO/package.json" "$REPO/package-lock.json" \
    -newer "$SRC_WEB_DIR/index.html" -print -quit 2>/dev/null | grep -q .; then
    return 0
  fi
  return 1
}
if needs_web_build; then
  if [[ "$DRY_RUN" == "1" ]]; then
    say "dry-run：前端产物缺失或过期；正式安装会执行 npm run build（本次不执行）"
  elif [[ "$NO_WEB_BUILD" == "1" ]]; then
    warn "前端产物 $SRC_WEB_DIR 缺失或已过期；去掉 --no-web-build 或先 npm run build"
    exit 1
  else
    say "前端产物缺失或过期，执行 npm run build"
    ( cd "$REPO" && npm run build )
  fi
fi
[[ -f "$SRC_WEB_DIR/index.html" ]] || { warn "没找到 $SRC_WEB_DIR/index.html"; exit 1; }

if [[ "$DRY_RUN" == "1" ]]; then
  say "dry-run：构建/前端检查通过；将安装到 ${BIN_DIR}，服务目录 ${DATA_DIR}，plist $PLIST"
  say "dry-run：不落位、不 bootout/bootstrap、不改 launchd；退出"
  exit 0
fi

# 3) 落位（先备份，健康失败可回滚）
say "备份旧二进制 / web / plist"
mkdir -p "$BIN_DIR" "$LOG_DIR" "$(dirname "$PLIST")"
[[ -f "$BIN_DIR/center-server" ]] && cp -p "$BIN_DIR/center-server" "$PREV_BIN" || true
[[ -f "$PLIST" ]] && cp -p "$PLIST" "$PREV_PLIST" || true
if [[ -d "$WEB_DIR" ]]; then
  rm -rf "$PREV_WEB"
  cp -a "$WEB_DIR" "$PREV_WEB" 2>/dev/null || true
fi

say "安装二进制与静态文件"
cp "$SRC" "$BIN_DIR/center-server"
chmod 755 "$BIN_DIR/center-server"
# 二进制拷到 Application Support 后原 ad-hoc 签名会失效：直接运行会被内核 SIGKILL
# （launchd 报 `last exit reason = OS_REASON_CODESIGNING`，日志一行都不写）。
# 2026-11-25 实测：`codesign --force --sign -` 重签后即可正常运行。
if command -v codesign >/dev/null 2>&1; then
  codesign --force --sign - "$BIN_DIR/center-server" >/dev/null 2>&1 || warn "重新 ad-hoc 签名失败，服务可能启动即被内核杀掉"
fi
mkdir -p "$WEB_DIR"
rsync -a --delete "$SRC_WEB_DIR/" "$WEB_DIR/"

# 4) P2 开关：显式 env > 旧 plist > 0；重装不得把已开启的扫描静默关掉
if [[ -n "${CENTER_P2_ENABLE+x}" ]]; then
  P2_ENABLE="$CENTER_P2_ENABLE"
elif [[ -f "$PLIST" ]]; then
  P2_ENABLE="$(plutil -extract EnvironmentVariables.CENTER_P2_ENABLE raw "$PLIST" 2>/dev/null || echo 0)"
else
  P2_ENABLE=0
fi
say "P2 扫描开关：CENTER_P2_ENABLE=${P2_ENABLE}（显式 env > 旧 plist > 0）"
if [[ "$P2_ENABLE" == "1" ]]; then
  say "前端/后端将启用 P2 扫描；启动日志会再打印 enabled/wired 实际状态"
else
  say "P2 扫描关闭；如要开启，显式 CENTER_P2_ENABLE=1 重装"
fi

# 5) 写 plist
say "写入 $PLIST"
sed -e "s#__BIN__#$BIN_DIR/center-server#g" \
    -e "s#__DATA_DIR__#$DATA_DIR#g" \
    -e "s#__WEB_DIR__#$WEB_DIR#g" \
    -e "s#__P2_ENABLE__#$P2_ENABLE#g" \
    -e "s#__LOG_DIR__#$LOG_DIR#g" \
    "$REPO/deploy/com.center.server.plist.in" > "$PLIST"

# 6) 装载
say "装载 launchd 服务"
launchctl bootout "gui/$UID/$LABEL" 2>/dev/null || true
# 重复安装时 bootout 与 bootstrap 之间要留一拍：紧接着 bootstrap 偶发
# `Bootstrap failed: 5: Input/output error`（2026-11-18 重装时踩到，隔一秒重试即成功）
sleep 1
if ! launchctl bootstrap "gui/$UID" "$PLIST"; then
  warn "bootstrap 失败，等 1 秒重试一次"
  sleep 1
  launchctl bootstrap "gui/$UID" "$PLIST"
fi
launchctl enable "gui/$UID/$LABEL"
sleep 1

# 7) 健康检查：10 次 × 1s；失败必须回滚，不能留半装
HEALTH_OK=0
for _ in $(seq 1 10); do
  if curl -fsS http://127.0.0.1:8787/api/health >/dev/null 2>&1; then
    HEALTH_OK=1
    break
  fi
  sleep 1
done
if [[ "$HEALTH_OK" != "1" ]]; then
  warn "健康检查失败，看 $LOG_DIR/center-server.err.log"
  rollback || true
  exit 1
fi
say "服务已就绪：http://127.0.0.1:8787"

# 8) Tailscale 私网 HTTPS（可选，装了就挂）
if command -v tailscale >/dev/null 2>&1; then
  say "挂 Tailscale 私网 HTTPS（443 → 127.0.0.1:8787）"
  tailscale serve --bg --https=443 http://127.0.0.1:8787 || warn "tailscale serve 失败（可能没登录，跳过）"
  tailscale serve status || true
  WEB_URL="https://$(tailscale status --json 2>/dev/null | python3 -c 'import json,sys;d=json.load(sys.stdin);s=d.get("Self",{});print(s.get("DNSName","").rstrip("."))' 2>/dev/null || true)"
  if [[ -z "${WEB_URL#https://}" ]]; then
    warn "取不到 MagicDNS 域名；在 Tailscale 后台看机器名，或 tailscale status"
  fi
else
  warn "没装 tailscale，跳过私网 HTTPS；局域网可临时 CENTER_ADDR=0.0.0.0:8787（务必配防火墙）"
fi

printf '\n完成。\n'
printf '  本机：   http://127.0.0.1:8787\n'
[[ -n "${WEB_URL:-}" ]] && printf '  私网：   %s\n' "$WEB_URL"
printf '  数据：   %s\n' "$DATA_DIR"
printf '  日志：   %s/center-server.{out,err}.log\n' "$LOG_DIR"
printf '  回滚：   bash deploy/install-macos.sh --rollback\n'
printf '  停止：   launchctl bootout gui/%s/%s\n' "$UID" "$LABEL"
printf '  卸载：   bash deploy/install-macos.sh --uninstall\n\n'
printf '第一次打开会要求设置访问密码（PBKDF2-SHA256 存在 auth_users 表）。\n'
printf '合盖睡眠：sudo pmset -a disablesleep 1（拔电前记得关掉）。\n'
