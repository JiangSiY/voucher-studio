# P7a 月册真跑验收（2026-11-29）

## 用户签收（2026-11-29）

**来源**：用户在问答中选「**签 P7（推荐）**」（2026-11-29）。
**记录人**：verifier——本记录**不是直接引语**（用户点的是选项，没有原话），**不代签**；
签收决定是用户的，本文件只登记事实与范围。

**签收基线**：`git log --oneline -1` = **`08fcc3d`**（`fix(scripts): audit 补 README 与清单1 的前端计数一致性核对`），
登记时 `git status --porcelain` **0 行**（工作树干净）。
代码面：P7 的月册代码自 **`6fe8ee4`**（`fix(core): 明细表金额列 18→26mm，截断计入省略号（t118 修 t116 真数据溢出）`）之后未再变
（`git log 6fe8ee4..08fcc3d -- crates src` 为空）；其后的 `08fcc3d` 只动 `scripts/audit.sh`、`5b5dfbd` 只动 CI 配置，
均不涉及月册绘制与命令层。

**签收范围**（八项，逐条对应证据）：

| # | 交付项 | 证据位置 |
| --- | --- | --- |
| 1 | 月册四段：封面 / 月汇总 / 凭证明细 / 附件页 | `README.md` §2、`日志/12-plan.json`、`日志/13-build-shrink.json` |
| 2 | 18mm 装订边（逐日导出仍 10mm） | §5、`日志/17-margins.txt`、`日志/18-daily-export.txt` |
| 3 | 页脚「第 N / 共 M 页」整册连续 | §3、`日志/15-pages-shrink.txt`、`日志/16-pages-original.txt` |
| 4 | 附件压缩：长边 ≤1600 / JPEG q80（`ALBUM_JPEG_TARGET_LONG_EDGE=1600`、`ALBUM_JPEG_QUALITY=80`） | §4、`日志/25-dctdecode.txt` |
| 5 | 命令 `album_plan` / `album_build` | §2、`日志/12`、`日志/13`、`日志/14` |
| 6 | 打印导出弹窗的「按月中册」区（`src/pages/PrintCenterPage.vue:325` 起） | 本单未重测界面（t117 已核）；命令层契约见 §2 |
| 7 | 列宽修复：金额 26mm / 对方 36mm / 摘要 58mm（合计仍 182mm） | `列宽修复/README.md`、`列宽修复/截图/` |
| 8 | 估算系数 0.29（`IMAGE_SHRINK_RATIO`） | `列宽修复/README.md` §5、`日志/12-plan.json`（14,205,432 B，偏差 −0.14%） |

**签收前修掉的真缺陷**：本单 §7.0 挖出的「明细表金额列 18mm 压住对方名」（2026-10 有 **16 张**凭证
对方名 ≥8 字必然可见，`截图/09`）已在签收前修复——金额列 18→26mm、对方列 28→36mm、摘要列 74→58mm，
并让 `fit_one_line` 的省略号计入宽度；**反向验证可复现**：把三列宽改回 18/28/74 后
`cargo test -p voucher-core --lib album::column_tests` → **2 failed**（「金额列 18mm 小于 24mm…（t116 缺陷）」
「对方列 28mm 会在 8 字名（33.9mm）处截断」），还原后 4 passed；并用旧列宽重新 release 构建、
同一 2026-10 重跑得 `列宽修复/截图/修复前-金额18mm-明细第2页.png`（可见叠字）。修复后真数据复跑：
页数仍 39、体积 14,224,956 B（+705 B，仅文本层）、页码 1…39 连续（`列宽修复/日志/04b-build-fixed.json`、`05-pages-shrink.txt`）。

**已知限制五条**（照实列，签收即接受这五条现状）：

1. **月汇总表当前是 0 页**——生产库 `documents` 表 0 行（`v_document_status` 空），
   按「空月份不出空汇总页」整段跳过；不是漏排，P1 单据启用后自然会有页。
2. **单月页数与用户原口径「58 页」不同**（2026-10 实测 39 页）：58 的完整构造未确证，
   按首页 24 / 后续 28 行 + 附件 4 张/页复算不出 58；换算法（自己估任何一个月）已写进
   `docs/方案-P7打印册子-一页计划.md` **§5.4**，不是固定页数。
3. **同月重产会覆盖上一本**：文件名固定 `album-<month>.pdf`（`fileName` 只允许纯文件名、落在 `exports/`），
   想要留档需自己先改名/拷走。
4. **打印导出弹窗版式偏挤**：逐日打印与月册共用同一块弹窗空间，月册区选项较多时显得局促（可用，但不宽松）。
5. **挂账 #115 暂不收敛**：`album.rs` 与 `pdf.rs` 各存一份绘制层（文字/线/表格/贴图算子与若干版式常量），
   2026-11-29 队长裁定不抽 `services/pdf_layout.rs`；**触发条件**：任一方要改版式（行高 / 页脚 / 折行 / 列宽 / 边距）时
   **先抽共用再改**（见 `docs/开发日志.md` #115 行与第二百零九笔）。

> 本节的加入**不改动**本文件下文（t116 首跑结论）与 `列宽修复/`（t118）的任何数据与结论：
> 下文 §0–§8 仍是 `bb1437d` 上首跑的原样记录（含当时 18mm 的叠字缺陷），§7.0 的缺陷已在 `6fe8ee4` 修复，
> 两处数字（如体积 14,224,251 → 14,224,956 B）差异原因见 `列宽修复/README.md` §4。

---

**口径**：拿生产库的**只读副本**跑一本真实月册，量页数 / 体积 / 耗时 / 页码 / 装订边 / 附件清晰度。
生产库与 8787 全程未写、未碰；所有产物在 `/tmp/p7acc/`（PDF 不进仓库）。

**工位与基线**：仓库 `voucher-studio` @ `bb1437d`；release 构建 `target/release/center-server`
（2026-11-29 00:16 编译，11,222,240 B，`cargo build -p center-server --release` exit 0，日志 `日志/10-release-build.log`）；
临时服务 `127.0.0.1:8891`（`CENTER_DATA_DIR=/tmp/p7acc/data`、`CENTER_WEB_DIR=<repo>/dist`、
`CENTER_SECRETS_FILE=/tmp/p7acc/data/secrets.json`，日志 `日志/11-server.log`）。
数据副本：`cp` 生产 `voucher.db`+`-wal`+`-shm` 与 `attachments/` 到 `/tmp/p7acc/data`
（生产 `voucher.db-wal` 当时 0 字节，副本与主文件一致；只读校验 `user_version=4`、`vouchers=368`）。

---

## 0. 结论一览

| 问题 | 结果 |
| --- | --- |
| 选哪个月 | **2026-10**（凭证最多：131 张；图片附件 129 张 / 47,461,775 B） |
| 预计页数 / 体积（`album_plan`） | **39 页** / 11,627,846 B（`estimateBasis=calibrated`） |
| 实际（`album_build` shrink） | **39 页** / 14,224,251 B / **8,420 ms** |
| 手算（首页 24 / 后续 28 行、附件 ⌈129/4⌉） | **39 页**（1 封面 + 0 汇总 + 5 明细 + 33 附件） |
| 与用户口径 58 页的偏差 | **少 19 页**；按现行 24/28 行口径复算不出来 58（见 §2.3），未调行高去凑 |
| 页码连续 | **1…39 连续、M 恒 39、无重号无跳号**（39 页页脚全部抽出，见 §3） |
| 体积 / 单页 / 耗时 | 13.57 MiB；单页均 364,724 B；8,420 ms（release） |
| `Original` 同月对照 | **1,162,003,822 B（1.08 GiB）/ 2,204 ms**：字节 ×81.7、耗时 ×0.26 |
| 装订边 18mm | **PDF 侧像素实测 = 18.00mm**；逐日导出同法实测 9.71mm（≈10mm）未变 |
| 附件清晰度 | 单格 89.5mm 宽 × 长边 ≤1600px（≈454 dpi）；4 倍放大截图可读（§6） |
| 真数据暴露的问题 | **1 处排版缺陷**：明细表金额列 18mm 装不下 5 位数金额，右对齐后压到对方列（16 张凭证可见，§7.0、`截图/09`） |

三条需要用户知道的实况：
1. **月汇总表这段是 0 页**——生产库 `documents` 表 0 行（`v_document_status` 空），
   `byBizType`/`byParty` 都是空数组，按现行「空月份不出空汇总页」的逻辑整段被跳过。
   所以这本册子只有：封面 1 页 + 凭证明细 5 页 + 附件 33 页。
2. **`imageQuality=Original` 会产出 1.16 GB 的 PDF**（129 张图按原始像素嵌入、无 DCTDecode），
   体积是源附件（47.5 MB）的 24.5 倍。这个选项给"要用原始像素"的场景，日常打印不要选。
3. **明细表金额列压到对方列**：18mm 的金额列装不下 `80,000.00元` 这类串，右对齐后向左溢出，
   与对方名称叠字；2026-10 有 16 张凭证对方名 ≥8 字必然可见（截图 `截图/09`，成因与建议见 §7.0）。

---

## 1. 数据分布与选月（原始输出：`日志/01`、`日志/02`、`日志/04`）

```
   m     vouchers
-------  --------
2026-08       113
2026-09       102
2026-10       131
2026-11        22
```

每月附件（只统计 `mime_type LIKE 'image/%'`，即册子会贴的图）：

```
   m     vouchers_with_att  att_rows  image_atts  sum_bytes   max_bytes
-------  -----------------  --------  ----------  ---------  ----------
2026-08                113       113         113   44933722      861047
2026-09                102       102         102   56932010    14594244
2026-10                129       129         129   47461775     1170512
2026-11                 22        22          22    7949362      477121
```

**选 2026-10**：凭证 131 张为四个月最多；129 张图片附件在磁盘上**全部存在**
（`total=129 missing=0`，`日志/06`）；源文件合计 47,461,775 B，最大单张 1,170,512 B；
129 张里 **124 张长边 >1600**（会被缩到 1600 再编码）、5 张 ≤1600（原字节直嵌，`日志/09`）。
凭证摘要最长 19 字，≥18 字的有 2 张（可能折两行，`日志/08`）。

> 副本说明：为了让临时服务能登录，我在**副本**里清了 `auth_users`/`auth_sessions`
> （生产库未动）。册子只读 `vouchers`/`attachments`/`v_document_status`，与账号表无关。

## 2. 预计 vs 实际 vs 手算

### 2.1 三方数字

| 项 | 预计（`album_plan`） | 实际（`album_build`） | 手算 |
| --- | --- | --- | --- |
| 总页数 | 39 | 39 | 39 |
| 封面 | 1（第 1 页） | 1 | 1 |
| 月汇总表 | **0 页（整段跳过）** | 0 页 | 0 页（`documents`/`v_document_status` 均 0 行） |
| 凭证明细 | 第 2–6 页（5 页） | 5 页（24/28/28/28/23 行） | 5 页（131 行：24+28+28+28+23） |
| 附件 | 第 7–39 页（33 页） | 33 页 | ⌈129/4⌉ = 33 页 |
| 体积 | 11,627,846 B | 14,224,251 B | — |

`album_plan` 原样返回（`日志/12-plan-2026-10.json`）：

```json
{"attachmentCount":129,"byBizType":[],"byParty":[],"estimateBasis":"calibrated",
 "estimatedBytes":11627846,"month":"2026-10",
 "sections":[{"kind":"cover","pageFrom":1,"pageTo":1},
             {"kind":"detail","pageFrom":2,"pageTo":6},
             {"kind":"attachment","pageFrom":7,"pageTo":39}],
 "totalPages":39,"voucherCount":131}
```

`album_build` shrink 原样返回（`日志/13-build-shrink.json`）：

```json
{"bytes":14224251,"elapsedMs":8420,"path":"/tmp/p7acc/data/exports/album-2026-10-shrink.pdf","totalPages":39}
```

### 2.2 手算的每一段怎么来的

- 明细行数：`SELECT count(*) FROM vouchers WHERE voucher_date >= '2026-10-01' AND < '2026-11-01'` = **131**；
  排版口径已知：首页 24 行、后续 28 行 → 24 + 28 + 28 + 28 = 108，第 5 页 23 行 → **5 页**；
  从 PDF 逐页数行核对：`{2: 24, 3: 28, 4: 28, 5: 28, 6: 23}`，合计 131（`日志/24-detail-text.txt`）。
- 附件页：129 张 ÷ 4（2×2）上取整 = **33 页**。
- 汇总表：`v_document_status` 0 行 → 两档小计都空 → 该段 0 页。
- 合计：1 + 0 + 5 + 33 = **39**，与 `album_plan.totalPages`、实际 PDF 页数（Swift/PDFKit `pages=39`）三方一致。

### 2.3 与用户口径 58 页的偏差（照实写，不凑数）

实测 39 页，比口径 58 页**少 19 页**。58 − 33（附件）− 1（封面）= 24 页留给"汇总 + 明细"，
而现行口径下 131 张凭证的明细只有 5 页、汇总 0 页（合计 5 页）。
也就是说，**按「首页 24 行 / 后续 28 行 / 附件 4 张一页」这组参数无论如何复算不出 58 页**：
要凑到 24 页，明细必须每页只排 ~5.5 行，或附件改成"每凭证一页"。我没有调行高、没有改口径去接近 58。

两处可能导致 58 的来源，供核对（未确证）：
1. 58 若是按**含月汇总表**的月估算的：本例生产库 `documents=0`，汇总段直接为 0 页；有单据后该段会加页。
2. 58 若是按**更少的每页行数**（如日报的 24 行也套到后续页、或按两行折行估算）算的：会显著偏多。

## 3. 页码连续（原始输出：`日志/15`、`日志/16`）

抽取方法：本机没有 `pdftotext`/`mutool`/`qpdf`（`command -v` 全空），改用 macOS 自带 **PDFKit**：
Swift 脚本 `源码/pdfscan.swift.txt` 逐页取 `PDFPage.string`，正则 `第\s*(\d+)\s*/\s*共\s*(\d+)\s*页` 抽页脚。
两本 PDF（shrink / original）都能抽出文字（字体带 ToUnicode，不是乱码）。

shrink 的 39 页页脚（节选首尾，全文见日志）：

```
page 1: footers=第 1 / 共 39 页 lastLine=2026-10 第 1 / 共 39 页 两孔装订
page 2: footers=第 2 / 共 39 页 lastLine=2026-10 第 2 / 共 39 页 两孔装订
...
page 38: footers=第 38 / 共 39 页 lastLine=2026-10 第 38 / 共 39 页 两孔装订
page 39: footers=第 39 / 共 39 页 lastLine=2026-10 第 39 / 共 39 页 两孔装订
```

机器判定（同一段脚本）：

```
pages parsed: 39
N sequence: [1, 2, ..., 39]
M set: {39}
N == 1..M 连续无重号: True
```

`original` 同月（`日志/16`）：`pages=39`、`page 1 … 第 1 / 共 39 页`、`page 39 … 第 39 / 共 39 页`、
连续性判定同样 `True`。页脚月份前缀为 `2026-10`，与 `album_plan.month` 一致。

## 4. 体积与耗时（release 构建）

| 质量 | 页数 | 整册字节 | 单页平均 | 耗时（`elapsedMs`） | 源附件 |
| --- | --- | --- | --- | --- | --- |
| `shrink`（默认） | 39 | **14,224,251 B**（13.57 MiB） | 364,724 B | **8,420 ms** | 47,461,775 B（压缩后 = 源 30.0%） |
| `original` | 39 | **1,162,003,822 B**（1.08 GiB） | 29,794,970 B | **2,204 ms** | 同上（= 源 24.5 倍） |

对照结论：`Original` 比 `shrink` **大 81.7 倍**、反而**快 3.8 倍**
（shrink 要逐张解码 + JPEG 重编码，Original 直接塞原始像素流）。
所以默认 `shrink` 是"用 8.4 秒换 81 倍体积"的交易，打印场景值得；`Original` 只适合确实要原始像素的用途。

实现侧旁证：shrink 的 PDF 里 `/DCTDecode` 计数 **129**（129 张图全走 JPEG）；
嵌入图 `/Width` 最大 **1600**、长边 >1600 的 **0 张**（`日志/25-image-widths.txt`）；
Original 的 PDF 里 `/DCTDecode` 计数 **0**（原始像素流）——与 1.16 GB 的体积吻合。

体积估算精度：预计 11,627,846 B vs 实测 14,224,251 B，**低估 2,596,405 B（−22.3%）**。
估算口径是「源字节 × 标定系数 0.235（只对大图）+ 文本页常数」，本例 124/129 张是大图；
偏差量与"手机截图/微信转账页"这类高压缩比源图有关（缩到 1600 后重编码的体积比标定样本更大）。
不是崩溃级问题，但**界面预告体积会比实际偏乐观约 20%**，建议写进已知限制。

可重复性：同参数再产一次 → 39 页、14,224,227 B、8,750 ms（与首跑差 24 B / 330 ms，
差异来自 PDF 元数据时间戳与调度抖动，`日志/21`、`日志/23`）；两次 `album_plan` 输出逐字节相同。
`album_build` 前后 `voucher.db` 的 sha256 不变
（`caee2dca5ff13692bf85c22255ffa761bcf025e44fc87b0673d091ae07bdc82e` → 同值，`日志/22`）。

## 5. 装订边 18mm 是否生效（PDF 侧像素实测）

方法：PDFKit 把页面渲成 1190×1683 的 PNG（A4 满幅，1px ≈ 0.1765mm），
Pillow 逐列扫非白像素（阈值 245），取最左/最右内容列换算成 mm
（脚本 `源码/measure_margin.py.txt`；每页结果 `日志/17-margins.txt`）。

| 页面 | 内容左边界 | 右侧留白 | 判定 |
| --- | --- | --- | --- |
| 明细第 2 页 | **18.00mm** | 9.00mm | 左边距 18mm 生效 |
| 明细第 6 页 | **18.00mm** | 9.00mm | 同上 |
| 附件第 7 页 | **18.00mm** | 9.88mm | 同上 |
| 附件第 20 页 | **18.00mm** | 9.88mm | 同上 |
| 附件第 39 页 | **18.00mm** | 9.88mm | 同上 |
| **逐日导出**第 1 页（对照） | **9.71mm** | 9.88mm | 仍是 10mm，未被册子改动 |

（右侧 9.0/9.88mm 与常量 10mm 的 0.1–1mm 差是渲染取整与灰字抗锯齿；
左边 18.00mm 正好落在 18mm 上，且与逐日导出的 9.71mm 相差 8.3mm，恰是 18−10 的差。）
逐日导出用同一条 `export_pdf_daily` 命令产出（`EXP-D20261003-002008.pdf`，2 页，`日志/18`–`日志/20`），
说明「册子加宽装订边、日报仍是 10mm」这条隔离成立。

代码常量旁证：`crates/voucher-core/src/services/album.rs` 的 `ALBUM_MARGIN_LEFT = 18.0`、
`MARGIN_RIGHT/MARGIN_TOP = 10.0`，`content_w() = 210 − 18 − 10 = 182mm`；
逐日链在 `services/pdf.rs` 里另有自己的常量，本批未改。

## 6. 附件看得清吗（截图在 `截图/`）

- `截图/03-附件第7页.png`、`04-附件第20页.png`、`05-附件第39页.png`：整页 2× 渲染，四张一页的排布、
  附件号（`附件：20261001-001` 等）与二维码/印章等细节目视清楚。
- `截图/06-附件单格4倍放大.png`：把第 7 页第一格按 4× 渲染后裁出来（1014×1299px）。
  转账页上的"转账-来自宋钰鹏（钰鹏纺织）""+10000.00""2026年10月1日 10:43:06"等小字可读。
- 量化：单格可用宽 `(182 − 3) / 2 = 89.5mm`，嵌入图长边被压到 ≤1600px
  → 约 `1600 / (89.5/25.4) ≈ 454 dpi`，高于打印需要的 300 dpi；本例 `/Width` 最大正是 1600。
- `截图/07-封面.png` 是 QuickLook 渲的封面（`qlmanage -t`），可与自己渲染的页面互证方向/版式正常。

## 7. 如实说明与真数据暴露的问题

### 7.0 凭证明细「金额列压到对方列」——真数据才发现（新发现，非本单引入）

截图 `截图/01-明细第2页.png`、放大件 `截图/09-对方列压金额列.png`：第 2 页里
`20261007-001`（对方「格力空调空气能」）与 `20261007-003`（对方「河北锦美纺织」）两行的金额
「500.00元」「80,000.00元」**与对方名称叠字**；`20261008-003`「企业网银非基本户代发工资过渡性」同样叠。

成因（代码侧，只读不改）：
- `crates/voucher-core/src/services/album.rs:67-68` 列宽 `DCOL_PARTY = 28.0`、`DCOL_AMOUNT = 18.0`（mm）；
- 金额用 `text_right` 右对齐到 `party_x + 28 + 18`（:1446-1451），字号 `AMOUNT_PT = 11pt`；
  `10,000.00元` 这类串在 11pt 下约 22mm 宽 → **18mm 的列装不下**，右对齐后向左溢出 4–6mm，压进对方列；
- 对方名用 `fit_one_line(..., DCOL_PARTY - 2.0)` 截断（:1440），短名（如 6 字的「河北锦美纺织」≈21mm）不触发截断，
  于是被金额的溢出处压住；名字长到触发截断时看到的是「格力空调空气…」+ 溢出的金额。

规模：2026-10 的 131 张凭证里对方名 ≥8 字的有 **16 张**（`日志/26-counterparty-len.txt`，
最长 17 字「中国人民财产保险股份有限公司河北省」×5），这些行必然叠；金额 ≥5 位数（约 22mm 宽）的行同样会溢。
月汇总表、附件页不受影响（列宽不同/无此列）。

为什么之前没测出来：P7a 用合成数据（2 张、368 张 8×8 小图）时对方名短、金额小，18mm 够用；
这次是 131 张真实凭证。**建议**（不在本单改）：`DCOL_AMOUNT` 提到 ≥24mm（从 `DCOL_DESC` 挪 6mm），
或金额按 10pt、或对 >99,999 的金额换行；改完要在真数据月册上重跑本单 §2–§5。

### 7.1 其余如实说明

1. **没有 poppler**：`pdftotext`/`pdfinfo`/`mutool`/`qpdf` 本机都没有，页脚抽取用 PDFKit 完成（已写明方法与脚本），
   不是"看起来正常"。
2. **58 页口径无法复算**：见 §2.3，未调行高凑数。
3. **汇总段 0 页**：因为生产库还没有 `documents`（P1 单据未启用），不是册子漏排；
   若要在真数据上验"两档汇总"，得先有单据数据（或另造一份有单据的副本，本单未做，避免混入合成数据）。
4. **`Original` 1.16 GB**：这是实测产物，不是我算错；PDF 未提交仓库（在 `/tmp/p7acc/data/exports/`，
   校验：`ls -la` 见 `album-2026-10-original.pdf` 1,162,003,822 B）。
5. **估算偏低 22.3%**：见 §4，属于口径标定问题，已作为观察上报。
6. 未测 9 宫格（`attachmentPerPage=9`）、未测空月份、未测附件缺文件场景（本例 129 张全在磁盘上）。

## 8. 复现命令（原始命令行）

```bash
# 1) 只读副本（生产库不动；本例 wal 为 0 字节）
SRC="$HOME/Library/Application Support/VoucherStudio"
cp "$SRC/voucher.db" "$SRC/voucher.db-wal" "$SRC/voucher.db-shm" /tmp/p7acc/data/
cp -R "$SRC/attachments" /tmp/p7acc/data/attachments

# 2) 分布
sqlite3 "file:/tmp/p7acc/data/voucher.db?mode=ro" \
  "SELECT substr(voucher_date,1,7) m, count(*) FROM vouchers GROUP BY m ORDER BY m;"

# 3) release 构建 + 临时服务（8891，不碰 8787）
cargo build -p center-server --release
CENTER_DATA_DIR=/tmp/p7acc/data CENTER_ADDR=127.0.0.1:8891 \
CENTER_WEB_DIR="$PWD/dist" CENTER_PASSWORD=*** CENTER_SECRETS_FILE=/tmp/p7acc/data/secrets.json \
./target/release/center-server &

# 4) 计划 → 产册（先 shrink，再 original）
curl -s -c c.txt -H 'content-type: application/json' -d '{"password":"***"}' \
  http://127.0.0.1:8891/api/auth/login
curl -s -b c.txt -H 'content-type: application/json' -d '{"month":"2026-10"}' \
  http://127.0.0.1:8891/api/cmd/album_plan
curl -s -b c.txt -H 'content-type: application/json' \
  -d '{"month":"2026-10","imageQuality":"shrink","fileName":"album-2026-10-shrink.pdf"}' \
  http://127.0.0.1:8891/api/cmd/album_build
curl -s -b c.txt -H 'content-type: application/json' \
  -d '{"month":"2026-10","imageQuality":"original","fileName":"album-2026-10-original.pdf"}' \
  http://127.0.0.1:8891/api/cmd/album_build

# 5) 页数/页脚/渲页（PDFKit）
swiftc -O pdfscan.swift -o pdfscan
./pdfscan data/exports/album-2026-10-shrink.pdf
./pdfscan data/exports/album-2026-10-shrink.pdf render 7 shots/page-7.png 2

# 6) 留白实测（Pillow，1px=210mm/宽）
python3 measure_margin.py shots/page-2.png 第2页
```

---

**边界**：只写 `docs/验收基线/证据/2026-11-29-P7月册/`；`crates/`、`src/`、`scripts/` 零改动
（本单只读代码与跑 release 二进制）；PDF 全部留在 `/tmp/p7acc/`，未入库。
