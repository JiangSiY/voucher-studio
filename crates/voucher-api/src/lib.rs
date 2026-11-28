//! Center 命令层（voucher-api）：把桌面版「Tauri 命令」抽成与运行时无关的纯函数。
//!
//! 为什么要有这一层：桌面版（v0.25 冻结）与网页版（`center-server`）用的是**同一套业务核心**
//! `voucher-core`，差别只在「怎么被调用」——桌面走 Tauri IPC，网页走 HTTP JSON。
//! 把命令实现收在这里，两边共享同一份参数契约（`dispatch` 的 cmd 名 = 桌面命令名），
//! 网页端就能复用前端 `src/api/client.ts` 里已有的 96 个调用点，一行不改。
//!
//! 约定：
//! - 命令名与 Tauri 命令**逐字相同**（`list_vouchers` / `get_voucher` …），参数名走 camelCase；
//! - 函数体只调 `voucher-core` 服务，不碰 Tauri（无 `State` / `AppHandle` / 对话框 / 事件）；
//! - 对话框类命令（`pick_*`）在网页端不存在——浏览器用 `<input type=file>` + `/api/upload` 取代；
//! - 事件推送（`ocr:progress` / `dup:changed`）由服务端用 SSE 补，
//!   本层只返回结果。

pub mod accounting;
pub mod aggregate;
pub mod album;
pub mod backup;
pub mod biz;
pub mod documents;
pub mod export;
pub mod ingest;
pub mod ledger_check;
pub mod links;
pub mod master_data;
pub mod meters;
pub mod pack;
pub mod parties;
pub mod paste;
pub mod payments;
pub mod progress;
pub mod recon;
pub mod settings;
pub mod settlements;
pub mod vouchers;
pub mod wps_p2_web;
pub mod wps_status;

use serde::Serialize;
use serde_json::Value;

pub use voucher_core::CoreContext;
use voucher_core::CoreError;

/// 结构化错误（与桌面版 `ApiError` 同形，另带 `fields` 供必填校验展示）
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiError {
    pub code: &'static str,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fields: Option<Vec<String>>,
}

impl ApiError {
    pub fn from_core(e: CoreError) -> Self {
        let code = match &e {
            CoreError::Io(_) => "io",
            CoreError::Db(_) => "db",
            CoreError::Json(_) => "json",
            CoreError::Keyring(_) => "keyring",
            CoreError::KeyringUnavailable(_) => "keyring_unavailable",
            CoreError::Http(_) => "http",
            CoreError::Pdf(_) => "pdf",
            CoreError::Zip(_) => "zip",
            CoreError::Xlsx(_) => "xlsx",
            CoreError::NotImplemented(_) => "not_implemented",
            CoreError::NotFound(_) => "not_found",
            CoreError::Invalid(_) => "invalid",
            CoreError::RequiredMissing(_) => "required_missing",
            CoreError::LockHeld => "lock_held",
        };
        let fields = match &e {
            CoreError::RequiredMissing(f) => Some(f.clone()),
            _ => None,
        };
        Self {
            code,
            message: e.to_string(),
            fields,
        }
    }

    pub fn plain(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            fields: None,
        }
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::plain("internal", message)
    }
}

impl From<CoreError> for ApiError {
    fn from(e: CoreError) -> Self {
        ApiError::from_core(e)
    }
}

pub type ApiResult<T> = std::result::Result<T, ApiError>;

/// `voucher-core::Result<T>` → `ApiResult<T>`
pub fn core<T>(r: voucher_core::Result<T>) -> ApiResult<T> {
    r.map_err(ApiError::from_core)
}

/// 命令层参数解析 helper：把 args 整体反序列化为输入结构（未知字段忽略）。
///
/// P1 起收到本模块：单据 / 收付款 / 主数据的入参都是整对象（字段多），
/// 各命令层模块统一用它，不再各自实现一份。
pub fn input<T: serde::de::DeserializeOwned>(args: &Value) -> ApiResult<T> {
    serde_json::from_value(args.clone())
        .map_err(|e| ApiError::plain("invalid_args", format!("参数解析失败：{e}")))
}

/// 从命令参数对象里取一个 camelCase 字段。
///
/// 缺失一律按 `null` 处理：`Option<T>` 得到 `None`，必填的 `T` 得到一条人话错误——
/// 与 Tauri 的「缺参数」行为一致，但错误文案更清楚。
pub fn get<T: serde::de::DeserializeOwned>(args: &Value, key: &str) -> ApiResult<T> {
    let wire = to_camel(key);
    let v = args
        .get(&wire)
        .or_else(|| args.get(key))
        .cloned()
        .unwrap_or(Value::Null);
    serde_json::from_value(v)
        .map_err(|e| ApiError::plain("invalid_args", format!("参数 {wire} 解析失败：{e}")))
}

/// snake_case → camelCase（Tauri 的线上参数名口径）
pub fn to_camel(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut upper = false;
    for c in s.chars() {
        if c == '_' {
            upper = true;
        } else if upper {
            out.extend(c.to_uppercase());
            upper = false;
        } else {
            out.push(c);
        }
    }
    out
}

/// 序列化返回值（`()` → `null`，与 Tauri 一致）
pub fn to_value<T: Serialize>(v: T) -> ApiResult<Value> {
    serde_json::to_value(v).map_err(|e| ApiError::plain("json", format!("响应序列化失败：{e}")))
}

/// 执行一条命令。`cmd` 与桌面版 Tauri 命令同名，`args` 是前端传来的参数对象。
pub fn dispatch(ctx: &CoreContext, cmd: &str, args: Value) -> ApiResult<Value> {
    use serde_json::json;
    let v = match cmd {
        // ---------- 凭证 ----------
        "create_memo_voucher" => to_value(vouchers::create_memo_voucher(
            ctx,
            get(&args, "new_voucher")?,
        )?)?,
        "create_record_with_attachment" => to_value(vouchers::create_record_with_attachment(
            ctx,
            get(&args, "new_voucher")?,
            get(&args, "paths")?,
            get::<Option<bool>>(&args, "run_ocr")?,
        )?)?,
        "list_vouchers" => to_value(vouchers::list_vouchers(ctx, get(&args, "query")?)?)?,
        "get_voucher" => to_value(vouchers::get_voucher(ctx, get(&args, "id")?)?)?,
        "get_voucher_neighbor" => to_value(vouchers::get_voucher_neighbor(
            ctx,
            get(&args, "id")?,
            get(&args, "query")?,
        )?)?,
        "update_voucher" => to_value(vouchers::update_voucher(
            ctx,
            get(&args, "id")?,
            get(&args, "update")?,
        )?)?,
        "delete_vouchers" => to_value(vouchers::delete_vouchers(ctx, get(&args, "ids")?)?)?,
        "batch_update_status" => to_value(vouchers::batch_update_status(
            ctx,
            get(&args, "ids")?,
            get(&args, "status")?,
        )?)?,
        "batch_edit" => to_value(vouchers::batch_edit(
            ctx,
            get(&args, "ids")?,
            get(&args, "patch")?,
        )?)?,
        "voucher_stats" => to_value(vouchers::voucher_stats(ctx)?)?,
        "monthly_summary" => to_value(vouchers::monthly_summary(ctx, get(&args, "months")?)?)?,
        "top_counterparties" => to_value(vouchers::top_counterparties(
            ctx,
            get(&args, "months")?,
            get(&args, "limit")?,
            get(&args, "date_from")?,
            get(&args, "date_to")?,
        )?)?,
        "tag_stats" => to_value(vouchers::tag_stats(
            ctx,
            get(&args, "months")?,
            get(&args, "limit")?,
            get(&args, "date_from")?,
            get(&args, "date_to")?,
        )?)?,
        "frequent_descriptions" => {
            to_value(vouchers::frequent_descriptions(ctx, get(&args, "limit")?)?)?
        }
        "check_voucher_duplicates" => {
            to_value(vouchers::check_voucher_duplicates(ctx, get(&args, "id")?)?)?
        }
        "scan_duplicate_review" => to_value(vouchers::scan_duplicate_review(ctx)?)?,
        "duplicate_pending_summary" => to_value(vouchers::duplicate_pending_summary(ctx)?)?,
        "list_duplicate_decisions" => to_value(vouchers::list_duplicate_decisions(
            ctx,
            get(&args, "limit")?,
        )?)?,
        "resolve_duplicate_pair" => to_value(vouchers::resolve_duplicate_pair(
            ctx,
            get(&args, "a_id")?,
            get(&args, "b_id")?,
            get(&args, "note")?,
        )?)?,
        "remove_duplicate_voucher" => to_value(vouchers::remove_duplicate_voucher(
            ctx,
            get(&args, "keep_id")?,
            get(&args, "remove_id")?,
            get(&args, "note")?,
        )?)?,
        "dashboard_overview" => to_value(vouchers::dashboard_overview(
            ctx,
            get(&args, "date_from")?,
            get(&args, "date_to")?,
            get(&args, "status")?,
        )?)?,
        "dashboard_todos" => to_value(vouchers::dashboard_todos(ctx)?)?,
        "data_health" => to_value(vouchers::data_health(ctx)?)?,
        "duplicate_pending_count" => to_value(vouchers::duplicate_pending_count(ctx)?)?,
        "monthly_breakdown" => to_value(vouchers::monthly_breakdown(
            ctx,
            get(&args, "date_from")?,
            get(&args, "date_to")?,
            get(&args, "dim")?,
            get(&args, "per_month")?,
        )?)?,
        "export_coverage" => to_value(vouchers::export_coverage(
            ctx,
            get(&args, "date_from")?,
            get(&args, "date_to")?,
        )?)?,
        "storage_usage" => to_value(vouchers::storage_usage(
            ctx,
            get(&args, "with_enhanced_bytes")?,
        )?)?,
        "list_voucher_ids" => to_value(vouchers::list_voucher_ids(ctx, get(&args, "query")?)?)?,
        "list_period_locks" => to_value(vouchers::list_period_locks(ctx)?)?,
        "lock_period" => to_value(vouchers::lock_period(ctx, get(&args, "period")?)?)?,
        "unlock_period" => to_value(vouchers::unlock_period(ctx, get(&args, "period")?)?)?,
        "yearly_summary" => to_value(vouchers::yearly_summary(ctx, get(&args, "year")?)?)?,
        "search_vouchers" => to_value(vouchers::search_vouchers(
            ctx,
            get(&args, "keyword")?,
            get(&args, "filters")?,
            get(&args, "limit")?,
        )?)?,

        // ---------- 导入 / 附件 / OCR / 台账 ----------
        "attachment_abs_path" => to_value(ingest::attachment_abs_path(ctx, get(&args, "id")?)?)?,
        "crop_attachment" => to_value(ingest::crop_attachment(
            ctx,
            get(&args, "attachment_id")?,
            get(&args, "rect")?,
            get(&args, "rotation_deg")?,
        )?)?,
        "run_ocr" => to_value(ingest::run_ocr(ctx, get(&args, "attachment_id")?)?)?,
        "ocr_preview_fields" => to_value(ingest::ocr_preview_fields(
            ctx,
            get(&args, "attachment_id")?,
        )?)?,
        "run_ocr_pending" => to_value(ingest::run_ocr_pending(ctx, get(&args, "limit")?)?)?,
        "ocr_health" => to_value(ingest::ocr_health(ctx))?,
        "cli_import_ledger" => to_value(ingest::cli_import_ledger(ctx, get(&args, "args")?)?)?,
        "cli_list_pending" => to_value(ingest::cli_list_pending(ctx)?)?,
        "ledger_counts" => to_value(ingest::ledger_counts(ctx)?)?,
        "list_ledger_items" => to_value(ingest::list_ledger_items(ctx, get(&args, "stage")?)?)?,
        "list_import_batches" => to_value(ingest::list_import_batches(ctx, get(&args, "limit")?)?)?,
        "undo_import_batch" => to_value(ingest::undo_import_batch(ctx, get(&args, "batch_id")?)?)?,
        "set_ledger_booked" => to_value(ingest::set_ledger_booked(
            ctx,
            get(&args, "voucher_id")?,
            get(&args, "booked")?,
        )?)?,

        // ---------- 台账对账（M4） ----------
        "ledger_check" => ledger_check::ledger_check(ctx, args)?,
        "ledger_check_export" => ledger_check::ledger_check_export(ctx, args)?,

        // ---------- 台账字段（免复核闸门 + 归档改名） ----------
        "get_biz_fields" => to_value(biz::get_biz_fields(ctx, get(&args, "voucher_id")?)?)?,
        "biz_fields_batch" => to_value(crate::vouchers::get_biz_fields_batch(
            ctx,
            get(&args, "ids")?,
        )?)?,
        "save_biz_fields" => to_value(biz::save_biz_fields(
            ctx,
            get(&args, "voucher_id")?,
            get(&args, "fields")?,
        )?)?,
        "apply_archive_name" => to_value(biz::apply_archive_name(ctx, get(&args, "voucher_id")?)?)?,

        // ---------- 会计投影（M2） ----------
        "gl_build_period" => to_value(accounting::build_period(ctx, get(&args, "period")?)?)?,
        "gl_post_period" => to_value(accounting::post_period(ctx, get(&args, "period")?)?)?,
        "gl_list_entries" => to_value(accounting::list_entries(ctx, get(&args, "period")?)?)?,
        "gl_export_kis" => to_value(accounting::export_kis(ctx, get(&args, "period")?)?)?,
        "gl_export_copy_sheet" => {
            to_value(accounting::export_copy_sheet(ctx, get(&args, "period")?)?)?
        }
        "gl_export_v5_entries" => {
            to_value(accounting::export_v5_entries(ctx, get(&args, "period")?)?)?
        }
        "gl_list_category_maps" => to_value(accounting::list_category_maps(ctx)?)?,
        "gl_upsert_category_map" => {
            to_value(accounting::upsert_category_map(ctx, get(&args, "map")?)?)?
        }
        "gl_list_account_maps" => to_value(accounting::list_account_maps(ctx)?)?,
        "gl_upsert_account_map" => {
            to_value(accounting::upsert_account_map(ctx, get(&args, "map")?)?)?
        }
        "gl_list_periods" => to_value(accounting::list_periods(ctx)?)?,
        "gl_set_period_status" => to_value(accounting::set_period_status(
            ctx,
            get(&args, "period")?,
            get(&args, "status")?,
        )?)?,

        // ---------- 导出 ----------
        "export_pdf_daily" => to_value(export::export_pdf_daily(
            ctx,
            get(&args, "voucher_ids")?,
            get(&args, "options")?,
            get(&args, "filter")?,
        )?)?,
        "pack_build" => to_value(pack::pack_build(
            ctx,
            get(&args, "voucherIds")?,
            get(&args, "kind")?,
        )?)?,
        "export_table" => to_value(export::export_table(
            ctx,
            get(&args, "voucher_ids")?,
            get(&args, "format")?,
            get(&args, "filter")?,
        )?)?,
        "list_export_batches" => to_value(export::list_export_batches(ctx, get(&args, "limit")?)?)?,
        "export_batch_vouchers" => {
            to_value(export::export_batch_vouchers(ctx, get(&args, "batch_id")?)?)?
        }

        // ---------- 设置 / 凭据 ----------
        "get_config" => to_value(settings::get_config(ctx))?,
        "save_config" => to_value(settings::save_config(ctx, get(&args, "config")?)?)?,
        "validate_naming_template" => {
            to_value(settings::validate_naming_template(get(&args, "template")?)?)?
        }
        "preview_voucher_no" => to_value(settings::preview_voucher_no(ctx, get(&args, "date")?)?)?,
        "list_secrets" => to_value(settings::list_secrets(ctx))?,
        "set_secret" => to_value(settings::set_secret(
            ctx,
            get(&args, "alias")?,
            get(&args, "value")?,
        )?)?,
        "delete_secret" => to_value(settings::delete_secret(ctx, get(&args, "alias")?)?)?,

        // ---------- 关联 / 事项组 ----------
        "link_vouchers" => to_value(links::link_vouchers(
            ctx,
            get(&args, "a_id")?,
            get(&args, "b_id")?,
            get(&args, "kind")?,
            get(&args, "note")?,
        )?)?,
        "unlink_vouchers" => to_value(links::unlink_vouchers(
            ctx,
            get(&args, "a_id")?,
            get(&args, "b_id")?,
            get(&args, "kind")?,
        )?)?,
        "list_voucher_links" => {
            to_value(links::list_voucher_links(ctx, get(&args, "voucher_id")?)?)?
        }
        "list_voucher_link_events" => to_value(links::list_voucher_link_events(
            ctx,
            get(&args, "voucher_id")?,
        )?)?,
        "create_voucher_group" => to_value(links::create_voucher_group(
            ctx,
            get(&args, "title")?,
            get(&args, "note")?,
        )?)?,
        "add_vouchers_to_group" => to_value(links::add_vouchers_to_group(
            ctx,
            get(&args, "group_id")?,
            get(&args, "voucher_ids")?,
        )?)?,
        "remove_voucher_from_group" => to_value(links::remove_voucher_from_group(
            ctx,
            get(&args, "group_id")?,
            get(&args, "voucher_id")?,
        )?)?,
        "voucher_groups_of" => to_value(links::voucher_groups_of(ctx, get(&args, "voucher_id")?)?)?,
        "list_voucher_groups" => to_value(links::list_voucher_groups(ctx)?)?,
        "delete_voucher_group" => {
            to_value(links::delete_voucher_group(ctx, get(&args, "group_id")?)?)?
        }
        "voucher_link_counts" => {
            to_value(links::voucher_link_counts(ctx, get(&args, "voucher_ids")?)?)?
        }
        "list_voucher_group_events" => to_value(links::list_voucher_group_events(
            ctx,
            get(&args, "group_id")?,
        )?)?,

        // ---------- 增强缓存 ----------

        // ---------- 备份 / 恢复 / WebDAV ----------
        "run_backup" => to_value(backup::run_backup(ctx)?)?,
        "list_backups" => to_value(backup::list_backups(ctx)?)?,
        "inspect_backup" => to_value(backup::inspect_backup(ctx, get(&args, "path")?)?)?,
        "export_full_backup" => to_value(backup::export_full_backup(ctx, get(&args, "path")?)?)?,
        "drill_backup" => to_value(backup::drill_backup(ctx, get(&args, "path")?)?)?,
        "upload_backup" => to_value(backup::upload_backup(ctx, get(&args, "path")?)?)?,
        "test_webdav" => to_value(backup::test_webdav(ctx)?)?,
        "list_webdav_backups" => to_value(backup::list_webdav_backups(ctx)?)?,
        "download_webdav_backup" => to_value(backup::download_webdav_backup(
            ctx,
            get(&args, "file_name")?,
        )?)?,
        // 恢复要重启进程才生效：服务端只落 restore.pending，由启动时执行
        "restore_backup" => to_value(backup::restore_backup(ctx, get(&args, "path")?)?)?,

        // ---------- 批二：doc_kind 七类、主数据、附件迁移干跑 ----------
        "doc_kind_list" => master_data::doc_kinds()?,
        "counterparty_list" => master_data::list_counterparties(
            ctx,
            get(&args, "kind")?,
            get::<Option<bool>>(&args, "includeInactive")?.unwrap_or(false),
        )?,
        "counterparty_create" => master_data::create_counterparty(ctx, input(&args)?)?,
        "counterparty_update" => {
            master_data::update_counterparty(ctx, get(&args, "id")?, input(&args)?)?
        }
        "counterparty_deactivate" => master_data::deactivate_counterparty(ctx, get(&args, "id")?)?,
        "counterparty_activate" => master_data::activate_counterparty(ctx, get(&args, "id")?)?,
        "project_list" => master_data::list_projects(
            ctx,
            get::<Option<bool>>(&args, "includeInactive")?.unwrap_or(false),
        )?,
        "project_create" => master_data::create_project(ctx, input(&args)?)?,
        "project_update" => master_data::update_project(ctx, get(&args, "id")?, input(&args)?)?,
        "project_deactivate" => master_data::deactivate_project(ctx, get(&args, "id")?)?,
        "project_activate" => master_data::activate_project(ctx, get(&args, "id")?)?,
        "archive_rename_preview" => master_data::archive_rename_preview(ctx)?,

        // ---------- P1：核销三表（单据 / 收付款 / 核销）与主数据 ----------
        "document_list" => documents::list(ctx, input(&args)?)?,
        "document_get" => documents::get(ctx, get(&args, "id")?)?,
        "document_create" => documents::create(ctx, input(&args)?)?,
        "document_update" => documents::update(ctx, get(&args, "id")?, input(&args)?)?,
        "document_update_adj" => documents::update_adj(
            ctx,
            get(&args, "id")?,
            get(&args, "adjCents")?,
            get::<Option<String>>(&args, "adjReason")?.unwrap_or_default(),
        )?,
        "document_status" => documents::status(ctx, get(&args, "id")?)?,
        "document_status_bulk" => documents::status_bulk(ctx, get(&args, "voucherIds")?)?,
        "payment_list" => payments::list(ctx, input(&args)?)?,
        "payment_create" => payments::create(
            ctx,
            input(&args)?,
            get::<Option<Vec<voucher_core::services::payments::AllocationInput>>>(
                &args,
                "allocations",
            )?
            .unwrap_or_default(),
        )?,
        "settlement_create" => settlements::create(
            ctx,
            get(&args, "document_id")?,
            get(&args, "payment_id")?,
            get(&args, "amount_cents")?,
            get::<Option<String>>(&args, "note")?.unwrap_or_default(),
        )?,
        "settlement_delete" => settlements::delete(
            ctx,
            get(&args, "id")?,
            get::<Option<String>>(&args, "reason")?.unwrap_or_default(),
        )?,
        "party_list" => parties::list(
            ctx,
            get(&args, "category")?,
            get::<Option<bool>>(&args, "include_inactive")?.unwrap_or(false),
        )?,
        "party_create" => parties::create(ctx, input(&args)?)?,
        "party_next_code" => parties::next_code(ctx, get(&args, "category")?)?,
        "project_master_list" => parties::list_projects(
            ctx,
            get(&args, "type")?,
            get::<Option<bool>>(&args, "include_inactive")?.unwrap_or(false),
        )?,
        "project_master_create" => parties::create_project(ctx, input(&args)?)?,
        "project_master_update" => parties::update_project(ctx, get(&args, "id")?, input(&args)?)?,
        "party_seed_apply" => parties::seed_apply(ctx)?,

        // ---------- P2：聚合视图（核算页 / 跨对象汇总 / 白名单下发） ----------
        "counterparty_arap_list" => aggregate::counterparty_arap_list(ctx, input(&args)?)?,
        "project_pl_list" => aggregate::project_pl_list(ctx, input(&args)?)?,
        "station_cash_list" => aggregate::station_cash_list(ctx, input(&args)?)?,
        "aggregate_totals" => aggregate::totals(ctx)?,
        "biz_type_list" => aggregate::biz_type_list()?,
        "party_category_list" => aggregate::party_category_list()?,
        "project_type_list" => aggregate::project_type_list()?,

        // ---------- P3：电表与电费读数（三公式只在 v_meter_period 里算） ----------
        "meter_list" => meters::list(ctx, input(&args)?)?,
        "meter_create" => meters::create(ctx, input(&args)?)?,
        "meter_update" => meters::update(ctx, input(&args)?)?,
        "meter_deactivate" => meters::deactivate(ctx, get(&args, "id")?)?,
        "meter_reading_list" => meters::reading_list(ctx, input(&args)?)?,
        "meter_reading_upsert" => meters::reading_upsert(ctx, input(&args)?)?,
        "meter_reading_delete" => meters::reading_delete(ctx, get(&args, "id")?)?,
        "meter_period_list" => meters::period_list(ctx, input(&args)?)?,

        // ---------- P5：台账粘贴模板（T1 单据 / T2 资金流水；TSV 只由 core 拼） ----------
        "paste_render" => paste::render(ctx, input(&args)?)?,

        // ---------- P6：单据/流水四色对账（CSV 路，只读；颜色判定只在 core） ----------
        "recon_compare" => recon::compare(ctx, &args)?,
        "recon_claim" => recon::claim(ctx, &args)?,

        // ---------- P7：月册（页数/小计/体积/耗时全部由 core 算） ----------
        "album_plan" => album::plan(ctx, args)?,
        "album_build" => album::build(ctx, args)?,

        // ---------- WPS 凭据状态（只回 token_set/token_expires_at）----------

        // ---------- WPS 同步状态（只读本地库：最近同步/扫描时刻 + 待处理队列）----------
        "wps_sync_status" => to_value(wps_status::wps_sync_status(ctx)?)?,
        "wps_p2_status" => to_value(wps_p2_web::status(ctx)?)?,
        "wps_p2_scan" => to_value(wps_p2_web::scan(ctx, get(&args, "budget")?)?)?,

        // ---------- 服务端元信息 ----------
        "get_app_info" => to_value(vouchers::app_info(ctx))?,
        "get_recovery_report" => to_value(vouchers::recovery_report(ctx)?)?,
        "capabilities" => json!({
            "platform": "web",
            "upload": true,
        }),

        other => {
            return Err(ApiError::plain(
                "unknown_command",
                format!("未知命令：{other}"),
            ))
        }
    };
    Ok(v)
}
