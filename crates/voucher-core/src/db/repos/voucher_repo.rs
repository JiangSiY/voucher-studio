//! 凭证仓储

use std::collections::HashMap;

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

use crate::models::{NewVoucher, Voucher, VoucherStatus, VoucherUpdate};
use crate::services::doc_kind::DocKind;
use crate::utils::paths::{now_iso, today};
use crate::{CoreError, Result};

/// 列表查询条件
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct VoucherQuery {
    pub status: Option<VoucherStatus>,
    /// v0.22（2026-10-17）：状态**多选**（`IN (...)`）。与 `status` 并存：单值仍走 `status`，
    /// 多选走这里；两者同时给时以 `statuses` 为准（列表页多选下拉用）。
    #[serde(default)]
    pub statuses: Vec<String>,
    /// 编号/摘要/备注/标签 关键词
    pub keyword: Option<String>,
    pub date_from: Option<String>,
    pub date_to: Option<String>,
    /// 关键词同时匹配附件 OCR 文本（搜索页进入编辑页后「上一张/下一张」
    /// 与搜索结果同口径，连续核对不跳过仅 OCR 命中的凭证）
    pub include_ocr: bool,
    /// 从 1 开始
    pub page: u32,
    pub page_size: u32,

    // ---- v0.18 扩维：把"待办卡/图表"精确下钻所需的维度补齐 ----
    // 此前只能按状态/关键词/日期筛，标签与对方只能模糊匹配、金额与 OCR 状态无法筛，
    // 于是"未填金额 3 张"这类待办点进去只能给一个近似列表。
    /// **精确**标签筛选：命中其中**任一**标签（多选为"或"；与关键词的模糊匹配区分开）
    pub tags: Vec<String>,
    /// **精确**对方账户筛选（整串相等）
    pub counterparty: Option<String>,
    /// 金额区间（分）；`amount_empty=true` 时优先按"金额为空"筛，忽略区间
    pub amount_from: Option<i64>,
    pub amount_to: Option<i64>,
    /// 只筛金额为空的凭证（对应"未填金额"待办）
    pub amount_empty: bool,
    /// 只筛对方账户未填的凭证（对应月度透视里的「(未填)」行）
    pub counterparty_empty: bool,
    /// 只筛"陈旧"凭证：`updated_at` 早于「现在 − N 天」（对应收件箱的"陈旧草稿"待办，
    /// 与 `dashboard_todos.stale_drafts` 同口径；2026-09-27 审计 P1-2）
    pub stale_days: Option<u32>,
    /// 附件 OCR 状态：`pending` / `running` / `done` / `failed`（对应"待识别"待办）。
    /// **支持多值**（逗号分隔，任一命中）——收件箱的"待识别"计数含 `pending + failed`，
    /// 下钻必须能带上两者，否则「计数 3 张、点进去 1 张」（2026-09-27 审计 P1-1）。
    pub ocr_status: Option<String>,
    /// 导出覆盖度：`never`（从未导出）| `any`（导出过）
    pub exported: Option<String>,
    /// v0.22 关联维度：`true` 只筛「**未被佐证**」的凭证（既没有任何关联、也不属于任何事项组）；
    /// `false` 只筛"已有佐证"的；`None` 不筛。对应收件箱/列表的"付款截图缺说明"待办。
    pub unlinked: Option<bool>,
    /// v0.22 收支方向：`true` 只筛**没有任何收支方向标签**（`收入`/`支出`）的凭证。
    /// 「收入/支出」两个方向本身的筛选走既有的 `tags`（精确等值，任一命中）。
    pub direction_none: bool,
    /// v0.22.3：只筛**无图凭证**（没有任何附件）——洞察「数据健康」卡的「无图凭证」下钻。
    /// 「一张图片就是一张凭证」是主线，但说明条目 / 备忘 / 分割单本来没有图片；
    /// 该维度既能找出"忘了补图"的，也是说明条目的自然视图。
    pub no_image: bool,
    /// 批三补口：只筛**至少有一个附件**的凭证（不筛 mime，与 `thumbs` 的旧口径一致）。
    /// 与 `no_image` 互为反面；两者同时为 true 时 SQL 会同时命中 EXISTS 与 NOT EXISTS，
    /// 结果为空集（调用方语义矛盾，不额外报错，记此注释即可）。
    pub has_attachment: bool,
    /// v0.27：台账入账标记（`ledger_booked_at` 非空）。
    pub booked: Option<bool>,
    /// v0.27：导入批次筛选。
    pub batch_id: Option<i64>,
    /// v0.27：是否属于「凭证必填」的新条目；`false` 只筛迁移豁免的历史无图条目。
    pub attachment_required: Option<bool>,
    /// 排序：固定列集合 + `asc|desc`（批三扩展；非法值在 `build_filter_where` 入口拒绝）。
    ///
    /// 兼容历史 5 个取值：`date_desc`（默认）、`date_asc`、`updated_desc`、`amount_desc`、`amount_asc`。
    /// 新增列：`counterparty`、`description`、`created_at`、`updated_at`、`exported_at`、`status`。
    pub sort: Option<String>,
    /// 批二：按文档类型筛选（七类小写代码；空串表示「未分类」= 无 voucher_ext 行或 doc_type 无法映射）。
    /// 空数组 = 不按类型筛；元素在 `build_filter_where` 入口统一走白名单校验。
    pub doc_kinds: Vec<String>,
    /// 批三：分组键（`doc_kind` / `category` / `counterparty` / `status` / `date_month`）。
    /// `None` = 不分组，列表 SQL 与历史逐字一致；`Some` = 先按组排序、组内再按 `sort`，最后分页。
    pub group_by: Option<String>,
}

/// 批三：分组键白名单（顺序即界面展示顺序）。
pub const GROUP_BY_VALUES: &[&str] = &[
    "doc_kind",
    "category",
    "counterparty",
    "status",
    "date_month",
];

/// 批三：排序白名单（全部允许的字符串；错误信息里原样列出）。
pub const SORT_VALUES: &[&str] = &[
    "date_desc",
    "date_asc",
    "amount_desc",
    "amount_asc",
    "counterparty_desc",
    "counterparty_asc",
    "description_desc",
    "description_asc",
    "created_at_desc",
    "created_at_asc",
    "updated_at_desc",
    "updated_at_asc",
    // 兼容批三前的历史排序值（前端旧代码/旧测试仍可能传）。
    "updated_desc",
    "exported_at_desc",
    "exported_at_asc",
    "status_desc",
    "status_asc",
];

/// 批三：分组后的组键与组内条数（组头渲染与「分组条数之和 = total」断言用）。
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct VoucherGroupCount {
    pub key: String,
    pub count: u64,
}

/// 批三：带分组的列表页（无分组仍走历史 `list`，本结构只在 `group_by` 时使用）。
#[derive(Debug, Clone, Default)]
pub struct VoucherListPage {
    pub items: Vec<Voucher>,
    pub total: u64,
    pub group_total: u64,
    pub groups: Vec<VoucherGroupCount>,
    /// voucher.id -> 组键；前端据此判断跨页组头是否延续（第 2 页首行同键则不重复组头）。
    pub group_keys: HashMap<i64, String>,
}

impl VoucherQuery {
    /// 校验 `doc_kinds` 白名单：七类小写代码或空串（未分类）。
    /// 非法值返回 `Invalid`，并在消息里列出可用取值（与 `DocKind::parse` 的措辞一致）。
    pub fn validate_doc_kinds(&self) -> Result<()> {
        for kind in &self.doc_kinds {
            if kind.is_empty() || DocKind::ALL.iter().any(|k| k.as_str() == kind) {
                continue;
            }
            let available: Vec<&str> = DocKind::ALL.iter().map(|k| k.as_str()).collect();
            return Err(CoreError::Invalid(format!(
                "未知的 doc_kind 筛选「{kind}」（可用：{}；空串=未分类）",
                available.join(" / ")
            )));
        }
        Ok(())
    }

    /// 校验分组键白名单；非法值列出可用值。
    pub fn validate_group_by(&self) -> Result<()> {
        let Some(g) = self.group_by.as_deref() else {
            return Ok(());
        };
        if GROUP_BY_VALUES.contains(&g) {
            return Ok(());
        }
        Err(CoreError::Invalid(format!(
            "未知的分组键「{g}」（可用：{}）",
            GROUP_BY_VALUES.join(" / ")
        )))
    }

    /// 校验排序白名单；历史 5 个取值仍兼容。
    pub fn validate_sort(&self) -> Result<()> {
        let Some(s) = self.sort.as_deref() else {
            return Ok(());
        };
        if SORT_VALUES.contains(&s) {
            return Ok(());
        }
        Err(CoreError::Invalid(format!(
            "未知的排序值「{s}」（可用：{}）",
            SORT_VALUES.join(" / ")
        )))
    }

    /// 排序项（不含 `ORDER BY`）。所有分支都带 id 兜底，保证跨页稳定。
    fn sort_terms(&self) -> Result<String> {
        self.validate_sort()?;
        let terms = match self.sort.as_deref().unwrap_or("date_desc") {
            "date_asc" => "voucher_date ASC, id ASC",
            "date_desc" => "voucher_date DESC, id DESC",
            // 金额为空的排在最后（NULL 在 SQLite 的 ASC 里最小，DESC 里最大 → 显式处理）
            "amount_desc" => "amount_cents IS NULL, amount_cents DESC, id DESC",
            "amount_asc" => "amount_cents IS NULL, amount_cents ASC, id DESC",
            "counterparty_desc" => "counterparty DESC, id DESC",
            "counterparty_asc" => "counterparty ASC, id ASC",
            "description_desc" => "description DESC, id DESC",
            "description_asc" => "description ASC, id ASC",
            "created_at_desc" => "created_at DESC, id DESC",
            "created_at_asc" => "created_at ASC, id ASC",
            "updated_at_desc" | "updated_desc" => "updated_at DESC, id DESC",
            "updated_at_asc" => "updated_at ASC, id ASC",
            "exported_at_desc" => "EXPORTED_AT IS NULL, EXPORTED_AT DESC, id DESC",
            "exported_at_asc" => "EXPORTED_AT IS NULL, EXPORTED_AT ASC, id ASC",
            "status_desc" => "status DESC, id DESC",
            "status_asc" => "status ASC, id ASC",
            // validate_sort 已拦截；保留兜底避免未来漏改时静默按默认排序。
            _ => "voucher_date DESC, id DESC",
        };
        Ok(terms.replace(
            "EXPORTED_AT",
            "(SELECT MAX(eb.created_at) FROM export_items ei \
             JOIN export_batches eb ON eb.id = ei.batch_id \
             WHERE ei.voucher_id = vouchers.id)",
        ))
    }

    /// 分组表达式（与 `DocKind::from_doc_type` 的读时映射同口径）。
    fn group_expr(&self) -> Result<&'static str> {
        self.validate_group_by()?;
        let expr = match self.group_by.as_deref() {
            None => return Err(CoreError::Invalid("未指定分组键".into())),
            Some("doc_kind") => {
                "CASE (SELECT ve.doc_type FROM voucher_ext ve \
                  WHERE ve.voucher_id = vouchers.id AND ve.deleted_at IS NULL) \
                  WHEN '应收' THEN 'receivable' \
                  WHEN '应付' THEN 'payable' \
                  WHEN '电费' THEN 'utility' \
                  WHEN '合同' THEN 'contract' \
                  WHEN '发票' THEN 'invoice' \
                  WHEN '资金收' THEN 'receipt' \
                  WHEN '资金付' THEN 'payment' \
                  ELSE '' END"
            }
            Some("category") => {
                "COALESCE((SELECT ve.category FROM voucher_ext ve \
                  WHERE ve.voucher_id = vouchers.id AND ve.deleted_at IS NULL), '')"
            }
            Some("counterparty") => "COALESCE(TRIM(vouchers.counterparty), '')",
            Some("status") => "vouchers.status",
            Some("date_month") => "substr(vouchers.voucher_date, 1, 7)",
            // validate_group_by 已拦截。
            Some(_) => "",
        };
        Ok(expr)
    }

    /// 分组方向：月份按新到旧；其余按键升序（空串自然排最前）。
    fn group_dir(&self) -> &'static str {
        match self.group_by.as_deref() {
            // 月份组的方向跟随日期排序，保证「组头顺序」与「行顺序」一致。
            Some("date_month") => {
                if self.sort.as_deref() == Some("date_asc") {
                    "ASC"
                } else {
                    "DESC"
                }
            }
            _ => "ASC",
        }
    }

    /// ORDER BY 子句。无分组时与历史逐字一致；有分组时先组、组内再排序。
    fn order_by(&self) -> Result<String> {
        let sort = self.sort_terms()?;
        if self.group_by.is_none() {
            return Ok(format!("ORDER BY {sort}"));
        }
        // 月份组按日期排序即可保证同月连续（ISO 日期字典序=时间序），且能走
        // `idx_vouchers_date` 覆盖索引，不产生全表 TEMP B-TREE。
        if self.group_by.as_deref() == Some("date_month")
            && matches!(
                self.sort.as_deref().unwrap_or("date_desc"),
                "date_asc" | "date_desc"
            )
        {
            return Ok(format!("ORDER BY {sort}"));
        }
        let group = self.group_expr()?;
        Ok(format!("ORDER BY {group} {}, {sort}", self.group_dir()))
    }
}

impl VoucherQuery {
    fn page_size(&self) -> u32 {
        if self.page_size == 0 {
            20
        } else {
            // 命令层没有别的上限；直接调用 API 可以传 u32::MAX。给分页一个硬上限，
            // 避免单次响应把整库拉回内存（前端正常页大小仍不受影响）。
            self.page_size.min(200)
        }
    }

    fn page(&self) -> u32 {
        if self.page == 0 {
            1
        } else {
            self.page
        }
    }
}

/// 列表/详情旁挂的行级元数据（v0.27）。
///
/// 为什么不塞进 `Voucher`：`ledger_booked_at` 与 `import_batch_id` 是台账流程状态，
/// 不属于凭证本体；加字段会波及全仓大量 `Voucher {` 字面量与夹具，故旁挂。
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RowMeta {
    pub booked: bool,
    pub batch_id: Option<i64>,
    pub attachment_required: bool,
    /// 批二：读时由 `voucher_ext.doc_type` 派生；无扩展行或无法映射时为 `""`（前端显示「未分类」）。
    pub doc_kind: String,
}

/// 批量取行级元数据；ids 为空时返回空 map。
pub fn row_meta(conn: &Connection, ids: &[i64]) -> Result<HashMap<i64, RowMeta>> {
    let mut out = HashMap::new();
    for chunk in ids.chunks(500) {
        let placeholders = vec!["?"; chunk.len()].join(",");
        let sql = format!(
            "SELECT vouchers.id, vouchers.ledger_booked_at IS NOT NULL, vouchers.import_batch_id,
                    vouchers.attachment_required, COALESCE(ve.doc_type, '')
             FROM vouchers
             LEFT JOIN voucher_ext ve ON ve.voucher_id = vouchers.id AND ve.deleted_at IS NULL
             WHERE vouchers.id IN ({placeholders})"
        );
        let mut stmt = conn.prepare(&sql)?;
        let mut rows = stmt.query(rusqlite::params_from_iter(chunk.iter()))?;
        while let Some(r) = rows.next()? {
            let booked: i64 = r.get(1)?;
            let doc_type: String = r.get(4)?;
            out.insert(
                r.get(0)?,
                RowMeta {
                    booked: booked != 0,
                    batch_id: r.get(2)?,
                    attachment_required: r.get::<_, i64>(3)? != 0,
                    doc_kind: DocKind::from_doc_type(&doc_type)
                        .map(|k| k.as_str().to_string())
                        .unwrap_or_default(),
                },
            );
        }
    }
    Ok(out)
}

/// 统计（仪表盘用）
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VoucherStats {
    pub total: i64,
    pub draft: i64,
    pub reviewed: i64,
    pub exported: i64,
    pub archived: i64,
    pub attachments: i64,
    pub this_month: i64,
}

/// 全列清单（dedup / reconcile 等服务层查询共用，保证行映射口径唯一）
pub(crate) const COLS: &str =
    "id, voucher_no, voucher_date, description, counterparty, amount_cents, status, tags, note, ledger_ref, created_at, updated_at";

/// 行 → Voucher 唯一映射（vouchers 表结构变更只需改这一处）
///
/// 两处降级都是**容错但留痕**（审计 A-9，2026-09-27）：`tags` 列由本仓写入时必定是合法 JSON
/// （写入侧一律 `serde_json::to_string`），`status` 列还有 `CHECK` 约束；真走到降级分支说明
/// 库被外部工具改过或迁移出错。旧实现在这里静默吞掉（`unwrap_or_default`），于是"标签筛不出
/// 东西"会被当成功能问题查——现在会写一条告警日志（含凭证 id 与原因）。
///
/// 注意签名是 `rusqlite::Result`（`serde_json::Error` 塞不进 `?` 链），故只能降级 + 告警；
/// 硬失败需要改签名并波及所有行映射调用点，收益不抵成本。
pub(crate) fn row_to_voucher(row: &rusqlite::Row<'_>) -> rusqlite::Result<Voucher> {
    let id: i64 = row.get(0)?;
    let tags_json: String = row.get(7)?;
    let status: String = row.get(6)?;
    Ok(Voucher {
        id,
        voucher_no: row.get(1)?,
        voucher_date: row.get(2)?,
        description: row.get(3)?,
        counterparty: row.get(4)?,
        amount_cents: row.get(5)?,
        status: match VoucherStatus::parse(&status) {
            Some(s) => s,
            None => {
                log::warn!(
                    "凭证 {id} 的 status 无法识别（'{status}'）——按草稿处理；库可能被外部工具改过"
                );
                VoucherStatus::Draft
            }
        },
        tags: match serde_json::from_str::<Vec<String>>(&tags_json) {
            Ok(tags) => tags,
            Err(e) => {
                log::warn!(
                    "凭证 {id} 的 tags 不是合法 JSON 数组（{e}）——按空标签处理；标签精确筛选与重复判定证据会因此少一个维度"
                );
                Vec::new()
            }
        },
        note: row.get(8)?,
        ledger_ref: row.get(9)?,
        created_at: row.get(10)?,
        updated_at: row.get(11)?,
    })
}

pub fn insert(conn: &Connection, v: &NewVoucher) -> Result<Voucher> {
    let now = now_iso();
    let date = if v.voucher_date.trim().is_empty() {
        today()
    } else {
        v.voucher_date.clone()
    };
    let status = v.status.unwrap_or(VoucherStatus::Draft);
    conn.execute(
        "INSERT INTO vouchers (voucher_no, voucher_date, description, counterparty, amount_cents, status, tags, note, ledger_ref, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10)",
        params![
            v.voucher_no,
            date,
            v.description,
            v.counterparty,
            v.amount_cents,
            status.as_str(),
            serde_json::to_string(&v.tags)?,
            v.note,
            v.ledger_ref,
            now
        ],
    )?;
    get(conn, conn.last_insert_rowid())?
        .ok_or_else(|| CoreError::Invalid("凭证插入后读取失败".into()))
}

pub fn get(conn: &Connection, id: i64) -> Result<Option<Voucher>> {
    let mut stmt = conn.prepare(&format!("SELECT {COLS} FROM vouchers WHERE id = ?1"))?;
    let mut rows = stmt.query(params![id])?;
    Ok(match rows.next()? {
        Some(r) => Some(row_to_voucher(r)?),
        None => None,
    })
}

pub fn get_by_no(conn: &Connection, voucher_no: &str) -> Result<Option<Voucher>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLS} FROM vouchers WHERE voucher_no = ?1"
    ))?;
    let mut rows = stmt.query(params![voucher_no])?;
    Ok(match rows.next()? {
        Some(r) => Some(row_to_voucher(r)?),
        None => None,
    })
}

/// 按台账关联键查找凭证（幂等导入核心查询）
pub fn find_by_ledger_ref(conn: &Connection, ledger_ref: &str) -> Result<Option<Voucher>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLS} FROM vouchers WHERE ledger_ref = ?1"
    ))?;
    let mut rows = stmt.query(params![ledger_ref])?;
    Ok(match rows.next()? {
        Some(r) => Some(row_to_voucher(r)?),
        None => None,
    })
}

/// 返回是否确实更新
pub fn update(conn: &Connection, id: i64, u: &VoucherUpdate) -> Result<bool> {
    let current = match get(conn, id)? {
        Some(v) => v,
        None => return Ok(false),
    };
    let old_no = current.voucher_no.clone();
    // 空编号视为「不修改」（防御：空串会破坏 NOT NULL UNIQUE 语义）
    let voucher_no = match u.voucher_no.as_deref().map(str::trim) {
        Some(no) if !no.is_empty() => {
            if no != old_no && get_by_no(conn, no)?.is_some() {
                return Err(CoreError::Invalid(format!("凭证编号 {no} 已存在")));
            }
            no.to_string()
        }
        _ => old_no.clone(),
    };
    let amount_cents = if u.clear_amount {
        None
    } else {
        u.amount_cents.or(current.amount_cents)
    };
    let status = u.status.unwrap_or(current.status).as_str();
    let tags = match &u.tags {
        Some(t) => serde_json::to_string(t)?,
        None => serde_json::to_string(&current.tags)?,
    };
    // ledger_ref：Some 覆盖，None 保持不变（与 note 同口径，避免误清空幂等键）
    let ledger_ref = u.ledger_ref.clone().or(current.ledger_ref);
    let n = conn.execute(
        "UPDATE vouchers SET voucher_no=?1, voucher_date=?2, description=?3, counterparty=?4, amount_cents=?5,
         status=?6, tags=?7, note=?8, ledger_ref=?9, updated_at=?10 WHERE id=?11",
        params![
            voucher_no,
            u.voucher_date.clone().unwrap_or(current.voucher_date),
            u.description.clone().unwrap_or(current.description),
            u.counterparty.clone().unwrap_or(current.counterparty),
            amount_cents,
            status,
            tags,
            u.note.clone().unwrap_or(current.note),
            ledger_ref,
            now_iso(),
            id
        ],
    )?;
    Ok(n > 0)
}

pub fn delete(conn: &Connection, id: i64) -> Result<bool> {
    let n = conn.execute("DELETE FROM vouchers WHERE id = ?1", params![id])?;
    Ok(n > 0)
}

pub fn set_status(conn: &Connection, id: i64, status: VoucherStatus) -> Result<()> {
    conn.execute(
        "UPDATE vouchers SET status=?1, updated_at=?2 WHERE id=?3",
        params![status.as_str(), now_iso(), id],
    )?;
    Ok(())
}

/// 标记某条目是否必须有凭证图片（补图后置 1；迁移豁免的历史条目为 0）。
pub fn set_attachment_required(conn: &Connection, id: i64, required: bool) -> Result<()> {
    conn.execute(
        "UPDATE vouchers SET attachment_required=?1, updated_at=?2 WHERE id=?3",
        params![i64::from(required), now_iso(), id],
    )?;
    Ok(())
}

/// 分页列表，返回 (当前页数据, 总条数)
pub fn list(conn: &Connection, q: &VoucherQuery) -> Result<(Vec<Voucher>, u64)> {
    let (where_sql, bind) = build_filter_where(q)?;
    let order = q.order_by()?;

    let total: u64 = conn.query_row(
        &format!("SELECT COUNT(*) FROM vouchers {where_sql}"),
        rusqlite::params_from_iter(bind.iter()),
        |r| r.get::<_, i64>(0),
    )? as u64;

    let page_size = q.page_size();
    let page = q.page().max(1);
    let offset = u64::from(page - 1)
        .saturating_mul(u64::from(page_size))
        .min(i64::MAX as u64) as i64;
    let sql = format!(
        "SELECT {COLS} FROM vouchers {where_sql} {order} LIMIT {page_size} OFFSET {offset}"
    );
    let mut stmt = conn.prepare(&sql)?;
    let mut rows = stmt.query(rusqlite::params_from_iter(bind.iter()))?;
    let mut items = Vec::new();
    while let Some(r) = rows.next()? {
        items.push(row_to_voucher(r)?);
    }
    Ok((items, total))
}

/// 批三：带分组的列表页（先分组、组内排序、再分页）。
///
/// 与 `list` 分开实现，保证**不传分组时**走 `list` 的历史 SQL（逐字不变）。
/// 返回每行的组键与组内条数，前端据此渲染组头；第 2 页若首行键等于第 1 页末行键，
/// 即表示同一组跨页延续，不应重复组头。
/// 供命令层直接分组的便捷包装；DB 访问仍留在仓储层。
pub fn list_grouped_ctx(ctx: &crate::CoreContext, q: &VoucherQuery) -> Result<VoucherListPage> {
    ctx.db.with_conn(|conn| list_grouped(conn, q))
}

pub fn list_grouped(conn: &Connection, q: &VoucherQuery) -> Result<VoucherListPage> {
    if q.group_by.is_none() {
        return Err(CoreError::Invalid("未指定分组键".into()));
    }
    let (where_sql, bind) = build_filter_where(q)?;
    let group = q.group_expr()?;
    // 组内排序：不再重复组键，直接按用户排序；这样每组的页查询能走
    // `idx_vouchers_date` 等索引，避免对全表做 ORDER BY 临时表。
    let within = format!("ORDER BY {}", q.sort_terms()?);

    let total: u64 = conn.query_row(
        &format!("SELECT COUNT(*) FROM vouchers {where_sql}"),
        rusqlite::params_from_iter(bind.iter()),
        |r| r.get::<_, i64>(0),
    )? as u64;

    let groups_sql = format!(
        "SELECT {group} AS group_key, COUNT(*) FROM vouchers {where_sql} \
         GROUP BY group_key ORDER BY group_key {}",
        q.group_dir()
    );
    let mut stmt = conn.prepare(&groups_sql)?;
    let mut rows = stmt.query(rusqlite::params_from_iter(bind.iter()))?;
    let mut groups = Vec::new();
    while let Some(r) = rows.next()? {
        groups.push(VoucherGroupCount {
            key: r.get(0)?,
            count: r.get::<_, i64>(1)?.max(0) as u64,
        });
    }
    let group_total = groups.len() as u64;

    let page_size = q.page_size() as u64;
    let page = q.page() as u64;
    let offset = page.saturating_sub(1).saturating_mul(page_size);
    let end = offset.saturating_add(page_size);
    let mut items = Vec::new();
    let mut group_keys = HashMap::new();
    let mut cursor = 0u64;
    for g in &groups {
        let group_start = cursor;
        let group_end = cursor + g.count;
        cursor = group_end;
        if group_end <= offset {
            continue;
        }
        if group_start >= end {
            break;
        }
        let local_offset = offset.saturating_sub(group_start);
        let local_limit = group_end.min(end) - group_start - local_offset;
        if local_limit == 0 {
            continue;
        }
        // 先按组取出本页所需的 id/行，再回表；WHERE 里的组表达式保证只扫该组。
        let connector = if where_sql.is_empty() { "WHERE" } else { "AND" };
        let sql = format!(
            "SELECT {COLS} FROM vouchers {where_sql} {connector} ({group}) = ? {within} \
             LIMIT {local_limit} OFFSET {local_offset}"
        );
        let mut stmt = conn.prepare(&sql)?;
        let mut rows = stmt.query(rusqlite::params_from_iter(
            bind.iter().chain(std::iter::once(&g.key)),
        ))?;
        while let Some(r) = rows.next()? {
            let v = row_to_voucher(r)?;
            group_keys.insert(v.id, g.key.clone());
            items.push(v);
        }
    }
    Ok(VoucherListPage {
        items,
        total,
        group_total,
        groups,
        group_keys,
    })
}

/// 按当前筛选**只取 id**（顺序与列表一致）。
///
/// 用途（v0.18 仪表盘批）：列表页「按筛选全选 N 条」——跨页选择集只需 id，
/// 不必把整页对象拉回前端；批删/批改仍是既有写路径，不新增写命令。
pub fn list_ids(conn: &Connection, q: &VoucherQuery) -> Result<Vec<i64>> {
    let (where_sql, bind) = build_filter_where(q)?;
    // 跨页全选只关心集合；顺序固定日期倒序，不随用户排序/分组变化。
    let order = "ORDER BY voucher_date DESC, id DESC";
    let sql = format!("SELECT id FROM vouchers {where_sql} {order}");
    let mut stmt = conn.prepare(&sql)?;
    let mut rows = stmt.query(rusqlite::params_from_iter(bind.iter()))?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        out.push(r.get(0)?);
    }
    Ok(out)
}

/// 按 id 集合批量取凭证（导出批次反查用；返回顺序与传入顺序一致，不存在的跳过）
pub fn get_many(conn: &Connection, ids: &[i64]) -> Result<Vec<Voucher>> {
    let mut out = Vec::with_capacity(ids.len());
    // IN 参数分批（SQLite 变量数上限保守取 500）
    for chunk in ids.chunks(500) {
        let placeholders = vec!["?"; chunk.len()].join(",");
        let sql = format!("SELECT {COLS} FROM vouchers WHERE id IN ({placeholders})");
        let mut stmt = conn.prepare(&sql)?;
        let mut rows = stmt.query(rusqlite::params_from_iter(chunk.iter()))?;
        let mut found: HashMap<i64, Voucher> = HashMap::new();
        while let Some(r) = rows.next()? {
            let v = row_to_voucher(r)?;
            found.insert(v.id, v);
        }
        // 保持传入顺序
        for id in chunk {
            if let Some(v) = found.remove(id) {
                out.push(v);
            }
        }
    }
    Ok(out)
}

/// 构造筛选 WHERE 子句（list 与 neighbor 共用同一口径，保证编辑页导航与列表所见一致）。
/// 返回 ("WHERE ..." 或空串, 绑定参数列表)。
fn build_filter_where(q: &VoucherQuery) -> Result<(String, Vec<String>)> {
    q.validate_doc_kinds()?;
    q.validate_group_by()?;
    q.validate_sort()?;
    let mut where_clauses: Vec<String> = Vec::new();
    let mut bind: Vec<String> = Vec::new();

    if !q.statuses.is_empty() {
        // 多选状态：IN (...)（顺序稳定，SQL 复用）
        let phs: Vec<String> = q
            .statuses
            .iter()
            .map(|s| {
                bind.push(s.clone());
                format!("?{}", bind.len())
            })
            .collect();
        where_clauses.push(format!("status IN ({})", phs.join(", ")));
    } else if let Some(s) = &q.status {
        where_clauses.push(format!("status = ?{}", bind.len() + 1));
        bind.push(s.as_str().to_string());
    }
    if let Some(k) = q
        .keyword
        .as_deref()
        .map(str::trim)
        .filter(|k| !k.is_empty())
    {
        let kw = format!("%{}%", escape_like(k));
        let i = bind.len() + 1;
        let mut cond = format!(
            "(voucher_no LIKE ?{i} ESCAPE '\\' OR description LIKE ?{i} ESCAPE '\\' OR counterparty LIKE ?{i} ESCAPE '\\' OR note LIKE ?{i} ESCAPE '\\' OR tags LIKE ?{i} ESCAPE '\\'"
        );
        if q.include_ocr {
            cond.push_str(&format!(
                " OR EXISTS (SELECT 1 FROM attachments a WHERE a.voucher_id = vouchers.id AND a.ocr_text LIKE ?{i} ESCAPE '\\')"
            ));
        }
        cond.push(')');
        where_clauses.push(cond);
        bind.push(kw);
    }
    if let Some(d) = &q.date_from {
        where_clauses.push(format!("voucher_date >= ?{}", bind.len() + 1));
        bind.push(d.clone());
    }
    if let Some(d) = &q.date_to {
        where_clauses.push(format!("voucher_date <= ?{}", bind.len() + 1));
        bind.push(d.clone());
    }
    // 精确标签：tags 是 JSON 数组文本，用 json_each 展开后等值匹配（任一命中即算）
    let tags: Vec<String> = q
        .tags
        .iter()
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .collect();
    if !tags.is_empty() {
        let ph: Vec<String> = tags
            .iter()
            .map(|t| {
                bind.push(t.clone());
                format!("?{}", bind.len())
            })
            .collect();
        where_clauses.push(format!(
            "EXISTS (SELECT 1 FROM json_each(vouchers.tags) je WHERE je.value IN ({}))",
            ph.join(",")
        ));
    }
    if q.counterparty_empty {
        where_clauses.push("TRIM(COALESCE(counterparty,'')) = ''".to_string());
    } else if let Some(cp) = q
        .counterparty
        .as_deref()
        .map(str::trim)
        .filter(|c| !c.is_empty())
    {
        where_clauses.push(format!("TRIM(counterparty) = ?{}", bind.len() + 1));
        bind.push(cp.to_string());
    }
    if q.amount_empty {
        where_clauses.push("amount_cents IS NULL".to_string());
    } else {
        if let Some(from) = q.amount_from {
            where_clauses.push(format!("amount_cents >= ?{}", bind.len() + 1));
            bind.push(from.to_string());
        }
        if let Some(to) = q.amount_to {
            where_clauses.push(format!("amount_cents <= ?{}", bind.len() + 1));
            bind.push(to.to_string());
        }
    }
    // OCR 状态：逗号分隔的多值（任一命中即算）——与"待识别"计数的口径对齐
    let statuses: Vec<String> = q
        .ocr_status
        .as_deref()
        .unwrap_or("")
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    if !statuses.is_empty() {
        let ph: Vec<String> = statuses
            .iter()
            .map(|s| {
                bind.push(s.clone());
                format!("?{}", bind.len())
            })
            .collect();
        where_clauses.push(format!(
            "EXISTS (SELECT 1 FROM attachments a WHERE a.voucher_id = vouchers.id AND a.ocr_status IN ({}))",
            ph.join(",")
        ));
    }

    // 陈旧草稿：`updated_at` 早于"当前时刻 − N 天"（收件箱的"陈旧草稿"计数同口径）
    if let Some(days) = q.stale_days.filter(|d| *d > 0) {
        where_clauses.push(format!("updated_at < ?{}", bind.len() + 1));
        bind.push(
            (chrono::Utc::now() - chrono::Duration::days(i64::from(days)))
                .format("%Y-%m-%dT%H:%M:%S")
                .to_string(),
        );
    }
    // v0.22 收支方向：「未标」＝标签数组里既没有「收入」也没有「支出」。
    // json_valid 兜底：脏数据（非法 JSON）视为"未标"而不是让整个查询报错。
    if q.direction_none {
        where_clauses.push(
            "(COALESCE(json_valid(vouchers.tags), 0) = 0
              OR NOT EXISTS (SELECT 1 FROM json_each(vouchers.tags) je
                             WHERE je.value IN ('收入','支出')))"
                .to_string(),
        );
    }

    // v0.27：入账 / 批次 / 凭证必填三个维度。
    match q.booked {
        Some(true) => where_clauses.push("ledger_booked_at IS NOT NULL".to_string()),
        Some(false) => where_clauses.push("ledger_booked_at IS NULL".to_string()),
        None => {}
    }
    if let Some(batch) = q.batch_id {
        where_clauses.push(format!("import_batch_id = ?{}", bind.len() + 1));
        bind.push(batch.to_string());
    }
    match q.attachment_required {
        Some(true) => where_clauses.push("attachment_required = 1".to_string()),
        Some(false) => where_clauses.push("attachment_required = 0".to_string()),
        None => {}
    }

    // 批二：按 doc_kind 筛选。SQL 必须与 `DocKind::from_doc_type` 的读时映射完全同口径：
    // - 七类各自对应既有 doc_type；仓库属台账维度，映射为未分类（§3.6）；
    // - 空串 = 无 voucher_ext 行、doc_type 为空、或 doc_type 无法映射（历史遗留值如「项目」）。
    if !q.doc_kinds.is_empty() {
        // 等价子查询（不用 JOIN）：避免 `updated_at` / `id` 等列名与 `voucher_ext` 冲突，
        // 也让「不传 doc_kinds」时 SQL 与历史逐字一致。
        let ext_doc_type = "(SELECT ve.doc_type FROM voucher_ext ve \
             WHERE ve.voucher_id = vouchers.id AND ve.deleted_at IS NULL)";
        let mut groups: Vec<String> = Vec::new();
        for kind in &q.doc_kinds {
            match kind.as_str() {
                "" => groups.push(format!(
                    "({ext_doc_type} IS NULL OR TRIM({ext_doc_type}) = '' OR {ext_doc_type} NOT IN ('应收','应付','电费','合同','发票','资金收','资金付'))"
                )),
                "receivable" => groups.push(format!("{ext_doc_type} = '应收'")),
                // §3.6：仓库是台账维度（11 仓库下拉 / 01 类型选项），不并入 payable。
                "payable" => groups.push(format!("{ext_doc_type} = '应付'")),
                "utility" => groups.push(format!("{ext_doc_type} = '电费'")),
                "contract" => groups.push(format!("{ext_doc_type} = '合同'")),
                "invoice" => groups.push(format!("{ext_doc_type} = '发票'")),
                "receipt" => groups.push(format!("{ext_doc_type} = '资金收'")),
                "payment" => groups.push(format!("{ext_doc_type} = '资金付'")),
                // validate_doc_kinds 已拦截；这里保留兜底，避免未来新增 DocKind 时静默漏筛。
                _ => groups.push("0 = 1".to_string()),
            }
        }
        where_clauses.push(format!("({})", groups.join(" OR ")));
    }

    // v0.22.3：无图凭证——没有任何附件。`attachments.voucher_id` 唯一索引保证每张最多一图，
    // 因此 EXISTS 即"有图"，NOT EXISTS 即"无图"。
    if q.no_image {
        where_clauses.push(
            "NOT EXISTS (SELECT 1 FROM attachments a WHERE a.voucher_id = vouchers.id)".to_string(),
        );
    }
    if q.has_attachment {
        where_clauses.push(
            "EXISTS (SELECT 1 FROM attachments a WHERE a.voucher_id = vouchers.id)".to_string(),
        );
    }

    // v0.22：关联维度——"未被佐证"＝既没有 `voucher_links`（任一方向）也不在任何事项组里。
    // 只改这一处即可覆盖 list / list_ids / neighbor（三者共用 `build_filter_where`），
    // 因此"位置/总数"与列表天然同口径。
    match q.unlinked {
        Some(true) => where_clauses.push(
            "NOT EXISTS (SELECT 1 FROM voucher_links vl WHERE vl.a_id = vouchers.id OR vl.b_id = vouchers.id)
             AND NOT EXISTS (SELECT 1 FROM voucher_group_items gi WHERE gi.voucher_id = vouchers.id)"
                .to_string(),
        ),
        Some(false) => where_clauses.push(
            "(EXISTS (SELECT 1 FROM voucher_links vl WHERE vl.a_id = vouchers.id OR vl.b_id = vouchers.id)
              OR EXISTS (SELECT 1 FROM voucher_group_items gi WHERE gi.voucher_id = vouchers.id))"
                .to_string(),
        ),
        None => {}
    }
    match q.exported.as_deref() {
        Some("never") => where_clauses.push(
            "NOT EXISTS (SELECT 1 FROM export_items ei WHERE ei.voucher_id = vouchers.id)"
                .to_string(),
        ),
        Some("any") => where_clauses.push(
            "EXISTS (SELECT 1 FROM export_items ei WHERE ei.voucher_id = vouchers.id)".to_string(),
        ),
        _ => {}
    }

    let where_sql = if where_clauses.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", where_clauses.join(" AND "))
    };
    Ok((where_sql, bind))
}

/// 相邻凭证信息（编辑页上下文导航用）
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VoucherNeighbor {
    /// 列表序上一张（更新；无则 None = 已是第一张）
    pub prev_id: Option<i64>,
    /// 列表序下一张（更早；无则 None = 已是最后一张）
    pub next_id: Option<i64>,
    /// 当前凭证在筛选结果中的位置（从 1 开始）
    pub position: u64,
    /// 筛选结果总数
    pub total: u64,
}

/// 同筛选/同排序（voucher_date DESC, id DESC，与 list 一致）下的相邻凭证与位置。
/// 当前凭证自身**不参与**筛选匹配——即使它已被筛除（如改状态后不再匹配 draft 筛选），
/// 仍以其键位为基准找相邻的匹配凭证，支撑「保存并下一张」的连续核对动线。
pub fn neighbor(conn: &Connection, id: i64, q: &VoucherQuery) -> Result<VoucherNeighbor> {
    let cur_date: String = conn
        .query_row(
            "SELECT voucher_date FROM vouchers WHERE id = ?1",
            params![id],
            |r| r.get(0),
        )
        .map_err(|_| CoreError::NotFound(format!("凭证 {id} 不存在")))?;

    let (where_sql, filter_bind) = build_filter_where(q)?;
    // 键参数（日期/ID）追加在筛选参数之后；同一条 SQL 内编号参数可复用
    let di = filter_bind.len() + 1;
    let ii = filter_bind.len() + 2;
    let mut bind: Vec<rusqlite::types::Value> = filter_bind
        .iter()
        .map(|s| rusqlite::types::Value::Text(s.clone()))
        .collect();
    bind.push(rusqlite::types::Value::Text(cur_date.clone()));
    bind.push(rusqlite::types::Value::Integer(id));

    // 筛选条件与键位条件拼接（筛选为空时键位条件顶上 WHERE）
    let combined = |key_cond: &str| -> String {
        if where_sql.is_empty() {
            format!("WHERE {key_cond}")
        } else {
            format!("{where_sql} AND {key_cond}")
        }
    };

    // 下一张 = 列表序更早（键更小）的第一条匹配凭证
    let next_sql = format!(
        "SELECT id FROM vouchers {} ORDER BY voucher_date DESC, id DESC LIMIT 1",
        combined(&format!(
            "(voucher_date < ?{di} OR (voucher_date = ?{di} AND id < ?{ii}))"
        ))
    );
    let next_id = query_optional_id(conn, &next_sql, &bind)?;

    // 上一张 = 列表序更新（键更大）的第一条匹配凭证
    let prev_sql = format!(
        "SELECT id FROM vouchers {} ORDER BY voucher_date ASC, id ASC LIMIT 1",
        combined(&format!(
            "(voucher_date > ?{di} OR (voucher_date = ?{di} AND id > ?{ii}))"
        ))
    );
    let prev_id = query_optional_id(conn, &prev_sql, &bind)?;

    // 位置 = 列表序更靠前（键更大）的匹配数 + 1
    let pos_sql = format!(
        "SELECT COUNT(*) FROM vouchers {}",
        combined(&format!(
            "(voucher_date > ?{di} OR (voucher_date = ?{di} AND id > ?{ii}))"
        ))
    );
    let before: i64 = conn.query_row(&pos_sql, rusqlite::params_from_iter(bind.iter()), |r| {
        r.get(0)
    })?;

    let total: i64 = conn.query_row(
        &format!("SELECT COUNT(*) FROM vouchers {where_sql}"),
        rusqlite::params_from_iter(filter_bind.iter()),
        |r| r.get(0),
    )?;

    Ok(VoucherNeighbor {
        prev_id,
        next_id,
        position: (before + 1).max(0) as u64,
        total: total.max(0) as u64,
    })
}

/// 单值 id 查询：无行返回 None，其余错误透传
fn query_optional_id(
    conn: &Connection,
    sql: &str,
    bind: &[rusqlite::types::Value],
) -> Result<Option<i64>> {
    match conn.query_row(sql, rusqlite::params_from_iter(bind.iter()), |r| r.get(0)) {
        Ok(id) => Ok(Some(id)),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// LIKE 通配符转义（配合 `ESCAPE '\'` 使用）
pub fn escape_like(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

/// 跨字段搜索：编号/摘要/备注/标签/附件 OCR 文本（对应 v4.3 的 `services/search.py`）
/// v0.11 支持组合筛选（日期范围 + 金额范围；None = 不过滤）
pub fn search(
    conn: &Connection,
    keyword: &str,
    filters: &SearchFilters,
    limit: u32,
) -> Result<Vec<Voucher>> {
    let kw = keyword.trim();
    if kw.is_empty() {
        return Ok(Vec::new());
    }
    let like = format!("%{}%", escape_like(kw));

    // v0.11 组合筛选：动态拼接 AND 子句（参数从 ?2 起绑定）
    let mut conds = Vec::new();
    let mut binds: Vec<Box<dyn rusqlite::ToSql>> = vec![Box::new(like)];
    if let Some(d) = filters.date_from.as_deref() {
        if !d.is_empty() {
            conds.push(format!("v.voucher_date >= ?{}", binds.len() + 1));
            binds.push(Box::new(d.to_string()));
        }
    }
    if let Some(d) = filters.date_to.as_deref() {
        if !d.is_empty() {
            conds.push(format!("v.voucher_date <= ?{}", binds.len() + 1));
            binds.push(Box::new(d.to_string()));
        }
    }
    if let Some(a) = filters.amount_from {
        conds.push(format!("v.amount_cents >= ?{}", binds.len() + 1));
        binds.push(Box::new(a));
    }
    if let Some(a) = filters.amount_to {
        conds.push(format!("v.amount_cents <= ?{}", binds.len() + 1));
        binds.push(Box::new(a));
    }
    let filter_sql = if conds.is_empty() {
        String::new()
    } else {
        format!(" AND ({})", conds.join(" AND "))
    };

    let sql = format!(
        "SELECT DISTINCT v.id, v.voucher_no, v.voucher_date, v.description, v.counterparty, v.amount_cents, v.status, v.tags, v.note, v.ledger_ref, v.created_at, v.updated_at
         FROM vouchers v
         LEFT JOIN attachments a ON a.voucher_id = v.id
         WHERE (v.voucher_no LIKE ?1 ESCAPE '\\'
            OR v.description LIKE ?1 ESCAPE '\\'
            OR v.counterparty LIKE ?1 ESCAPE '\\'
            OR v.note LIKE ?1 ESCAPE '\\'
            OR v.tags LIKE ?1 ESCAPE '\\'
            OR a.ocr_text LIKE ?1 ESCAPE '\\'){filter_sql}
         ORDER BY v.voucher_date DESC, v.id DESC
         LIMIT {limit}"
    );
    let mut stmt = conn.prepare(&sql)?;
    let mut rows = stmt.query(rusqlite::params_from_iter(binds.iter().map(|b| b.as_ref())))?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        out.push(row_to_voucher(r)?);
    }
    Ok(out)
}

/// v0.11 搜索组合筛选（全部 None = 不过滤；金额单位：分）
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SearchFilters {
    pub date_from: Option<String>,
    pub date_to: Option<String>,
    pub amount_from: Option<i64>,
    pub amount_to: Option<i64>,
}

/// 前缀计数：命名服务用它算当日序号
pub fn count_with_prefix(conn: &Connection, prefix: &str) -> Result<i64> {
    let like = format!("{}%", escape_like(prefix));
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM vouchers WHERE voucher_no LIKE ?1 ESCAPE '\\'",
        params![like],
        |r| r.get(0),
    )?)
}

/// v0.11：某自然年全部凭证 id（按日期+编号升序，年度报表批次明细用）
pub fn ids_of_year(conn: &Connection, year: i32) -> Result<Vec<i64>> {
    let mut stmt = conn.prepare(
        "SELECT id FROM vouchers WHERE substr(voucher_date, 1, 4) = ?1
         ORDER BY voucher_date, voucher_no",
    )?;
    let rows = stmt
        .query_map(params![format!("{year:04}")], |r| r.get::<_, i64>(0))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub fn stats(conn: &Connection) -> Result<VoucherStats> {
    let mut s = VoucherStats::default();
    let mut stmt = conn.prepare("SELECT status, COUNT(*) FROM vouchers GROUP BY status")?;
    let mut rows = stmt.query([])?;
    while let Some(r) = rows.next()? {
        let status: String = r.get(0)?;
        let count: i64 = r.get(1)?;
        s.total += count;
        match VoucherStatus::parse(&status) {
            Some(VoucherStatus::Draft) => s.draft = count,
            Some(VoucherStatus::Reviewed) => s.reviewed = count,
            Some(VoucherStatus::Exported) => s.exported = count,
            Some(VoucherStatus::Archived) => s.archived = count,
            None => {}
        }
    }
    s.attachments = conn.query_row("SELECT COUNT(*) FROM attachments", [], |r| r.get(0))?;
    let month_prefix = chrono::Local::now().format("%Y-%m").to_string();
    s.this_month = conn.query_row(
        "SELECT COUNT(*) FROM vouchers WHERE voucher_date LIKE ?1",
        params![format!("{month_prefix}%")],
        |r| r.get(0),
    )?;
    Ok(s)
}
