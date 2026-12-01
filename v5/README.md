# Voucher Studio V5

V5 是 greenfield 重建：旧 v4 仓库/数据不读取、不兼容。本目录自带 Cargo workspace 与前端，旧根目录在切换前保持不动。

## 当前进度

| 阶段 | 状态 | 说明 |
|---|---|---|
| P1 骨架 | ✅ | 31 表 + 7 视图、认证、health/meta/bootstrap、8 页壳 |
| P2 主数据 | ✅ | 74 往来 / 63 项目（v4 归档主数据）+ 新建/编辑/导入 |
| P3 单据 | ✅ | 新建/行内编辑/复核/归档/作废、附件上传/下载/删除、期间锁 |
| P4 核销 | ✅ | 流水/核销台/未核销池、部分核销、超额校验、反核销 |
| P5 会计 | ✅ | 科目、期间、凭证创建/记账/作废、期初导入、试算平衡、关账/反关账 |
| P6 运维 | ✅ | JSON 导入批次、PDF/Excel/CSV 导出、三层备份/归档恢复 |
| P7 前端 | ✅ | 8 页接真实 API、path 路由、桌面交互；下拉与日期统一为可搜索自绘控件（2026-12-01，见 `docs/P7-控件统一.md`）；390px 移动端只读 + 复核/归档/作废；Playwright E2E 4 例 |
| P8 切换 | ✅ | 2026-12-01 已停 v4、导入 368 单据/366 附件、Tailscale 8788 上线；回滚归档在仓库外 |

## 启动

### 1. 后端

```bash
cd v5
. "$HOME/.cargo/env"
CARGO_TARGET_DIR=../target-v5 cargo run -p center-server
```

默认：`127.0.0.1:8788`，数据目录 `v5-data/`；默认只导入 master（74/63），**demo 单据必须显式开启**。

常用环境变量：

```bash
CENTER_ADDR=127.0.0.1:8788
CENTER_DATA_DIR=./v5-data
CENTER_AUTH=off            # 本地开发免登录；生产必须 on
CENTER_WEB_DIR=./dist      # 生产前端产物
CENTER_SEED_DEMO=1         # 仅演示用；生产默认不导入（不设或设 0）
CENTER_SEED_MASTER=0       # 不导入 74/63 主数据（生产按需显式导入）
CENTER_MASTER_FIXTURES=./fixtures/master.json
CENTER_FIXTURES=./fixtures/bootstrap.json
CENTER_OCR_STUB=1          # OCR 状态演练（不做真实识别）
CENTER_OCR_API_KEY=...     # 真实 OCR：OpenAI 兼容 vision key
CENTER_OCR_API_URL=...     # 默认 https://api.deepseek.com/chat/completions
CENTER_OCR_MODEL=...       # 默认 deepseek-flash
CENTER_COOKIE_SECURE=1     # Tailscale/HTTPS 生产固定开；本地 HTTP 开发才设 0
CENTER_CHROME=/Applications/Google Chrome.app/Contents/MacOS/Google Chrome  # PDF 渲染
CENTER_BACKUP_INTERVAL_HOURS=24      # 0 关闭定时备份
CENTER_BACKUP_EXTERNAL_DIR=/Volumes/V5Backup  # 外接盘根目录
CENTER_BACKUP_KEEP_DAYS=3650         # 每个月的归档保留 10 年
CENTER_BACKUP_DAILY_DAYS=30          # 本地/外接盘每日全量窗口
CENTER_WEBDAV_DAILY_DAYS=7           # WebDAV 每日全量窗口
CENTER_BACKUP_DIR_KEEP_DAYS=7        # 本地未压缩备份目录保留 7 天
CENTER_WEBDAV_URL=https://dav.jianguoyun.com/dav
CENTER_WEBDAV_USER=you@example.com
CENTER_WEBDAV_PASSWORD=...            # 也可存 Keychain（account: webdav_password）
CENTER_SECRETS_FILE=/path/secrets.json  # 测试/无 Keychain 环境的 0600 文件后端
```

备份保留策略：最近 30 天保留每日全量，之后每月保留最新一份至 10 年；WebDAV 只保留最近 7 天每日，之后每月一份。按当前约 130 MB/份计算，WebDAV 10 年约 16 GB。

重置演示数据：停止服务，删除 `v5-data/`，重启。

### 2. 前端开发

```bash
cd v5
npm run dev
```

打开 `http://127.0.0.1:5174/`。Vite 把 `/api` 代理到 `8788`。

### 3. 生产形态

```bash
cd v5
npm run build
CENTER_AUTH=on CENTER_SEED_DEMO=0 CENTER_SEED_MASTER=1 \
CENTER_COOKIE_SECURE=1 cargo run --release -p center-server
```

打开 `http://127.0.0.1:8788/`；首次访问进入设置密码页。生产建议经 Tailscale serve 暴露 HTTPS，而不是直接暴露端口。

### 4. 常驻部署（launchd + Tailscale）

```bash
cd v5
bash deploy/install-macos.sh --dry-run     # 先看路径
bash deploy/install-macos.sh              # 构建 + 安装 launchd
tailscale serve --bg 8788                 # 用 Tailscale HTTPS 暴露 127.0.0.1:8788
```

- 服务名：`com.voucherstudio.v5`；数据目录：`~/Library/Application Support/VoucherStudioV5`
- plist 已固定 `CENTER_AUTH=on`、`CENTER_SEED_DEMO=0`、`CENTER_COOKIE_SECURE=1`
- 回滚：`bash deploy/install-macos.sh --rollback`；卸载：`--uninstall`

## 功能概览

- **工作台**：待复核/未核销/未记账/期间待关账队列，KPI，关账进度。
- **单据**：30 列全字段表、列宽/显隐、行内编辑、按需抽屉、附件上传/OCR 状态、复核/归档/作废。
- **资金**：流水列表、新建流水、核销台、自动分配、超额校验、反核销。
- **往来/项目/电表**：74 往来 / 63 项目 / 5 电表；新建；详情；应收应付/利润/回本/电量派生。
- **会计**：试算平衡、记账凭证（两行快速凭证，可扩展到多行）、科目、期间关账/反关账。
- **设置**：卡片可点击；CSV 导出、JSON 导入、备份/恢复暂存、系统信息、云端 OCR 配置（Key/URL/模型）。

## 目录

```text
v5/
├── crates/
│   ├── voucher-core/       # 领域、SQLite schema、视图、服务
│   ├── voucher-api/        # DTO / bootstrap 聚合（零计算）
│   └── center-server/      # hyper HTTP + 静态前端 + 认证
├── src/                    # Vue 3 前端（8 页）
├── fixtures/               # master.json（74/63）+ bootstrap.json（demo）
├── docs/                   # API 契约、数据字典、验收
├── scripts/smoke.sh
├── package.json
└── Cargo.toml
```

## 尚未完成 / 已知边界

- **真实 OCR**：已接入 OpenAI 兼容 vision 协议（DeepSeek 默认）；设置页可配置 key/URL/model，或设置 `CENTER_OCR_API_KEY`；未配置时返回 `ocr_not_configured`。
- **OCR 结构化字段**：`documentType/ticketType`、`referenceNo/invoiceNo`、`direction/signedAmount`、`fromParty/toParty/partyName`、`items[]`；附件同时记录 `ocr_started_at/ocr_finished_at/ocr_duration_ms/ocr_model/ocr_engine/ocr_error`。失败不会覆盖上次成功结果；附件金额、往来、作废状态与单据不一致时会在界面提示。
- **发票方向**：设置 → 云端 OCR 可配置“本公司名称”（多个用、分隔），也可用 `CENTER_COMPANY_NAMES`。本公司是购买方记 `out`，是销售方记 `in`；匹配不上时留 `unknown` 并提示人工确认。发票 `amount` 取价税合计。
- **多笔流水**：账户明细/多笔回单不猜唯一金额，`amount` 留空并提示“单据含多笔交易，金额需人工拆分确认”。
- **OCR 批量评测**：`cargo run -p voucher-core --example ocr_golden`，用 `VOUCHER_OCR_GOLDEN` 指向含 `manifest.json` 或 `golden.json` 的目录；真实票据和详细结果不要提交仓库。2026-09 回归命令与结果见 `docs/OCR-第二轮真机验证-结果.md`。
- **PDF OCR**：PDF 附件先逐页转图片再识别。macOS 用 PDFKit（JXA），其次 `pdftoppm`，最后 `qlmanage`；数字 PDF 会读文字层校正发票号。多页 PDF 默认只自动填写第 1 页，检测到多张发票时提示拆分；OFD 暂不支持。
- **PDF/Excel 导出**：月度/单张单据/单张凭证 PDF（本机 Chrome headless）+ `documents.xlsx` / `monthly.xlsx`；另保留 CSV。
- **移动端**：390px 下隐藏侧栏、显示底部导航；单据只读，保留复核/归档/作废，不提供新建/行内编辑。
- **Playwright E2E**：`e2e/desktop.spec.ts` + `e2e/mobile.spec.ts`，覆盖 8 页无控制台错误、单据复核/归档/作废、390px 移动端只读与设置页。
- **P8 切换**：2026-12-01 已执行真实切换：v4 停机并归档，`scripts/import-v4.py` 导入 368 单据/366 附件，Tailscale 根路径切到 8788；回滚只需重启 v4 并切回 8787。
- **多行凭证编辑器**：当前 UI 是两行快速凭证；多行编辑在 P7+。

## 门禁

```bash
cd v5
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace          # 60 tests

npm run typecheck
npm run lint
npm run format:check
npm run test                    # 40 tests
npm run build
./scripts/smoke.sh
python3 scripts/import-v4.py --v5-data <临时目录> --apply  # v4 只读导入演练
npx playwright test             # 4 E2E（本机默认用 Chrome）
bash scripts/switch-rehearsal.sh # v4 -> v5 -> 回滚演练
```

## 文档

- 完整方案：`../docs/v5/开发方案-V5-完整版.md`
- 方案审计：`../docs/v5/开发方案-V5-审计.md`
- UI/UX 方案：`../docs/v5/UIUX-Atlas-V5.md`
- API 契约：`docs/api-contract.md`
- 数据字典：`docs/数据字典-v5.md`
- P1 验收：`docs/P1-验收.md`
- P2–P6 验收：`docs/P2-P6-验收.md`
