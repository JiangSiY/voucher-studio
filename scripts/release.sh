#!/usr/bin/env bash
# 一键发版（纯 Web 形态：center-server + 前端静态产物 + 部署模板）
#
# 背景：桌面壳退役后，发布物不再是 .app/.dmg，而是「服务端二进制 + dist/ + deploy/」的
# 自包含 tar.gz。发版流程仍然固化：预检、门禁、清理、版本号 bump、构建、打包、tag、
# gh release、下载回验。
#
# 用法：
#   bash scripts/release.sh 0.26.0                 # 预览：只打印将执行的步骤（不改任何文件）
#   bash scripts/release.sh 0.26.0 --apply         # 真正发版
#   bash scripts/release.sh 0.26.0 --apply --keep-build   # 发版后不清理构建缓存
#   bash scripts/release.sh 0.26.0 --apply --skip-gates   # 跳过门禁（不推荐）
#
# 前置（脚本会检查）：工作区干净、在 main 上、已推送、锁文件与 manifest 一致
#                     （`cargo metadata --locked` + `npm ci --dry-run`）、
#                     `docs/开发日志.md` 已写本版条目、`docs/release-notes/<version>.md` 存在。
set -uo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "${REPO_ROOT}"
export PATH="${HOME}/.cargo/bin:${PATH}"

REPO_SLUG="$(gh repo view --json nameWithOwner -q .nameWithOwner 2>/dev/null || true)"

VERSION=""
APPLY=0
KEEP_BUILD=0
SKIP_GATES=0
while [ "$#" -gt 0 ]; do
  case "$1" in
    --apply) APPLY=1; shift ;;
    --keep-build) KEEP_BUILD=1; shift ;;
    --skip-gates) SKIP_GATES=1; shift ;;
    -h|--help) sed -n '2,24p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 0 ;;
    -*) echo "✗ 未知参数：$1（--help 看用法）" >&2; exit 2 ;;
    *) VERSION="$1"; shift ;;
  esac
done

fail() { echo "✗ $*" >&2; exit 1; }
step() { echo; echo "== $* =="; }
run() {
  if [ "${APPLY}" -eq 1 ]; then
    echo "+ $*"
    "$@" || fail "命令失败：$*"
  else
    echo "  [预览] $*"
  fi
}

[ -n "${VERSION}" ] || fail "用法：bash scripts/release.sh <版本号> [--apply]（例：0.26.0）"
case "${VERSION}" in v*) fail "版本号不要带 v 前缀（tag 会自动加）：${VERSION}" ;; esac
printf '%s' "${VERSION}" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$' || fail "版本号必须是 x.y.z：${VERSION}"

LABEL="预览"; [ "${APPLY}" -eq 1 ] && LABEL="执行"
echo "== 发版 ${VERSION}（${LABEL}）=="
[ "${APPLY}" -eq 0 ] && echo "（预览模式：不修改任何文件；加 --apply 执行）"

ART="target/release-artifacts"
TARBALL="${ART}/voucher-studio-${VERSION}-web.tar.gz"

step "1/7 预检"
[ -z "$(git status --porcelain)" ] || fail "工作区不干净，先提交或 stash"
[ "$(git branch --show-current)" = "main" ] || fail "当前不在 main 分支"
git fetch -q origin main || fail "git fetch 失败"
[ "$(git rev-list --count origin/main..HEAD)" -eq 0 ] || fail "本地有未推送提交，先 push"
grep -q "${VERSION}" docs/开发日志.md || fail "docs/开发日志.md 里还没有 ${VERSION} 的条目（先写开发日志）"
[ -f "docs/release-notes/${VERSION}.md" ] || fail "缺少 Release 说明：docs/release-notes/${VERSION}.md"

# 锁文件一致性：没有 CI 做第二环境验证时，靠这里拦住"本地能编、别的机器拉不到同一套依赖"
cargo metadata --locked --format-version 1 >/dev/null 2>&1 \
  || fail "Cargo.lock 与 Cargo.toml 不一致（跑 cargo update 并提交 Cargo.lock）"
npm ci --dry-run >/dev/null 2>&1 \
  || fail "package-lock.json 与 package.json 不一致（跑 npm install 并提交 package-lock.json）"

echo "  ✓ 工作区干净 / main / 已推送 / 锁文件一致 / 开发日志与 Release 说明就绪"

step "2/7 门禁"
if [ "${SKIP_GATES}" -eq 1 ]; then
  echo "  (--skip-gates：跳过)"
else
  run npm run typecheck
  run npm run lint
  run npm run test
  run npm run build
  run cargo fmt --all --check
  run cargo clippy --workspace --all-targets -- -D warnings
  # 测试用临时文件凭据后端：无 GUI 的发布机读 Keychain 会阻塞（挂账 #43/#67）。
  TEST_SECRETS="$(mktemp "${TMPDIR:-/tmp}/voucher-release-secrets.XXXXXX")"
  printf '{}' >"${TEST_SECRETS}"
  run env CENTER_SECRETS_FILE="${TEST_SECRETS}" cargo test --workspace --no-fail-fast -- --include-ignored
  rm -f "${TEST_SECRETS}"
  run bash scripts/guards.sh layering
  run bash scripts/guards.sh platform
  run bash scripts/audit.sh --fast
fi

step "3/7 过期产物清理（发版前清 dev 档 + 旧 release-artifacts）"
run bash scripts/clean-build.sh --apply

step "4/7 版本号 bump（package.json / Cargo.toml）"
if [ "${APPLY}" -eq 1 ]; then
  python3 - "${VERSION}" <<'PY'
import json, pathlib, re, sys
ver = sys.argv[1]
p = pathlib.Path("package.json"); d = json.loads(p.read_text()); d["version"] = ver
p.write_text(json.dumps(d, ensure_ascii=False, indent=2) + "\n")
p = pathlib.Path("Cargo.toml"); s = p.read_text()
s2 = re.sub(r'(?m)^version = "[0-9]+\.[0-9]+\.[0-9]+"$', f'version = "{ver}"', s, count=1)
assert s2 != s, "Cargo.toml 未找到 workspace version"
p.write_text(s2)
print(f"  ✓ 两处版本号 → {ver}")
PY
else
  echo "  [预览] 把 package.json / Cargo.toml 的版本号改为 ${VERSION}"
fi

step "5/7 构建 + 打包（纯 Web 发布物：center-server / voucher-cli / dist / deploy）"
run npm run build
run cargo build --release -p center-server -p voucher-cli --locked

if [ "${APPLY}" -eq 1 ]; then
  STAGE="$(mktemp -d)"
  mkdir -p "${ART}"
  cp "target/release/center-server" "${STAGE}/center-server"
  cp "target/release/voucher-cli" "${STAGE}/voucher-cli"
  cp -R dist "${STAGE}/dist"
  cp -R deploy "${STAGE}/deploy"
  COPYFILE_DISABLE=1 tar --no-mac-metadata --no-xattrs -czf "${TARBALL}" -C "${STAGE}" .
  rm -rf "${STAGE}"
  ( cd "${ART}" && shasum -a 256 "$(basename "${TARBALL}")" > sha256sums.txt )
  echo "  ✓ 发布包就绪：${TARBALL}"
  echo "  ✓ $(cd "${ART}" && cat sha256sums.txt)"
else
  echo "  [预览] 把 target/release/{center-server,voucher-cli} + dist/ + deploy/ 打成 ${TARBALL}"
  echo "  [预览] 生成 ${ART}/sha256sums.txt"
fi

step "6/7 产物校验（解包 + 二进制可执行 + 静态页 + sha256）"
if [ "${APPLY}" -eq 0 ]; then
  echo "  [预览] 校验：tar 内含 center-server、voucher-cli、dist/index.html、deploy/com.center.server.plist.in；"
  echo "         sha256 -c 通过；解包后的二进制有执行位"
else
  [ -f "${TARBALL}" ] || fail "找不到发布包：${TARBALL}"
  for entry in './center-server' './voucher-cli' './dist/index.html' './deploy/com.center.server.plist.in'; do
    tar -tzf "${TARBALL}" | grep -qx "${entry}" || fail "发布包缺成员：${entry}"
  done
  VFY="$(mktemp -d)"
  tar -xzf "${TARBALL}" -C "${VFY}" || fail "发布包解压失败"
  [ -x "${VFY}/center-server" ] || fail "center-server 没有执行位"
  [ -x "${VFY}/voucher-cli" ] || fail "voucher-cli 没有执行位"
  ( cd "${ART}" && shasum -a 256 -c sha256sums.txt ) || fail "sha256 校验失败"
  rm -rf "${VFY}"
  echo "  ✓ 发布包成员 / 执行位 / sha256 全部通过"
fi

step "7/7 提交 / tag / 发布 / 核验"
if [ "${APPLY}" -eq 0 ]; then
  echo "  [预览] git add package.json Cargo.toml Cargo.lock → commit \"chore(release): bump ${VERSION}\""
  echo "  [预览] git push origin main；git tag -a v${VERSION} -m \"v${VERSION}\"；git push origin v${VERSION}"
  echo "  [预览] gh release create v${VERSION} --title ... --notes-file docs/release-notes/${VERSION}.md"
  echo "         ${TARBALL} ${ART}/sha256sums.txt"
  echo "  [预览] 下载回来 shasum -c + cmp 核验"
  [ "${KEEP_BUILD}" -eq 1 ] || echo "  [预览] 收尾：bash scripts/clean-build.sh --apply（清 dev 档 + 旧发布件）"
else
  git add package.json Cargo.toml Cargo.lock
  git commit -q -m "chore(release): bump ${VERSION}" || fail "commit 失败"
  git push origin main || fail "push main 失败"
  git tag -a "v${VERSION}" -m "v${VERSION}"
  git push origin "v${VERSION}" || fail "push tag 失败"
  gh release create "v${VERSION}" \
    --title "v${VERSION}" \
    --notes-file "docs/release-notes/${VERSION}.md" \
    "${TARBALL}" \
    "${ART}/sha256sums.txt" || fail "gh release create 失败"
  echo "  ✓ Release 已发布：https://github.com/${REPO_SLUG}/releases/tag/v${VERSION}"
  # 发布后核验：下载回来与服务端 digest 对比 + 逐字节 cmp
  VTMP="$(mktemp -d)"
  gh release download "v${VERSION}" --dir "${VTMP}" || fail "下载核验失败"
  ( cd "${VTMP}" && shasum -a 256 -c sha256sums.txt ) || fail "下载件 sha256 校验失败"
  cmp "${VTMP}/$(basename "${TARBALL}")" "${TARBALL}" || fail "下载件与本地件不一致"
  echo "  ✓ 发布后核验通过（sha256 -c OK + cmp 逐字节一致）"
  rm -rf "${VTMP}"
  if [ "${KEEP_BUILD}" -eq 0 ]; then
    step "收尾：清理构建缓存（dev 档 + 旧版本发布件）"
    bash scripts/clean-build.sh --apply
  fi
fi

echo
echo "== 完成 =="
