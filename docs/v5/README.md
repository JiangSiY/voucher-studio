# V5 文档

## 方案与执行

- `开发方案-V5-完整版.md`：合并重构终稿 + Atlas UI 方案的完整开发计划（数据/API/UI/测试/部署）。
- `开发方案-V5-审计.md`：方案审计 + P1 执行后复核；结论「可落地，P1 通过」。
- `UIUX-Atlas-V5.md`：Atlas V5 UI/UX 方案（8 页、四轴、4 态、核销、会计）。
- `UIUX-Atlas-V5-审计.md`：UI/UX 方案审计。

## 实现与验收

- `../../v5/README.md`：V5 启动方式、目录、进度与边界。
- `../../v5/docs/api-contract.md`：V5 API 契约（P1–P6）。
- `../../v5/docs/数据字典-v5.md`：30 表 + 7 视图口径。
- `../../v5/docs/P1-验收.md`：P1 门禁、UI 走查、截图、未覆盖项。
- `../../v5/docs/P2-P6-验收.md`：P2–P6 主数据/附件/核销/会计/导入导出备份验收。
- `../../v5/docs/切换清单.md`：P8 归档、停服、首启、部署、回滚清单。
- `../../v5/docs/screenshots/`：8 页 + 登录页截图。

## 原型

`../../prototype.html` 是已确认的 UI 原型（mock 数据，`npm run dev` 后访问 `http://localhost:5173/prototype.html`）。  
V5 已把原型页面接入真实 API：`v5/` 下 `cargo run -p center-server` + `npm run dev`。
