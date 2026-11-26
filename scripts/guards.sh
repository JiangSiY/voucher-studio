#!/usr/bin/env bash
# 仓库守卫（**单一真源**：CI 与 scripts/audit.sh 都调用本脚本）
#
# 为什么做成脚本：这两道 guard 原先在 `.github/workflows/ci.yml` 与 `scripts/audit.sh`
# 里各写了一份，而且已经漂移——audit.sh 的平台门禁漏了 `cfg(any(windows` 与
# 平台配置两项（2026-09-27 审计发现）。定义只能有一份。
#
# 用法：bash scripts/guards.sh <layering|platform|web|--selftest>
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


# ---------- Web 四门（方案 §7.4 新增） ----------

gate_err() { printf '错误：%s\n' "$*" >&2; }

# ① 越权回归：/api/asset 与 /api/download 必须登录，且只能读数据目录内的文件。
#    静态断言路由块必须出现 require_user + resolve_in_data_dir，
#    files.rs 必须 canonicalize 后 starts_with 数据目录；运行时正/负用例由
#    center-server 测试与 selftest 的注入样本共同守住。
authz_guard() {
  local root="${AUTHZ_ROOT:-.}" http files route line block
  http="${root}/crates/center-server/src/http.rs"
  files="${root}/crates/center-server/src/files.rs"
  [ -f "${http}" ] || { gate_err "越权回归门禁：缺 ${http}"; return 1; }
  [ -f "${files}" ] || { gate_err "越权回归门禁：缺 ${files}"; return 1; }
  for route in asset download; do
    line=$(grep -n "(\"GET\", \"/api/${route}\")" "${http}" | head -1 | cut -d: -f1)
    if [ -z "${line}" ]; then
      gate_err "越权回归门禁：路由 /api/${route} 不存在"
      return 1
    fi
    block=$(awk -v start="${line}" 'NR >= start { if (NR > start && $0 ~ /^[[:space:]]*\("(GET|POST)/) exit; print }' "${http}")
    if ! printf '%s\n' "${block}" | grep -q 'require_user'; then
      gate_err "越权回归门禁：/api/${route} 未调用 require_user"
      return 1
    fi
    if ! printf '%s\n' "${block}" | grep -q 'resolve_in_data_dir'; then
      gate_err "越权回归门禁：/api/${route} 未走 resolve_in_data_dir"
      return 1
    fi
  done
  grep -q 'pub fn resolve_in_data_dir' "${files}" \
    || { gate_err "越权回归门禁：files.rs 缺 resolve_in_data_dir"; return 1; }
  grep -q 'canonicalize' "${files}" \
    || { gate_err "越权回归门禁：resolve_in_data_dir 未 canonicalize"; return 1; }
  grep -q 'starts_with(&base)' "${files}" \
    || { gate_err "越权回归门禁：resolve_in_data_dir 未做数据目录前缀校验"; return 1; }
  printf 'OK：越权回归门禁通过（/api/asset、/api/download 均 require_user + 数据目录前缀校验）\n'
}

# ② 密钥后端：服务端只走 CENTER_SECRETS_FILE 的 0600 文件；备份包不得含凭据。
secrets_guard() {
  local root="${SECRETS_ROOT:-.}" crypto test plist
  crypto="${root}/crates/voucher-core/src/utils/crypto.rs"
  test="${root}/crates/voucher-core/tests/backup_flow.rs"
  plist="${root}/deploy/com.center.server.plist.in"
  for f in "${crypto}" "${test}" "${plist}"; do
    [ -f "${f}" ] || { gate_err "密钥后端门禁：缺 ${f}"; return 1; }
  done
  grep -q 'CENTER_SECRETS_FILE' "${crypto}" \
    || { gate_err "密钥后端门禁：crypto.rs 未接 CENTER_SECRETS_FILE"; return 1; }
  grep -q 'set_private_perms' "${crypto}" \
    || { gate_err "密钥后端门禁：crypto.rs 缺 set_private_perms"; return 1; }
  grep -q '0o600' "${crypto}" \
    || { gate_err "密钥后端门禁：密钥文件权限不是 0600"; return 1; }
  grep -q 'backup_zip_entries_exclude_credential_files' "${test}" \
    || { gate_err "密钥后端门禁：备份包不含凭据的用例缺失"; return 1; }
  grep -q 'keychain' "${test}" \
    || { gate_err "密钥后端门禁：备份包扫描未覆盖 keychain"; return 1; }
  grep -q '<key>CENTER_SECRETS_FILE</key>' "${plist}" \
    || { gate_err "密钥后端门禁：部署模板缺 CENTER_SECRETS_FILE"; return 1; }
  grep -q '<key>CENTER_COOKIE_SECURE</key>' "${plist}" \
    || { gate_err "密钥后端门禁：部署模板缺 CENTER_COOKIE_SECURE"; return 1; }
  printf 'OK：密钥后端门禁通过（CENTER_SECRETS_FILE 0600 + 备份包凭据扫描 + 部署模板两变量）\n'
}

# ③ 备份调度：服务端必须真正起 backup_loop，且到期判定/日志/通知/重启持久化都在。
# 只匹配「代码行」：过滤整行注释（//、/*、* 开头），再做行首锚定。
# 目的：注释掉的 spawn / 改名后的 `backup_tick_disabled` 都不能冒充有效实现。
code_has() {
  local pattern="$1" file="$2" body
  # 先落变量再匹配：管道里 grep -q 提前退出会让上游 grep 收到 SIGPIPE（141），
  # 在 pipefail 下使谓词假红/假绿（随机取决于文件大小与调度）。见挂账 #96。
  body=$(grep -vE '^[[:space:]]*(//|/\*|\*)' "${file}") || return 1
  grep -qE "${pattern}" <<<"${body}"
}

# 事件必须有真实的 `events::publish(...)` 调用（前后 3 行内出现事件名），
# 防止测试断言 `assert_eq!(ev.event, "backup:done")` 冒充生产广播。
code_event() {
  local file="$1" event="$2"
  awk -v ev="\"${event}\"" '
    { lines[NR] = $0 }
    END {
      for (i = 1; i <= NR; i++) {
        # 事件名只认两种代码形态：独立的字符串参数行，或单行 events::publish(tx, "ev", ...)。
        if (!((lines[i] ~ /^[[:space:]]*"/ || lines[i] ~ /^[[:space:]]*events::publish\(/) && index(lines[i], ev))) continue
        for (j = i - 3; j <= i + 3; j++) {
          if (j >= 1 && lines[j] ~ /^[[:space:]]*events::publish\(/) { found = 1 }
        }
      }
      exit(found ? 0 : 1)
    }' "${file}"
}

backup_guard() {
  local root="${BACKUP_ROOT:-.}" main jobs sched
  main="${root}/crates/center-server/src/main.rs"
  jobs="${root}/crates/center-server/src/jobs.rs"
  sched="${root}/crates/voucher-core/src/services/scheduler.rs"
  for f in "${main}" "${jobs}" "${sched}"; do
    [ -f "${f}" ] || { gate_err "备份调度门禁：缺 ${f}"; return 1; }
  done
  # 行首锚定 + 词边界：注释行、`backup_tick_disabled` 之类改名都不得通过。
  code_has '^[[:space:]]*tokio::spawn\(jobs::backup_loop\(' "${main}" \
    || { gate_err "备份调度门禁：main.rs 未实际 spawn jobs::backup_loop（注释/改名不算）"; return 1; }
  code_has '^[[:space:]].*jobs::graceful_backup\(' "${main}" \
    || { gate_err "备份调度门禁：main.rs 缺退出前补备份 graceful_backup"; return 1; }
  code_has '^[[:space:]]*pub const BACKUP_CHECK_SECS:' "${jobs}" \
    || { gate_err "备份调度门禁：jobs.rs 缺 5 分钟周期常量 BACKUP_CHECK_SECS"; return 1; }
  code_has '^[[:space:]]*pub fn backup_tick\(' "${jobs}" \
    || { gate_err "备份调度门禁：jobs.rs 缺可单测的 pub fn backup_tick(（改名不算）"; return 1; }
  code_event "${jobs}" "backup:done" \
    || { gate_err "备份调度门禁：缺真实的 backup:done 广播（测试断言不算）"; return 1; }
  code_event "${jobs}" "backup:failed" \
    || { gate_err "备份调度门禁：缺真实的 backup:failed 广播（测试断言不算）"; return 1; }
  code_has '^[[:space:]].*logbook::record\(' "${jobs}" \
    || { gate_err "备份调度门禁：备份结果未实际写 logbook"; return 1; }
  code_has '^[[:space:]]*fn backup_tick_runs_when_due_and_writes_logbook_and_event\(' "${jobs}" \
    || { gate_err "备份调度门禁：缺到期执行 + logbook + 事件的用例"; return 1; }
  code_has '^[[:space:]].*config_repo::get\(conn, KEY_LAST_BACKUP\)' "${sched}" \
    || { gate_err "备份调度门禁：scheduler 未实际读 KEY_LAST_BACKUP（重启后读上次时间）"; return 1; }
  code_has '^[[:space:]]*pub fn backup_due\(' "${sched}" \
    || { gate_err "备份调度门禁：scheduler 缺 pub fn backup_due("; return 1; }
  printf 'OK：备份调度门禁通过（backup_loop + backup_tick + logbook/SSE + 持久化判定；注释/改名不算）\n'
}

# ④ 门禁脚本自证：脚本自身必须保留作用域检查、四门与 selftest 入口。
selfcheck_guard() {
  local f="${SELFCHECK_FILE:-scripts/guards.sh}" marker
  [ -f "${f}" ] || { gate_err "门禁脚本自证：缺 ${f}"; return 1; }
  for marker in 'scope_check()' 'authz_guard' 'secrets_guard' 'backup_guard' 'docs_guard' 'selfcheck_guard' '--selftest)' 'Web 四门'; do
    grep -q -- "${marker}" "${f}" \
      || { gate_err "门禁脚本自证：缺标记 ${marker}"; return 1; }
  done
  grep -q 'LAYER_SCOPE="${LAYER_SCOPE:-crates/center-server/src}"' "${f}" \
    || { gate_err "门禁脚本自证：LAYER_SCOPE 默认值不是 crates/center-server/src"; return 1; }
  if grep -qE '^LAYER_SCOPE=.*src-tauri/src' "${f}"; then
    gate_err "门禁脚本自证：旧作用域 src-tauri/src 回潮"
    return 1
  fi
  printf 'OK：门禁脚本自证通过（作用域检查 + 四门 + selftest 入口俱在）\n'
}

# ⑤ 批二三个文档面的防回潮（README/AGENTS/方案正文 + 清单1 的 WPS 口径，后者是唯一真源，#108）。
#    只禁止「现行指令」；历史叙述/「已删除」「不再」等否定句放行。
docs_guard() {
  local root="${DOCS_ROOT:-.}" bad=0 hit file rest ln text f n total=0
  for f in "${root}/README.md" "${root}/AGENTS.md" "${root}/docs/开发方案-Web版.md"; do
    [ -f "${f}" ] || { gate_err "文档防回潮：缺 ${f}"; return 1; }
  done
  while IFS= read -r hit; do
    [ -n "${hit}" ] || continue
    file=${hit%%:*}; rest=${hit#*:}; ln=${rest%%:*}; text=${rest#*:}
    if ! printf '%s' "${text}" | grep -qE '→|曾写|以本句为准|改为'; then
      gate_err "文档防回潮：${file}:${ln} 仍写「一律取原图」，应改为「裁剪版优先」：${text}"
      bad=1
    fi
  done < <(grep -nE '一律取原图' "${root}/README.md" "${root}/AGENTS.md" "${root}/docs/开发方案-Web版.md" 2>/dev/null || true)
  while IFS= read -r hit; do
    [ -n "${hit}" ] || continue
    file=${hit%%:*}; rest=${hit#*:}; ln=${rest%%:*}; text=${rest#*:}
    if ! printf '%s' "${text}" | grep -qE '已删除|已退役|不再|已不需要|作废|历史|删除|退役|不要|原文|原「|原来|曾|旧|不得|均已|已无|已过时|替换为|整段删|可删|随.*删|不参与|与.*无关|改写|重写|替换|撤销|放弃|待改写|需先改|已落地|删'; then
      gate_err "文档防回潮：${file}:${ln} 仍出现桌面链/OpenCV 词：${text}"
      bad=1
    fi
  done < <(grep -nE 'package-macos\.sh|tauri build|opencv|libclang' "${root}/README.md" "${root}/AGENTS.md" "${root}/docs/开发方案-Web版.md" 2>/dev/null || true)
  local wps_files=(
    "${root}/crates/voucher-core/src/services/wps.rs"
    "${root}/crates/voucher-core/src/services/wps_p2.rs"
    "${root}/crates/voucher-core/src/services/wps_w2.rs"
    "${root}/crates/voucher-core/src/services/wps_create.rs"
    "${root}/crates/voucher-core/src/services/wps_pull.rs"
    "${root}/crates/voucher-core/src/services/wps_credentials.rs"
    "${root}/crates/voucher-core/src/services/wps_09.rs"
    "${root}/crates/voucher-core/src/services/wps_doc_guard.rs"
    "${root}/crates/voucher-core/src/services/wps_index.rs"
  )
  # #108：WPS 用例口径只认 清单1 的「N 文件 M 例（a/b/…）」这一行，脚本不再写死数字。
  # 改用例时只改清单1 一处；这里逐文件对账，文件数/单文件数/合计任一不符即报错。
  local manifest="${root}/docs/验收基线/清单1-非GUI测试映射.md"
  local mline decl_files decl_cases breakdown i=0
  mline=$(grep -oE '[0-9]+ 文件 [0-9]+ 例\*{0,2}（[0-9]+(/[0-9]+)+' "${manifest}" 2>/dev/null | head -1 || true)
  [ -n "${mline}" ] \
    || { gate_err "文档防回潮：清单1 缺 WPS 口径行「N 文件 M 例（a/b/…）」"; return 1; }
  decl_files=${mline%% 文件*}
  decl_cases=${mline#* 文件 }; decl_cases=${decl_cases%% 例*}
  breakdown=${mline#*（}; breakdown=${breakdown%）}
  local -a per_file=()
  IFS='/' read -r -a per_file <<< "${breakdown}"
  [ "${#per_file[@]}" -eq "${#wps_files[@]}" ] \
    || { gate_err "文档防回潮：清单1 WPS 口径列 ${#per_file[@]} 个单文件数，脚本检查 ${#wps_files[@]} 个文件"; return 1; }
  total=0
  for f in "${wps_files[@]}"; do
    [ -f "${f}" ] || { gate_err "文档防回潮：缺 ${f}"; return 1; }
    n=$(grep -cE '^[[:space:]]*#\[test\]' "${f}" || true)
    if [ "${n}" -ne "${per_file[$i]}" ]; then
      gate_err "文档防回潮：$(basename "${f}") 实测 ${n} 例，清单1 口径 ${per_file[$i]} 例"
      bad=1
    fi
    total=$((total + n))
    i=$((i + 1))
  done
  [ "${total}" -eq "${decl_cases}" ] \
    || { gate_err "文档防回潮：WPS 用例合计实测 ${total} 例，清单1 口径 ${decl_files} 文件 ${decl_cases} 例"; bad=1; }
  [ "${#wps_files[@]}" -eq "${decl_files}" ] \
    || { gate_err "文档防回潮：脚本检查 ${#wps_files[@]} 个 WPS 文件，清单1 口径 ${decl_files} 个"; bad=1; }
  grep -q '裁剪版优先' "${root}/docs/开发方案-Web版.md" \
    || { gate_err "文档防回潮：方案正文未写「裁剪版优先」"; bad=1; }
  [ "${bad}" -eq 0 ] || return 1
  printf 'OK：文档防回潮通过（裁剪版优先 / 桌面链与 OpenCV 仅历史叙述 / WPS %s 文件 %s 例，口径取自清单1）\n' "${decl_files}" "${decl_cases}"
}

# ---------- 自测：守卫自身可证 ----------


# Web 四门的注入/撤销两段自证：真实文件通过；最小改动后必须报错。
web_gate_selftest() {
  local tmp bad=0
  tmp=$(mktemp -d "${TMPDIR:-/tmp}/guards-web.XXXXXX")
  mkdir -p \
    "${tmp}/authz/crates/center-server/src" \
    "${tmp}/secrets/crates/voucher-core/src/utils" \
    "${tmp}/secrets/crates/voucher-core/tests" \
    "${tmp}/secrets/deploy" \
    "${tmp}/backup/crates/center-server/src" \
    "${tmp}/backup/crates/voucher-core/src/services" \
    "${tmp}/backup-comment/crates/center-server/src" \
    "${tmp}/backup-comment/crates/voucher-core/src/services" \
    "${tmp}/backup-rename/crates/center-server/src" \
    "${tmp}/backup-rename/crates/voucher-core/src/services" \
    "${tmp}/selfcheck" \
    "${tmp}/docs/docs/验收基线" \
    "${tmp}/docs/crates/voucher-core/src/services"
  cp crates/center-server/src/http.rs crates/center-server/src/files.rs "${tmp}/authz/crates/center-server/src/"
  cp crates/voucher-core/src/utils/crypto.rs "${tmp}/secrets/crates/voucher-core/src/utils/"
  cp crates/voucher-core/tests/backup_flow.rs "${tmp}/secrets/crates/voucher-core/tests/"
  cp deploy/com.center.server.plist.in "${tmp}/secrets/deploy/"
  cp crates/center-server/src/main.rs crates/center-server/src/jobs.rs "${tmp}/backup/crates/center-server/src/"
  cp crates/voucher-core/src/services/scheduler.rs "${tmp}/backup/crates/voucher-core/src/services/"
  cp crates/center-server/src/main.rs crates/center-server/src/jobs.rs "${tmp}/backup-comment/crates/center-server/src/"
  cp crates/voucher-core/src/services/scheduler.rs "${tmp}/backup-comment/crates/voucher-core/src/services/"
  cp crates/center-server/src/main.rs crates/center-server/src/jobs.rs "${tmp}/backup-rename/crates/center-server/src/"
  cp crates/voucher-core/src/services/scheduler.rs "${tmp}/backup-rename/crates/voucher-core/src/services/"
  cp scripts/guards.sh "${tmp}/selfcheck/guards.sh"
  cp crates/voucher-core/src/services/wps*.rs "${tmp}/docs/crates/voucher-core/src/services/"
  cp docs/验收基线/清单1-非GUI测试映射.md "${tmp}/docs/docs/验收基线/"

  python3 - "${tmp}/authz/crates/center-server/src/http.rs" <<'PY_INJECT_AUTHZ'
import sys
p = sys.argv[1]
s = open(p, encoding="utf-8").read()
i = s.index('("GET", "/api/asset")')
j = s.index('("GET", "/api/download")', i)
block = s[i:j].replace('require_user(&st, &headers)?;', '', 1)
open(p, "w", encoding="utf-8").write(s[:i] + block + s[j:])
PY_INJECT_AUTHZ
  python3 - "${tmp}/secrets/crates/voucher-core/src/utils/crypto.rs" <<'PY_INJECT_SECRETS'
import sys
p = sys.argv[1]
s = open(p, encoding="utf-8").read().replace("0o600", "0o644")
open(p, "w", encoding="utf-8").write(s)
PY_INJECT_SECRETS
  python3 - "${tmp}/backup/crates/center-server/src/main.rs" <<'PY_INJECT_BACKUP'
import sys
p = sys.argv[1]
lines = [ln for ln in open(p, encoding="utf-8") if "jobs::backup_loop" not in ln]
open(p, "w", encoding="utf-8").writelines(lines)
PY_INJECT_BACKUP
  python3 - "${tmp}/backup-comment/crates/center-server/src/main.rs" <<'PY_INJECT_BACKUP_COMMENT'
import sys
p = sys.argv[1]
s = open(p, encoding="utf-8").read()
s = s.replace(
    "    tokio::spawn(jobs::backup_loop(state.ctx.clone(), events.clone()));",
    "    // tokio::spawn(jobs::backup_loop(state.ctx.clone(), events.clone()));",
)
open(p, "w", encoding="utf-8").write(s)
PY_INJECT_BACKUP_COMMENT
  python3 - "${tmp}/backup-rename/crates/center-server/src/jobs.rs" <<'PY_INJECT_BACKUP_RENAME'
import sys
p = sys.argv[1]
s = open(p, encoding="utf-8").read()
s = s.replace("pub fn backup_tick(ctx: &CoreContext", "pub fn backup_tick_disabled(ctx: &CoreContext", 1)
open(p, "w", encoding="utf-8").write(s)
PY_INJECT_BACKUP_RENAME
  python3 - "${tmp}/selfcheck/guards.sh" <<'PY_INJECT_SELF'
import sys
p = sys.argv[1]
s = open(p, encoding="utf-8").read().replace(
    'LAYER_SCOPE="${LAYER_SCOPE:-crates/center-server/src}"',
    'LAYER_SCOPE="${LAYER_SCOPE:-src-tauri/src}"',
)
open(p, "w", encoding="utf-8").write(s)
PY_INJECT_SELF
  printf 'bash package-macos.sh\n' > "${tmp}/docs/README.md"
  printf '# AGENTS\n' > "${tmp}/docs/AGENTS.md"
  printf '执行顺序：一律取原图。\n' > "${tmp}/docs/docs/开发方案-Web版.md"
  printf '# 清单1\n' > "${tmp}/docs/docs/验收基线/清单1-非GUI测试映射.md"

  _expect_fail() {
    local label="$1" var="$2" value="$3" gate="$4"
    if ( export "${var}=${value}"; "${gate}" ) >/dev/null 2>&1; then
      printf '  [FAIL] %s：注入违规未被拒绝\n' "${label}"
      bad=$((bad + 1))
    else
      printf '  [OK]   %s：注入违规被拒绝\n' "${label}"
    fi
  }
  _expect_pass() {
    local label="$1" var="$2" value="$3" gate="$4"
    if ( export "${var}=${value}"; "${gate}" ) >/dev/null 2>&1; then
      printf '  [OK]   %s：撤销后通过\n' "${label}"
    else
      printf '  [FAIL] %s：撤销后仍报错\n' "${label}"
      bad=$((bad + 1))
    fi
  }

  _expect_fail "越权回归" AUTHZ_ROOT "${tmp}/authz" authz_guard
  _expect_pass "越权回归" AUTHZ_ROOT "." authz_guard
  _expect_fail "密钥后端" SECRETS_ROOT "${tmp}/secrets" secrets_guard
  _expect_pass "密钥后端" SECRETS_ROOT "." secrets_guard
  _expect_fail "备份调度-删行" BACKUP_ROOT "${tmp}/backup" backup_guard
  _expect_pass "备份调度-删行" BACKUP_ROOT "." backup_guard
  _expect_fail "备份调度-注释 spawn" BACKUP_ROOT "${tmp}/backup-comment" backup_guard
  _expect_pass "备份调度-注释 spawn" BACKUP_ROOT "." backup_guard
  _expect_fail "备份调度-改名 backup_tick" BACKUP_ROOT "${tmp}/backup-rename" backup_guard
  _expect_pass "备份调度-改名 backup_tick" BACKUP_ROOT "." backup_guard
  _expect_fail "门禁脚本自证" SELFCHECK_FILE "${tmp}/selfcheck/guards.sh" selfcheck_guard
  _expect_pass "门禁脚本自证" SELFCHECK_FILE "scripts/guards.sh" selfcheck_guard
  _expect_fail "文档防回潮" DOCS_ROOT "${tmp}/docs" docs_guard
  _expect_pass "文档防回潮" DOCS_ROOT "." docs_guard

  rm -rf "${tmp}"
  if [ "${bad}" -gt 0 ]; then
    printf 'Web 四门自测失败：%s 项\n' "${bad}" >&2
    return 1
  fi
  printf 'Web 四门自测通过：4 门 + 文档防回潮；备份调度 3 段（删行/注释 spawn/改名 backup_tick）各 1 次注入拒绝 + 1 次撤销通过，其余各 1+1\n'
  return 0
}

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
  if ! web_gate_selftest; then
    bad=$((bad + 1))
  fi
  if [ "${bad}" -gt 0 ]; then
    printf '\n自测失败：%s 项与预期不符——守卫模式可能已失效，先修模式再谈通过\n' "${bad}" >&2
    return 1
  fi
  printf '\n自测通过：越层 7 命中 + 3 放行；平台 3 命中 + 2 放行；作用域 1 通过 + 1 拒绝；Web 四门 6 注入拒绝 + 6 撤销通过（备份调度 3+3）；文档三面 1 注入拒绝 + 1 撤销通过\n'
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
  web)
    rc=0
    authz_guard || rc=1
    secrets_guard || rc=1
    backup_guard || rc=1
    docs_guard || rc=1
    selfcheck_guard || rc=1
    [ "${rc}" -eq 0 ] && printf 'OK：Web 四门 + 文档防回潮全部通过\n'
    exit "${rc}"
    ;;
  --selftest)
    selftest
    ;;
  *)
    printf '用法：bash scripts/guards.sh <layering|platform|web|--selftest>\n' >&2
    exit 2
    ;;
esac
