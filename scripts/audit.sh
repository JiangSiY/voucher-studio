#!/usr/bin/env bash
# 审计自动检查（对应 docs/审计指南.md §3.1）
#
# 只做"能自动且稳定"的检查；判断类（口径语义等价、a11y 实感、依赖策略、性能）留给人工。
# 输出分节摘要：[OK] / [WARN] / [FAIL] + 计数。默认始终退出 0（便于本地看全貌）；
# 加 `--strict` 时出现 FAIL 则退出码 1（便于后续接 CI）。
#
# 用法：bash scripts/audit.sh [--strict] [--fast] [--deps]
#   --fast  跳过门禁（前端五门 + Rust 三门），只跑静态检查（本地迭代用）
#   --deps  额外跑依赖漏洞扫描（cargo audit / npm audit --omit=dev；需网络与工具，
#           默认**不跑**——避免离线环境把它变成长期 WARN 噪声）
#
# 硬失败（t74）：第 3 节「用例数三处口径」不看 --strict —— 数字漂移时直接 exit 1。
# 背景：P4 这一轮三处用例数漂了四次（t50/t56/t66/t73 各人工对齐一次），根因就是
# 这项检查原来只 WARN：改了代码忘改文档数字，照样能提交、照样「自动检查无 FAIL」。
set -uo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "${REPO_ROOT}"

STRICT=0
FAST=0
DEPS=0
for arg in "$@"; do
  case "${arg}" in
    --strict) STRICT=1 ;;
    --fast) FAST=1 ;;
    --deps) DEPS=1 ;;
    *) echo "未知参数：${arg}（可用：--strict / --fast / --deps）" >&2; exit 2 ;;
  esac
done

FAILS=0
WARNS=0
# 用例数口径不一致的条数：出现即硬失败（与 --strict 无关，见文件头）。
COUNT_FAILS=0
ok()   { printf '  [OK]   %s\n' "$1"; }
warn() { printf '  [WARN] %s\n' "$1"; WARNS=$((WARNS + 1)); }
fail() { printf '  [FAIL] %s\n' "$1"; FAILS=$((FAILS + 1)); }
# 计数漂移专用：同时计入 FAILS（汇总/--strict 可见）与 COUNT_FAILS（强制 exit 1）。
count_fail() { printf '  [FAIL] %s\n' "$1"; FAILS=$((FAILS + 1)); COUNT_FAILS=$((COUNT_FAILS + 1)); }
section() { printf '\n=== %s ===\n' "$1"; }

# ---------- 1. 门禁复用 ----------
if [ "${FAST}" -eq 0 ]; then
  section "1. 门禁（前端五门 + Rust 三门 + 两道 grep 守卫）"
  if npm run typecheck >/dev/null 2>&1 && npm run lint >/dev/null 2>&1 \
     && npm run format:check >/dev/null 2>&1 \
     && npm run test >/dev/null 2>&1 && npm run build >/dev/null 2>&1; then
    ok "前端五门通过（typecheck / lint / format:check / test / build）"
  else
    fail "前端五门未通过（分别跑 npm run typecheck / lint / format:check / test / build 看详情）"
  fi
  # shellcheck disable=SC1090
  [ -f "${HOME}/.cargo/env" ] && . "${HOME}/.cargo/env"
  if cargo fmt --all --check >/dev/null 2>&1; then ok "cargo fmt --check"; else fail "cargo fmt --check 失败"; fi
  if cargo clippy --workspace --all-targets -- -D warnings >/dev/null 2>&1; then
    ok "cargo clippy -D warnings"
  else
    fail "cargo clippy -D warnings 未通过"
  fi
  # 无图形会话时 macOS Keychain 读写会阻塞（服务端生产路径本就由
  # CENTER_SECRETS_FILE 切文件后端）；审计用临时文件后端，并串行执行，
  # 避免多个测试并发写同一个凭据文件。
  AUDIT_SECRETS_FILE="$(mktemp "${TMPDIR:-/tmp}/voucher-audit-secrets.XXXXXX")"
  printf '{}' >"${AUDIT_SECRETS_FILE}"
  if CENTER_SECRETS_FILE="${AUDIT_SECRETS_FILE}" \
     cargo test --workspace --no-fail-fast -- --include-ignored --test-threads=1 >/dev/null 2>&1; then
    ok "cargo test --workspace（含 #[ignore]，文件凭据后端）"
  else
    fail "cargo test 未通过"
  fi
  rm -f "${AUDIT_SECRETS_FILE}"
else
  section "1. 门禁（--fast：已跳过）"
  warn "跳过门禁（--fast）"
fi

section "2. Web 四门 + 两道 grep 门禁（scripts/guards.sh 单一真源，CI 同源）"
# 守卫定义只在 scripts/guards.sh 一处（此前 CI 与本脚本各一份且已漂移）
if bash scripts/guards.sh layering >/dev/null 2>&1; then
  ok "越层门禁（命令层无 db:: / Database / rusqlite / 裸 with_conn(tx)）"
else
  fail "越层门禁：命令层出现 db 层直连（含 db::connection::open、Database::new、db::{…}、rusqlite 四种历史盲区）"
fi
if bash scripts/guards.sh platform >/dev/null 2>&1; then
  ok "平台范围门禁（仅 macOS：无 Windows cfg / 平台配置 / .ps1）"
else
  fail "平台门禁：Windows 条件编译、平台配置或 .ps1 回归"
fi
if bash scripts/guards.sh web >/dev/null 2>&1; then
  ok "Web 四门 + 文档防回潮（越权回归 / 密钥后端 / 备份调度 / 脚本自证 / 裁剪版优先 / WPS 用例数取自清单1）"
else
  fail "Web 四门失败：跑 bash scripts/guards.sh web 看是哪一条"
fi
# 守卫自身可证：合成样本必须命中（正向），注释类历史叙述必须放行（反向）
if bash scripts/guards.sh --selftest >/dev/null 2>&1; then
  ok "守卫自测（越层 7+3、平台 3+2、作用域 1+1、Web 四门与文档防回潮各 1 注入 + 1 撤销）"
else
  fail "守卫自测失败：模式可能已失效——跑 bash scripts/guards.sh --selftest 看是哪条"
fi

# ---------- 3. 用例数三处口径 ----------
section "3. 用例数三处口径（README / 清单1 / 开发日志）"
# Rust：单元 = crates/voucher-core/src 里的 #[test]；集成 = crates/voucher-core/tests
RUST_UNIT=$(grep -rhoE '#\[test\]' crates/voucher-core/src | wc -l | tr -d ' ')
RUST_INTEG=$(grep -rhoE '#\[test\]' crates/voucher-core/tests | wc -l | tr -d ' ')
RUST_TOTAL=$((RUST_UNIT + RUST_INTEG))
# 前端：vitest **实测**（`--reporter=json`）。
# 为什么不用 grep `it(`：有动态生成用例（`for … { it(…) }`），静态计数会与实测脱节，
# 文档又要求写实测值（AGENTS.md 文档纪律第 3 条）。
#
# **CI 注意**：本脚本也进 `.github/workflows/ci.yml` 的 rust job（不装 node_modules）。
# 那里既不该让 npx 去网上临时装 vitest，也不能把「静态参考值」当成实测去硬拦——
# 所以 FE_MEASURED=0 时前端这一段只 WARN，Rust 三处计数照旧硬拦（那是过去漂四次的地方）。
FE_JSON="$(mktemp -t audit-fe)"
FE_FILES=""
FE_TESTS=""
FE_MEASURED=0
if command -v npx >/dev/null 2>&1 && [ -d node_modules ] \
   && npx vitest run --reporter=json --outputFile="${FE_JSON}" >/dev/null 2>&1 && [ -s "${FE_JSON}" ]; then
  FE_NUMS="$(node -e 'const fs = require("fs"); const r = JSON.parse(fs.readFileSync(process.argv[1], "utf8")); console.log(`${r.testResults.length} ${r.numTotalTests}`)' "${FE_JSON}" 2>/dev/null)"
  FE_FILES="${FE_NUMS%% *}"
  FE_TESTS="${FE_NUMS##* }"
  [ -n "${FE_TESTS}" ] && [ -n "${FE_FILES}" ] && FE_MEASURED=1
fi
rm -f "${FE_JSON}"
if [ "${FE_MEASURED}" -eq 0 ]; then
  FE_FILES=$(find src -name '*.test.ts' | wc -l | tr -d ' ')
  FE_TESTS=$(grep -rhoE '^\s*(it|test)\(' src --include='*.test.ts' | wc -l | tr -d ' ')
  warn "vitest 实测不可用（未装 node_modules 或无 npx），前端用例数退回静态参考；本轮不据此拦门禁"
fi

if [ "${FE_MEASURED}" -eq 1 ]; then FE_LABEL="vitest 实测"; else FE_LABEL="静态参考，未实测"; fi
printf '  实测：Rust %s（单元 %s + 集成 %s）；前端 %s 文件 %s 用例（%s）\n' \
  "${RUST_TOTAL}" "${RUST_UNIT}" "${RUST_INTEG}" "${FE_FILES}" "${FE_TESTS}" "${FE_LABEL}"

# ---- 判定口径（t74 定死，别再改回 WARN）----
# 单一数据源 = **本脚本能确定性算出来的实测值**：
#   Rust：`crates/voucher-core/src` + `crates/voucher-core/tests` 里 `#[test]` 的静态条数
#         （与 `cargo test` 实跑一致：`--lib` 344 + `--tests` 606 含 2 ignored = 608；
#          用静态而不是实跑，是因为 audit 不该为了数数字再跑一遍全量测试，几分钟代价）
#   前端：`npx vitest --reporter=json` 的实测（拿不到时才退回静态，此时**不拦**，只 WARN）
# 文档**跟随**实测：三处（README 首个「共 N 用例」/ 清单1 首个「测试 **N 个…**」/
# 开发日志最后一个「voucher-core **N」）必须各自等于实测；缺失锚点同样算漂移。
# 漂移 = [FAIL] + exit 1（不看 --strict）；[OK] 时与旧版一致，WARN 数不变。
README_N=$(grep -oE '共 [0-9]+ 用例' README.md | head -1 | grep -oE '[0-9]+' | head -1 || echo "")
# 现行注记可能写作「测试 **421 个（含 1 例挂账失败 #65）**」，
# 后面的历史注记仍有 410/401 等数字；必须取当前注记里的 421，而不是第一处「**N 个**」。
Q1_N=$(grep -oE '测试 \*\*[0-9]+ 个[^*]*\*\*' docs/验收基线/清单1-非GUI测试映射.md | head -1 | grep -oE '[0-9]+' | head -1 || echo "")
LOG_N=$(grep -oE 'voucher-core \*\*[0-9]+' docs/开发日志.md | tail -1 | grep -oE '[0-9]+' || echo "")
RUST_CORE=$((RUST_UNIT + RUST_INTEG))

# 漂移时统一给一条「怎么改」的指引：指名道姓到文件 + 锚点写法 + 要写成的数字。
count_fix_hint() {
  printf '         怎么改：把下列三处都改成 %s（实测 = 单元 %s + 集成 %s）——\n' \
    "${RUST_CORE}" "${RUST_UNIT}" "${RUST_INTEG}"
  printf '           ① README.md 首个「共 N 用例」→ 共 %s 用例\n' "${RUST_CORE}"
  printf '           ② docs/验收基线/清单1-非GUI测试映射.md 首个「测试 **N 个**」→ 测试 **%s 个**\n' "${RUST_CORE}"
  printf '           ③ docs/开发日志.md 最新一笔里的「voucher-core **N」→ voucher-core **%s\n' "${RUST_CORE}"
  printf '         注意：清单1/开发日志里还有历史数字，只改「首个/最新一笔」那处；改完重跑 audit。\n'
}

check_rust_count() {
  # $1=来源名  $2=读到的数字（空=锚点缺失）  $3=改哪个文件的哪个锚点
  local name="$1" got="$2" anchor="$3"
  if [ -z "${got}" ]; then
    count_fail "${name} 找不到用例数锚点（${anchor}）——锚点被删/改写了，无法核对，按漂移处理"
    count_fix_hint
  elif [ "${got}" = "${RUST_CORE}" ]; then
    ok "${name} 与实测一致（${got}）"
  else
    # 10# 防止 "0608" 之类被当成八进制
    count_fail "${name} 写 ${got}（${anchor}），实测 voucher-core ${RUST_CORE} = 单元 ${RUST_UNIT} + 集成 ${RUST_INTEG}；差 $((10#${got} - RUST_CORE))"
    count_fix_hint
  fi
}

check_rust_count "README" "${README_N}" "README.md 首个「共 N 用例」"
check_rust_count "清单1" "${Q1_N}" "docs/验收基线/清单1-非GUI测试映射.md 首个「测试 **N 个」"
check_rust_count "开发日志" "${LOG_N}" "docs/开发日志.md 最后一个「voucher-core **N」"

FE_DOC=$(grep -oE '前端[^*]*\*\*[0-9]+ 文件 [0-9]+ 用例\*\*' docs/验收基线/清单1-非GUI测试映射.md | head -1 || echo "")
if [ -z "${FE_DOC}" ]; then
  if [ "${FE_MEASURED}" -eq 1 ]; then
    count_fail "清单1 找不到前端用例锚点「前端 **N 文件 M 用例**」，无法核对实测 ${FE_FILES} 文件 ${FE_TESTS} 用例"
    printf '         怎么改：在 docs/验收基线/清单1-非GUI测试映射.md 顶部注记写「前端 **%s 文件 %s 用例**」\n' "${FE_FILES}" "${FE_TESTS}"
  else
    warn "清单1 未记录前端用例数（vitest 实测也不可用，本轮不拦）"
  fi
else
  DOC_F=$(echo "${FE_DOC}" | grep -oE '[0-9]+ 文件' | grep -oE '[0-9]+')
  DOC_T=$(echo "${FE_DOC}" | grep -oE '[0-9]+ 用例' | grep -oE '[0-9]+')
  if [ "${FE_MEASURED}" -eq 0 ]; then
    # 拿不到实测就不拦（离线/未装 node_modules 时不该把门禁卡死），但要让人知道「这次没核对」。
    warn "清单1 写前端 ${DOC_F} 文件 ${DOC_T} 用例；vitest 实测不可用（静态参考 ${FE_FILES} 文件 ${FE_TESTS} 用例），无法核对（未拦）"
  elif [ "${DOC_F}" = "${FE_FILES}" ] && [ "${DOC_T}" = "${FE_TESTS}" ]; then
    ok "清单1 前端用例数与实测一致（${FE_FILES} 文件 ${FE_TESTS} 用例）"
  else
    count_fail "清单1 前端写 ${DOC_F} 文件 ${DOC_T} 用例，实测 ${FE_FILES} 文件 ${FE_TESTS} 用例"
    printf '         怎么改：把 docs/验收基线/清单1-非GUI测试映射.md 首个「前端 **N 文件 M 用例**」改成「前端 **%s 文件 %s 用例**」\n' "${FE_FILES}" "${FE_TESTS}"
  fi
fi

# README 顶部的前端锚点也必须与清单1 一致：只比两个文档里的数字，
# 不看 vitest 实测——所以没装 node_modules 时这条照样生效（清单1 是前端计数的单一数据源，README 是门面）。
# 两边都取「首个匹配 + head -1」，历史节里的旧数字（423/430/431…）不会参与。
FE_README=$(grep -oE '前端[^*]*\*\*[0-9]+ 文件 [0-9]+ 用例\*\*' README.md | head -1 || echo "")
if [ -z "${FE_README}" ]; then
  count_fail "README 找不到前端口径锚点「前端 **N 文件 M 用例**」——README 与清单1 的计数一致性无法核对，按漂移处理"
  printf '         怎么改：在 README.md 顶部注记写「前端 **%s 文件 %s 用例**」（与清单1 首个锚点一致）\n' "${FE_FILES}" "${FE_TESTS}"
elif [ -z "${FE_DOC}" ]; then
  # 清单1 缺锚点时上面那条已按实测/FE_MEASURED 处理过，这里只提示无法比对，不重复记一次失败。
  warn "README 有前端锚点（${FE_README}），但清单1 首个锚点缺失，无法比对（见上一条）"
else
  RD_F=$(echo "${FE_README}" | grep -oE '[0-9]+ 文件' | grep -oE '[0-9]+')
  RD_T=$(echo "${FE_README}" | grep -oE '[0-9]+ 用例' | grep -oE '[0-9]+')
  if [ "${RD_F}" = "${DOC_F}" ] && [ "${RD_T}" = "${DOC_T}" ]; then
    ok "README 与清单1 的前端用例数一致（${RD_F} 文件 ${RD_T} 用例）"
  else
    count_fail "README 写 ${RD_F} 文件 ${RD_T} 用例，清单1 写 ${DOC_F} 文件 ${DOC_T} 用例——两处必须逐字一致"
    printf '         怎么改：把 README.md 首个「前端 **N 文件 M 用例**」改成与清单1 一致的「前端 **%s 文件 %s 用例**」；改完重跑 audit\n' "${DOC_F}" "${DOC_T}"
  fi
fi

# ---------- 4. 生产代码危险模式 ----------
section "4. 生产代码危险模式（Rust）"

# 4.1 生产 unwrap/expect：按 #[cfg(test)] 行切分（只统计测试模块之前的代码）
prod_unwrap=0
while IFS= read -r f; do
  cut=$(grep -n '#\[cfg(test)\]' "${f}" | head -1 | cut -d: -f1)
  [ -z "${cut}" ] && cut=$(( $(wc -l < "${f}") + 1 ))
  n=$(head -n $((cut - 1)) "${f}" | grep -cE '\.unwrap\(\)|\.expect\(' || true)
  prod_unwrap=$((prod_unwrap + n))
done < <(find crates/voucher-core/src -name '*.rs')
# 基线：批一删壳后桌面壳的启动 expect 随目录退役，生产 unwrap/expect 基线降为 **0**。
# 超出基线即视为回归，需逐处复核。
if [ "${prod_unwrap}" -le 0 ]; then
  ok "生产 unwrap/expect 共 ${prod_unwrap} 处（基线 0：壳退役后无保留项）"
else
  warn "生产 unwrap/expect 共 ${prod_unwrap} 处（超出基线 0，逐处复核是否可消除）"
fi

n=$(grep -rcE '\bpanic!\(' crates/voucher-core/src 2>/dev/null | awk -F: '{s+=$2} END {print s+0}')
[ "${n}" -le 1 ] && ok "panic! 共 ${n} 处" || warn "panic! 共 ${n} 处（应在测试或不可达分支）"

n=$(grep -rcE '\bunsafe\b' crates/voucher-core/src 2>/dev/null | awk -F: '{s+=$2} END {print s+0}')
printf '  [OK]   unsafe 共 %s 处（逐处需有注释说明安全性）\n' "${n}"

n=$(grep -rcE 'unwrap_or_default\(' crates/voucher-core/src 2>/dev/null | awk -F: '{s+=$2} END {print s+0}')
warn "unwrap_or_default 共 ${n} 处（静默容错：确认是「有意」还是「掩盖损坏」）"

n=$(grep -rcE 'format!\("[^"]*(SELECT|INSERT|UPDATE|DELETE)' crates/voucher-core/src 2>/dev/null | awk -F: '{s+=$2} END {print s+0}')
[ "${n}" -le 20 ] && ok "SQL format! 拼接 ${n} 处（需逐处确认只拼结构、不拼用户输入）" || warn "SQL format! 拼接 ${n} 处"

# ---------- 5. 前端健壮性 ----------
section "5. 前端健壮性"
# 计数两个数字：① 完全空的 catch 块；② 有内容但**没有任何日志/重抛**的（"静默吞掉"，须有注释说明为何可吞）
read -r silent empty_catch <<<"$(python3 - <<'PYEOF'
import pathlib, re
silent = 0
empty = 0
for p in pathlib.Path("src").rglob("*"):
    if not p.is_file() or p.suffix not in (".ts", ".vue") or "__tests__" in str(p):
        continue
    s = p.read_text(encoding="utf-8")
    for m in re.finditer(r"catch\s*(?:\([^)]*\))?\s*\{", s):
        end = s.find("}", m.end())
        if end < 0:
            continue
        body = s[m.end():end]
        if body.strip() == "":
            empty += 1
            silent += 1
        elif not re.search(r"log|console|toast|throw|warn\(|error\(", body):
            silent += 1
print(silent, empty)
PYEOF
)"
if [ "${empty_catch}" -eq 0 ] && [ "${silent}" -le 20 ]; then
  ok "catch 块：完全空 ${empty_catch} 处；无日志/重抛（静默）${silent} 处——逐个确认「有注释说明为何可吞」"
else
  warn "catch 块：完全空 ${empty_catch} 处（应为 0）；静默 ${silent} 处——需逐个确认"
fi

n=$(grep -rnE 'as any|@ts-ignore|@ts-expect-error' src --include='*.vue' --include='*.ts' | grep -v '__tests__' | wc -l | tr -d ' ')
[ "${n}" -le 2 ] && ok "as any / @ts-ignore 共 ${n} 处" || warn "as any / @ts-ignore 共 ${n} 处"

n=$(grep -rcE 'v-html' src --include='*.vue' | awk -F: '{s+=$2} END {print s+0}')
[ "${n}" -le 2 ] && ok "v-html 共 ${n} 处（须为受控内容）" || warn "v-html 共 ${n} 处"

n=$(grep -rn 'invoke(' src --include='*.vue' --include='*.ts' | grep -v 'src/api/client.ts' | grep -v '__tests__' | wc -l | tr -d ' ')
[ "${n}" -eq 0 ] && ok "无页面绕过 api 封装直接 invoke" || fail "有 ${n} 处绕过 api 封装直接 invoke"

# 反模式：把后端下发的附件目录**再拼一次路径**（本项目明令禁止；类型字段声明不算）
n=$(grep -rnE 'attachmentsDir' src --include='*.vue' --include='*.ts' \
    | grep -v '__tests__' \
    | grep -vE ':[0-9]+:[[:space:]]*attachmentsDir:' \
    | grep -cE '\$\{attachmentsDir|attachmentsDir\s*\+|\+\s*attachmentsDir' || true)
[ "${n}" -eq 0 ] && ok "前端未自行拼附件路径（必须用后端下发的 fileAbs/enhancedAbs）" || fail "发现 ${n} 处自行拼路径"

# ---------- 6. 契约守卫存在性 ----------
section "6. 契约守卫存在性"
EXPECTED_GUARDS=(
  "src/api/__tests__/invoke-contract.test.ts:前后端 invoke 名一致"
  "src/__tests__/config-defaults.test.ts:配置默认值双端对齐"
  "src/__tests__/tokenContract.test.ts:CSS 令牌引用有定义"
  "src/__tests__/assetScopeContract.test.ts:附件 scope 与不得自拼路径"
  "src/pages/__tests__/dataPageContract.test.ts:下钻 query 参数必须被 /data 页读取"
  "src/__tests__/controlSizeContract.test.ts:控件尺寸统一走令牌"
  "src/__tests__/iaContract.test.ts:信息架构与拖动区"
  "src/pages/__tests__/dataPageContract.test.ts:数据页真实化与新建条目"
  "src/__tests__/registrationContract.test.ts:全量路由登记（router↔侧栏↔面板）"
  "scripts/guards.sh:Web 四门 + 两道 grep 门禁的单一真源（layering/platform/web/--selftest）"
)
for item in "${EXPECTED_GUARDS[@]}"; do
  f="${item%%:*}"; desc="${item#*:}"
  [ -f "${f}" ] && ok "守卫在：${desc}" || fail "守卫缺失：${desc}（${f}）"
done

# ---------- 7. 文档纪律抽查 ----------
section "7. 文档纪律抽查"
# 7.1 最新 bump 提交是否有开发日志条目
# 只扫标题：--grep 会连提交正文一起命中（正文里提到 bump 的文档提交会被误当成 bump 提交）
last_bump=$(git log --format='%h %s' 2>/dev/null | awk '/bump/ && /[0-9]+\.[0-9]+\.[0-9]+/ {print; exit}' || true)
if [ -n "${last_bump}" ]; then
  ver=$(printf '%s' "${last_bump}" | grep -oE '[0-9]+\.[0-9]+\.[0-9]+' | head -1)
  if [ -z "${ver}" ]; then
    warn "最近一笔 bump 提交标题里没解析出版本号：${last_bump}"
  elif grep -q "v${ver}" docs/开发日志.md; then
    ok "bump ${ver} 有对应开发日志条目"
  else
    fail "bump ${ver} 无开发日志条目（违反 AGENTS.md 开发日志纪律①）"
  fi
fi
# 7.2 注释时效：过期措辞扫描（命中需人工确认是否已实装）
# 排除「审计已登记」的待补项（那是合法挂账；未登记的才算注释漂移）
stale=$(grep -rnE '(待补|尚未实装|下一步待做|未实装)' src --include='*.vue' --include='*.ts' \
  | grep -v '__tests__' | grep -v '审计' | wc -l | tr -d ' ')
if [ "${stale}" -eq 0 ]; then ok "无「待补/未实装」类过期措辞"; else warn "有 ${stale} 处「待补/未实装」措辞，需确认是否已过期"; fi
# 7.3 挂账表条目数
n=$(awk '/^# 三、当前挂账/{f=1} f' docs/开发日志.md | grep -cE '^\| [0-9]+ \|' || true)
printf '  [OK]   挂账表条目数：%s（新发现应登记为下一条）\n' "${n}"
# 7.4 快照类文档是否只有头部注记（正文不该改动：只查是否有注记块）
# 用 glob 覆盖全部 docs/voucher-studio-*.md（含新出的审计报告），不再写死清单
for f in docs/voucher-studio-*.md; do
  [ -f "${f}" ] || continue
  if head -20 "${f}" | grep -qE '^> .*(校正注记|平台范围注记|时点快照|审计报告)'; then
    ok "快照有头部注记：$(basename "${f}")"
  else
    warn "快照未见头部注记：$(basename "${f}")"
  fi
done

# ---------- 8. 依赖漏洞扫描（可选，--deps 启用） ----------
if [ "${DEPS}" -eq 1 ]; then
  section "8. 依赖漏洞扫描（--deps）"
  # Rust：cargo-audit 需要联网拉 RustSec advisory DB；未安装则提示装法，不计 WARN
  if command -v cargo-audit >/dev/null 2>&1; then
    if out=$(cargo audit 2>&1); then
      ok "cargo audit：未发现已知漏洞"
    else
      warn "cargo audit 有输出（需人工判断是否影响本项目）：$(printf '%s' "${out}" | tail -3 | tr '\n' ' ')"
    fi
  else
    ok "cargo audit 未安装（装法：cargo install cargo-audit --locked；CI 侧由 rustsec/audit-check 覆盖）"
  fi
  # 前端：只看生产依赖（开发链路的告警不进来）
  if command -v npm >/dev/null 2>&1; then
    if out=$(npm audit --omit=dev 2>&1); then
      ok "npm audit --omit=dev：未发现生产依赖漏洞"
    else
      warn "npm audit --omit=dev 有输出（同上，需人工判断）：$(printf '%s' "${out}" | tail -3 | tr '\n' ' ')"
    fi
  else
    ok "npm 不可用，跳过前端依赖扫描"
  fi
else
  section "8. 依赖漏洞扫描（未启用）"
  ok "未启用（加 --deps 运行；CI 侧由 deps-audit job 非阻塞覆盖）"
fi

# ---------- 9. 平台与打包抽查 ----------
section "9. 纯 Web 发版链"
if [ -f scripts/release.sh ]; then
  grep -q 'cargo build --release -p center-server' scripts/release.sh \
    && ok "release.sh 构建 center-server" \
    || fail "release.sh 未构建 center-server"
  grep -q 'sha256sums.txt' scripts/release.sh \
    && ok "release.sh 产出 sha256sums.txt" \
    || fail "release.sh 缺 sha256sums.txt"
else
  fail "scripts/release.sh 不存在"
fi
[ -f package-macos.sh ] && fail "package-macos.sh 应随桌面链退役" || ok "package-macos.sh 已删除"

# ---------- 汇总 ----------
printf '\n=== 汇总 ===\n  FAIL %s ｜ WARN %s\n' "${FAILS}" "${WARNS}"
if [ "${FAILS}" -gt 0 ]; then
  printf '  有 FAIL：按 docs/审计指南.md §2 判定严重度并处置（P0/P1 本轮修，P2/P3 进挂账）\n'
  [ "${STRICT}" -eq 1 ] && exit 1
else
  printf '  自动检查无 FAIL；人工部分见 docs/审计指南.md §3.2 与 §4.3\n'
fi
# 用例数口径不一致=硬失败：不看 --strict（本轮漂了四次，只有拦下来才改得动）。
if [ "${COUNT_FAILS}" -gt 0 ]; then
  printf '  用例数口径不一致 %s 处 → 硬失败 exit 1（与 --strict 无关）。\n' "${COUNT_FAILS}"
  printf '  按上面第 3 节给出的「怎么改」把三处数字改成 %s，或把新增/删除的用例数补进文档后重跑。\n' "${RUST_CORE}"
  exit 1
fi
exit 0
