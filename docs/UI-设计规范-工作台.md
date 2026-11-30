# UI 设计规范 · 工作台（v0.27 起）

> 本文件是 `src/styles/tokens.css` 第 4 行所指的**当前正本**。
> `UI-设计规范-Loon.md` / `UI-设计规范-macOS27.md` 保留为演进记录，不再作为实现依据；
> 二者与本文件冲突时，以本文件 + `tokens.css` 为准。
>
> 维护规则：改视觉/交互时同步改本文件与对应契约测试（`src/__tests__/*Contract.test.ts`）。
> 纯 Web 形态，浏览器为唯一客户端；无侧栏、无桌面窗口材质。

## 1. 视觉方向

- **画布**：暖纸色 `--canvas #f7f4ee`，卡片纯白 `--bg-card #ffffff`，细描边 `--separator #e7e1d4`。
- **强调**：陶土橙 `--accent #c0603c`，只用于主按钮/当前页签/焦点/选中/图表主系列；正文不用强调色。
- **文字**：主 `#23211c`、次 `#55524a`、三级 `#79746a`；正文对比度目标 ≥ 7:1，按钮文字 ≥ 4.5:1。
- **深色**：`html[data-theme="dark"]` 提供完整语义令牌；首帧由 `prefers-color-scheme` 兜底。
- **字号**：一律走 `--fs-*`（`--font-scale` 为基数，默认 1.15）；控件高走 `--control-h-*`，可点区不小于 `--tap-min 44px`（窄屏）。
- 组件不写 hex、不写字号/圆角/间距字面量；令牌引用必须有定义（`tokenContract`）。

## 2. 壳层与导航

- 顶栏高 `--topbar-h 52px`：左侧「凭」字标 + 「凭证中心」，中部 7 个一级页签，右侧搜索/备份/设置/帮助。
- 页签顺序固定：工作台 / 数据 / 对账 / 核算 / 电表 / 会计投影 / 主数据；`meta.title` 与页签同名。
- ≤767px 页签用短名、可横向滚动，右侧必须有渐隐/「更多」提示，不能把页签藏到不可发现。
- 页面内容区 `#main-content` 有 skip-link；每页一个 H1（可用 `sr-only`），区块用 H2。

## 3. 数据页

- 表格列语义：编号/日期/金额/状态/入账 `nowrap`；客户/摘要 `max-width + ellipsis`；金额右对齐、`tabular-nums`。
- **响应式**：≤767px 用卡片（当前实现）；审计后目标为 ≤1000px 用卡片、1001px+ 用表格，表格外层 `overflow-x:auto`，不得让页面整体横向滚动。
- 排序：服务端默认 `date_desc`；日期列首屏显示 `▼` 与 `aria-sort="descending"`，点击按升→降→取消。
- 筛选：单据类型与视图两组 chip 必须有可见组名/分隔，不得把两个「全部」混在一起。
- 行展开复用 `VoucherEditor`；新建/导入/打印导出各只有一个入口（`dataPageContract`）。

## 4. 弹层

- 统一用 `src/components/ui/Dialog.vue`：`role=dialog`、`aria-modal=true`、Esc 关闭、Tab 循环。
- 打开时记录触发元素并把焦点移入卡片；关闭/卸载时**必须归还焦点**（`document.contains` 守卫）。
- 设置/导出等 Tab 组：每个 tab 有 `id`/`aria-controls`，面板有 `role=tabpanel`/`aria-labelledby`，支持左右方向键。

## 5. 通知与反馈

- 通知条固定在**右上角**（当前 `top: var(--s-5)`，右 20px），圆角 10、宽 320；不得遮挡页头与主按钮。
  **审计后目标**：下移到顶栏下方 `top: calc(var(--topbar-h) + var(--s-3))`，批次 2 与 `toastSpecContract` 同批落地。
- 危险提示 `role=alert`/`aria-live=assertive`；普通提示 `role=status`/`aria-live=polite`。
- 登录失败、保存失败等错误必须可被读屏播报；错误文案说明原因与下一步，不写“出错了”。

## 6. 工作台图表

- 趋势图必须同时提供：视觉 SVG（`role=img` + `aria-label`）、可聚焦数据点（每点 `aria-label` 含月份/金额/张数）、hover/focus tooltip、可展开数据表。
- 指标可切换（金额/张数）；时间窗控件（本月/近 3 月/今年）必须让 KPI、榜单、导出覆盖度使用同一区间，并在标题/副标题写明口径。
- 不得用颜色单独承载语义；空数据要有说明，不显示 0 冒充有数据。

## 7. 品牌与隐私文案

- 用户可见名称统一「凭证中心」；`Voucher Studio` 仅保留为仓库/技术名。浏览器标题为「页面名 · 凭证中心」。
- 隐私文案必须与真实数据流一致：主数据在本机；启用 OCR 时图片会发往配置的云端服务；启用 WebDAV 时备份会上传到配置的服务器。
- 密钥存储位置以服务端实际后端为准（`config/secrets.json` 0600 或系统钥匙串），界面不得把配置打标当成真实状态。

## 8. 无障碍与动效

- 键盘可达：skip-link → 7 页签 → 页面动作 → 内容；焦点环 2px 实色 + 5px 柔和外环。
- `prefers-reduced-motion: reduce`：`--motion-*` 置 0，并有通配 `transition/animation-duration: 0.01ms !important` 兜底；选择器需覆盖 `html[data-theme]`，否则会被主题块特异性压回。
- `prefers-contrast: more` / `prefers-reduced-transparency: reduce` 保持现有令牌覆盖。
- 点击目标：表头排序、待办动作、通知关闭不小于 `--control-h-md`（窄屏 44px）。

## 9. 文案

- 主动语态、句子大小写；按钮名与结果一致（“保存设置”→“已保存”）。
- 空状态是行动邀请（“这个月还没有可投影的凭证”），错误说明原因与修复办法。
- 不使用“资料库/凭证列表/打印中心/收件箱/侧栏”等旧称（`terminologyContract`）。
