#!/usr/bin/env bash
# 仓库守卫（**单一真源**：CI 与 scripts/audit.sh 都调用本脚本）
#
# 为什么做成脚本：这两道 guard 原先在 `.github/workflows/ci.yml` 与 `scripts/audit.sh`
# 里各写了一份，而且已经漂移——audit.sh 的平台门禁漏了 `cfg(any(windows` 与
# 平台配置两项（2026-09-27 审计发现）。定义只能有一份。
#
# 用法：bash scripts/guards.sh <layering|platform|--selftest>
#   layering    HTTP 命令层（center-server/src）不得直连 db / 裸连接 / rusqlite
#   platform    纯 Web 形态：不得出现 Windows 条件编译、平台配置、.ps1 脚本
#   --selftest  用合成样本证明两条模式确实能命中、且不误报（守卫自身可证）
#
# 作用域可被同名环境变量覆盖（自证用）：
#   LAYER_SCOPE=no-such-dir bash scripts/guards.sh layering   # 必须报错，不得真空通过
set -uo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "${REPO_ROOT}"

# ---------- 定义（唯一真源；改动必须同步跑 --selftest） ----------

# 命令层越层。一条 `db::` 覆盖三种历史盲区写法：
#   ① `voucher_core::db::connection::open(...)`（打开裸连接最典型）
#   ② `use …::db::{repos::voucher_repo}`（大括号导入，旧模式 `db::repos` 相邻判据抓不到）
#   ③ `Database::new(conn)`（包装裸连接的类型，另有 `rusqlite` 直接使用）
# 合法路径只有一条：经 `services::query` 门面与领域服务取数/写入。
LAYER_PATTERN='db::|Database|rusqlite|\.with_(conn|tx)\('
# 纯 Web 形态下，命令层只剩 center-server 的 HTTP 路由/命令转接。
# `auth.rs` 是服务端认证存储（auth_users/auth_sessions 的唯一读写点），不是 HTTP 命令
# 处理层；它的 DB 访问集中在一个文件里，显式排除，避免把「认证存储」误判成「路由越层」。
# 已知例外：auth 的 SQLite 访问是会话存储，非命令层，已登记为已知例外（批二评估下沉 core）。
LAYER_SCOPE="${LAYER_SCOPE:-crates/center-server/src}"
LAYER_EXCLUDE="${LAYER_EXCLUDE:-auth.rs}"

# 平台范围：只查属性/配置形态，**不查注释里的历史叙述**（那些是有意保留的演进痕迹）。
PLATFORM_PATTERN='#\[cfg\(windows\)\]|cfg\(target_os = "windows"\)|cfg\(any\(windows'
PLATFORM_SCOPES="${PLATFORM_SCOPES:-crates/*/src crates/*/tests}"
# 纯 Web 后不再有 tauri.windows.conf.json；留空表示无平台配置需要禁止。
PLATFORM_CONFIG="${PLATFORM_CONFIG:-}"

# ---------- 守卫 ----------

# 作用域必须真实存在且至少含一个 .rs 文件；否则 grep 空输出会被误判为「通过」。
scope_check() {
  local scope="$1" path
  for path in ${scope}; do
    if ! compgen -G "${path}" >/dev/null 2>&1; then
      printf '错误：作用域不存在：%s\n' "${path}" >&2
      return 1
    fi
    # 每条路径单独判非空：多路径时任一路径为空都必须报错，不能被另一条掩盖。
    if ! find "${path}" -name '*.rs' -print -quit 2>/dev/null | grep -q .; then
      printf '错误：作用域内没有任何 .rs 文件：%s\n' "${path}" >&2
      return 1
    fi
  done
  return 0
}

layering() {
  local hits scope path exempt_files=0 exempt_lines=0 n
  scope_check "${LAYER_SCOPE}" || return 1
  hits=$(grep -rnE "${LAYER_PATTERN}" --exclude="${LAYER_EXCLUDE}" ${LAYER_SCOPE} 2>/dev/null || true)
  if [ -n "${hits}" ]; then
    printf '错误：命令层不得直连 db 层——应经 services::query 门面与领域服务\n' >&2
    printf '%s\n' "${hits}" >&2
    return 1
  fi
  # 不把「整文件排除」伪装成零命中：显式打印豁免文件数与实际命中行数。
  for scope in ${LAYER_SCOPE}; do
    path="${scope}/${LAYER_EXCLUDE}"
    if [ -f "${path}" ]; then
      exempt_files=$((exempt_files + 1))
      n=$(grep -cE "${LAYER_PATTERN}" "${path}" 2>/dev/null || true)
      exempt_lines=$((exempt_lines + n))
    fi
  done
  printf 'OK：越层门禁通过（命令层无 db:: / Database / rusqlite / 裸 with_conn(tx)）'
  if [ "${exempt_files}" -gt 0 ]; then
    printf '；已豁免 %s 文件 / %s 行（%s：会话存储，非命令层；批二评估下沉 core）' \
      "${exempt_files}" "${exempt_lines}" "${LAYER_EXCLUDE}"
  fi
  printf '\n'
  return 0
}

platform() {
  local rc=0 hits
  scope_check "${PLATFORM_SCOPES}" || return 1
  hits=$(grep -rnE "${PLATFORM_PATTERN}" ${PLATFORM_SCOPES} 2>/dev/null || true)
  if [ -n "${hits}" ]; then
    printf '错误：Windows 平台条件编译不得回归（纯 Web 形态只支持服务端部署）\n%s\n' "${hits}" >&2
    rc=1
  fi
  if [ -n "${PLATFORM_CONFIG}" ] && [ -e "${PLATFORM_CONFIG}" ]; then
    printf '错误：%s 不得回归\n' "${PLATFORM_CONFIG}" >&2
    rc=1
  fi
  if find . -name '*.ps1' -not -path './node_modules/*' -not -path './target/*' | grep -q .; then
    printf '错误：仓库内不得存在 Windows 专用脚本（.ps1）\n' >&2
    rc=1
  fi
  return "${rc}"
}

# ---------- 自测：守卫自身可证 ----------

selftest() {
  local bad=0 line
  # 正样本：下列写法**必须**被越层模式命中
  while IFS= read -r line; do
    if printf '%s\n' "${line}" | grep -qE "${LAYER_PATTERN}"; then
      printf '  [OK]   越层命中：%s\n' "${line}"
    else
      printf '  [FAIL] 越层漏过：%s\n' "${line}"
      bad=$((bad + 1))
    fi
  done <<'SAMPLES'
use voucher_core::db::repos::voucher_repo;
let conn = voucher_core::db::connection::open(&paths.db_file())?;
let db = Database::new(conn);
use voucher_core::db::{repos::attachment_repo, voucher_repo};
use rusqlite::Connection;
ctx.db.with_conn(|c| Ok(()))?;
core.db.with_tx(|t| Ok(()))?;
SAMPLES
  # 负样本：合法写法与注释不得误报
  while IFS= read -r line; do
    if printf '%s\n' "${line}" | grep -qE "${LAYER_PATTERN}"; then
      printf '  [FAIL] 越层误报：%s\n' "${line}"
      bad=$((bad + 1))
    else
      printf '  [OK]   越层放行：%s\n' "${line}"
    fi
  done <<'SAMPLES'
use voucher_core::services::query as qsvc;
let rows = qsvc::list(ctx.core(), &query)?;
// 命令层只经领域服务（enhance_cache / services::query），不得直连仓储
SAMPLES
  # 正样本：Windows 形态必须被平台模式命中
  while IFS= read -r line; do
    if printf '%s\n' "${line}" | grep -qE "${PLATFORM_PATTERN}"; then
      printf '  [OK]   平台命中：%s\n' "${line}"
    else
      printf '  [FAIL] 平台漏过：%s\n' "${line}"
      bad=$((bad + 1))
    fi
  done <<'SAMPLES'
#[cfg(windows)]
#[cfg(target_os = "windows")]
#[cfg(any(windows, target_os = "windows"))]
SAMPLES
  # 负样本：注释里的历史叙述（平台收窄前的实况记载）不得误报
  while IFS= read -r line; do
    if printf '%s\n' "${line}" | grep -qE "${PLATFORM_PATTERN}"; then
      printf '  [FAIL] 平台误报：%s\n' "${line}"
      bad=$((bad + 1))
    else
      printf '  [OK]   平台放行：%s\n' "${line}"
    fi
  done <<'SAMPLES'
// 历史：v0.17.0 前曾支持 Windows（MSVC / WebView2），现已移除
// 平台范围收窄：不再有 windows 专属脚本与配置
SAMPLES
  # 作用域自证：真实作用域必须通过；不存在的目录必须被拒绝（防「真空通过」）
  if scope_check "${LAYER_SCOPE}" >/dev/null 2>&1; then
    printf '  [OK]   作用域存在且非空：%s\n' "${LAYER_SCOPE}"
  else
    printf '  [FAIL] 作用域检查失败：%s\n' "${LAYER_SCOPE}"
    bad=$((bad + 1))
  fi
  if scope_check "no-such-layer-dir-$$" >/dev/null 2>&1; then
    printf '  [FAIL] 不存在的目录未被拒绝（真空通过）\n'
    bad=$((bad + 1))
  else
    printf '  [OK]   不存在的目录被拒绝\n'
  fi
  if [ "${bad}" -gt 0 ]; then
    printf '\n自测失败：%s 项与预期不符——守卫模式可能已失效，先修模式再谈通过\n' "${bad}" >&2
    return 1
  fi
  printf '\n自测通过：越层 7 命中 + 3 放行；平台 3 命中 + 2 放行；作用域 1 通过 + 1 拒绝\n'
  return 0
}

# ---------- 入口 ----------

case "${1:-}" in
  layering)
    layering
    ;;
  platform)
    platform && printf 'OK：平台范围门禁通过（无 Windows cfg / 平台配置 / .ps1）\n'
    ;;
  --selftest)
    selftest
    ;;
  *)
    printf '用法：bash scripts/guards.sh <layering|platform|--selftest>\n' >&2
    exit 2
    ;;
esac
