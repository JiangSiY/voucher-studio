//! P5 台账粘贴模板命令层：把单据 / 资金流水渲染成「可粘贴进 WPS 台账」的 TSV。
//!
//! 边界（与 P2 `aggregate.rs`、P3 `meters.rs` 同一条铁律）：本层只做三件事——
//! ① 解包参数（`table` / `ids`）；② 行选择（按 `ids` 挑行、按上限拦超量）；
//! ③ 结构转换（`PasteTable` → JSON 出参）。**单元格文本、金额格式、日期归一、
//! 列序、问题清单全部由 `voucher_core::services::paste` 产出**：TSV 也只调
//! `PasteTable::to_tsv()` 拼，本层绝不自己 `join("\t")`、绝不复算金额。
//!
//! 两条既有口径照抄，不在本层放宽：
//! - **有问题就整批不出 TSV**：`problems` 非空时返回 `{header: [], rows: [],
//!   rowCount: 0, problems: [...]}`，且**不带 `tsv` 键**（不是 null）。界面拿到的是
//!   逐条的「第几行、哪一列、为什么」，而不是一条笼统的错误消息——所以这里返 `Ok`，
//!   不返 `Err`；「整批不导出」由服务层 `to_tsv()` 的 `Err` 兜底，本层不绕过。
//! - **不许静默截断**：单次上限 [`PASTE_MAX_ROWS`]（2000，与读数查询同量级）。
//!   超了直接报错并指路（缩小筛选范围，或用 `ids` 精确挑行）——截断会让用户
//!   以为「都导出来了」，粘进台账就少了一截，比报错危险得多。
//!
//! `ids` 的实现说明：服务层 `render_documents` / `render_payments` 只接受
//! `DocumentFilter` / `PaymentFilter`（没有 id 列表字段，改它属 core 的活）。本层
//! 的做法是：用**同一个 filter** 先 `list` 取同序 id 序列、再渲染整表，然后按 id
//! 位置挑行（两者 `ORDER BY` 同一套：`doc_date DESC, created_at DESC, id DESC`）。
//! 行的单元格仍全部来自服务层；`problems` 的行号会按导出顺序重编（1 基），
//! 否则界面会指向一条没被导出的行。

use serde::Deserialize;
use serde_json::{json, Map, Value};

use voucher_core::services::documents;
use voucher_core::services::paste as svc;
use voucher_core::services::payments;

use crate::{input, ApiError, ApiResult, CoreContext};

/// 单次渲染上限（与 `voucher_core::services::meters::METER_READING_MAX_ROWS` 同量级）。
pub const PASTE_MAX_ROWS: usize = 2000;

/// `paste_render` 入参。`table` 必填（两值），`ids` 可选（精确挑行）。
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PasteQuery {
    /// `documents`（T1「3 单据」）或 `payments`（T2「4 资金流水」）。
    pub table: Option<String>,
    /// 要导出的行 id；不传 = 按 list 语义取全部（受上限约束）。
    pub ids: Option<Vec<String>>,
}

/// `paste_render`：渲染一张可粘贴的台账模板。
pub fn render(ctx: &CoreContext, query: PasteQuery) -> ApiResult<Value> {
    let table = query.table.as_deref().unwrap_or("").trim().to_string();
    let ids = normalize_ids(query.ids)?;

    match table.as_str() {
        "documents" => render_documents(ctx, ids.as_deref()),
        "payments" => render_payments(ctx, ids.as_deref()),
        other => Err(ApiError::plain(
            "invalid_args",
            format!("table 只能是 documents（3 单据）或 payments（4 资金流水）；收到「{other}」"),
        )),
    }
}

/// `ids` 的两条入口校验：空数组不算「不传」（否则界面漏传就变成全量导出），
/// 超过上限直接拒（逐行渲染的成本线性于行数）。
fn normalize_ids(ids: Option<Vec<String>>) -> ApiResult<Option<Vec<String>>> {
    let Some(ids) = ids else { return Ok(None) };
    if ids.is_empty() {
        return Err(ApiError::plain(
            "invalid_args",
            "ids 为空：请至少选一行；要导出全部请省略 ids（空数组不会被当成「全部」）",
        ));
    }
    if ids.len() > PASTE_MAX_ROWS {
        return Err(ApiError::plain(
            "invalid_args",
            format!(
                "ids 共 {} 个，超过单次上限 {PASTE_MAX_ROWS} 行；请分批导出，或先用筛选（方向 / 往来对象 / 项目 / 状态）缩小范围（不做静默截断）",
                ids.len()
            ),
        ));
    }
    Ok(Some(ids))
}

fn render_documents(ctx: &CoreContext, ids: Option<&[String]>) -> ApiResult<Value> {
    let filter = documents::DocumentFilter {
        limit: Some(PASTE_MAX_ROWS + 1),
        ..Default::default()
    };
    let (available, table) = ctx.db.with_conn(|conn| {
        let views = documents::list(conn, &filter)?;
        let ids: Vec<String> = views.into_iter().map(|v| v.document.id).collect();
        let table = svc::render_documents(conn, &filter)?;
        Ok((ids, table))
    })?;
    let order = pick_rows(available, ids, "单据")?;
    render_table(table, order)
}

fn render_payments(ctx: &CoreContext, ids: Option<&[String]>) -> ApiResult<Value> {
    let filter = payments::PaymentFilter {
        limit: Some(PASTE_MAX_ROWS + 1),
        ..Default::default()
    };
    let (available, table) = ctx.db.with_conn(|conn| {
        let views = payments::list(conn, &filter)?;
        let ids: Vec<String> = views.into_iter().map(|v| v.payment.id).collect();
        let table = svc::render_payments(conn, &filter)?;
        Ok((ids, table))
    })?;
    let order = pick_rows(available, ids, "资金流水")?;
    render_table(table, order)
}

/// 上限判定 + `ids` → 行下标（0 基，按用户给的顺序、去重保首）。
///
/// `available` 已按 filter 取到「最多上限 + 1 行」：其长度超过上限就说明还有更多行，
/// 报错不猜总数（探到 `上限 + 1` 即停，避免为了报个精确数字把全表捞出来）。
fn pick_rows(
    available: Vec<String>,
    wanted: Option<&[String]>,
    label: &str,
) -> ApiResult<Option<Vec<usize>>> {
    if available.len() > PASTE_MAX_ROWS {
        return Err(ApiError::plain(
            "invalid_args",
            format!(
                "{label}超过单次上限 {PASTE_MAX_ROWS} 行；请先用筛选（方向 / 往来对象 / 项目 / 状态）缩小范围，或用 ids 指定要导出的行（不做静默截断）"
            ),
        ));
    }
    let Some(wanted) = wanted else {
        return Ok(None);
    };

    let mut order = Vec::with_capacity(wanted.len());
    for id in wanted {
        let position = available
            .iter()
            .position(|candidate| candidate == id)
            .ok_or_else(|| {
                ApiError::plain(
                    "not_found",
                    format!("{label} {id} 不存在（或不在当前可导出的范围内）"),
                )
            })?;
        if !order.contains(&position) {
            order.push(position);
        }
    }
    Ok(Some(order))
}

/// `PasteTable` → JSON：有问题走「整批拒出」四键分支，没问题才拼 TSV。
fn render_table(table: svc::PasteTable, order: Option<Vec<usize>>) -> ApiResult<Value> {
    let svc::PasteTable {
        header,
        rows: all_rows,
        problems: all_problems,
    } = table;

    let (rows, problems) = match order {
        None => (all_rows, all_problems),
        Some(order) => {
            let rows: Vec<Vec<String>> = order
                .iter()
                .filter_map(|&index| all_rows.get(index).cloned())
                .collect();
            // 行号按导出顺序重编（1 基）：界面显示「第几行」必须是用户看到的第几行。
            let problems: Vec<svc::PasteProblem> = all_problems
                .into_iter()
                .filter_map(|mut problem| {
                    order
                        .iter()
                        .position(|&index| index + 1 == problem.row)
                        .map(|position| {
                            problem.row = position + 1;
                            problem
                        })
                })
                .collect();
            (rows, problems)
        }
    };

    if !problems.is_empty() {
        let items: Vec<Value> = problems
            .iter()
            .map(|p| json!({"row": p.row, "column": p.column, "message": p.message}))
            .collect();
        return Ok(json!({
            "header": [],
            "rows": [],
            "rowCount": 0,
            "problems": items,
        }));
    }

    let row_count = rows.len();
    let selected = svc::PasteTable {
        header,
        rows,
        problems: Vec::new(),
    };
    // TSV 只由服务层拼：本层不 `join("\t")`，避免第二套拼法分叉。
    let tsv = crate::core(selected.to_tsv())?;
    Ok(json!({
        "header": selected.header,
        "rows": selected.rows,
        "rowCount": row_count,
        "tsv": tsv,
    }))
}

/// 业务类型 → 角色（21 项）与角色中文名（7 项），供界面按角色分组并在表头写组名。
///
/// 词表与角色都来自 `crates/voucher-core/src/db/schema.rs` 的 `BIZ_TYPE_ROLES`
/// （与 DDL 的 CHECK、`v_biz_type_role` 视图同源），本层不手抄。
pub fn biz_type_roles() -> Map<String, Value> {
    voucher_core::db::schema::BIZ_TYPE_ROLES
        .iter()
        .map(|(biz_type, role)| ((*biz_type).to_string(), Value::String((*role).to_string())))
        .collect()
}

/// 角色中文名：键是 `BIZ_TYPE_ROLES` 的 role 值，7 个不多不少。
///
/// 用数组而不是 map 定义，是为了把「展示顺序」也定下来（JSON 对象键序不保证）；
/// 输出时再转成对象给前端查表用。
pub const ROLE_LABELS: &[(&str, &str)] = &[
    ("revenue", "收入"),
    ("cost", "项目成本"),
    ("investment", "投资"),
    ("expense", "期间费用"),
    ("electricity", "电费"),
    ("transfer", "不进损益"),
    ("unclassified", "未分类"),
];

/// [`ROLE_LABELS`] 的对象形态（给 `biz_type_list` 的出参用）。
pub fn role_labels() -> Map<String, Value> {
    ROLE_LABELS
        .iter()
        .map(|(role, label)| ((*role).to_string(), Value::String((*label).to_string())))
        .collect()
}

/// 便于其它模块（含测试）复用入参解析：整对象反序列化，未知字段忽略。
pub fn parse_query(args: &Value) -> ApiResult<PasteQuery> {
    input(args)
}
