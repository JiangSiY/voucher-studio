//! 凭证管理核心服务（对应 v4.3 的 `services/voucher_mgr.py`，应用心脏）
//!
//! 所有写操作都走显式事务，并在修改/删除前落快照——数据是生命线。

use std::path::PathBuf;

use rusqlite::Connection;

pub use crate::db::repos::voucher_repo::RowMeta;
use crate::db::repos::voucher_repo::{VoucherNeighbor, VoucherQuery, VoucherStats};
use crate::db::repos::{attachment_repo, snapshot_repo, voucher_repo};
use crate::models::{
    Attachment, NewVoucher, Voucher, VoucherSnapshot, VoucherStatus, VoucherUpdate,
};
use crate::services::naming::NamingEngine;
use crate::{CoreContext, CoreError, Result};

/// 凭证详情（编辑页/详情页一次取全）
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VoucherDetail {
    pub voucher: Voucher,
    pub attachments: Vec<Attachment>,
    pub snapshots: Vec<VoucherSnapshot>,
    /// v0.27：入账 / 批次 / 凭证必填（旁挂，不污染 `Voucher` 模型）。
    pub row_meta: voucher_repo::RowMeta,
    /// 只提示不阻断的机器可读警示（当前只有「期间已锁」）。
    ///
    /// 读时派生、不落库：凭证日期落在已锁期间即有。判定复用 OCR 侧的
    /// `ocr_fields::annotate_period_lock_conn`，与预览路同源同文案，故自动填单
    /// 当时提示过的「期间已锁，请确认」在详情里也能看到（挂账 #92）。
    /// 只读——写库行为（日期照填、金额不动）完全不受影响。
    #[serde(default)]
    pub warnings: Vec<crate::services::ocr_fields::FieldWarning>,
}

pub fn create_voucher(ctx: &CoreContext, new: NewVoucher) -> Result<Voucher> {
    let cfg = ctx.config();
    let engine = NamingEngine::new(&cfg.naming.template);

    ctx.db.with_tx(|tx| {
        let date = if new.voucher_date.trim().is_empty() {
            crate::utils::paths::today()
        } else {
            validate_date(&new.voucher_date)?
        };
        // 封账红线必须落在唯一的新建入口：此前只有 create_with_attachment 在
        // 事务外单独检查，create_memo_voucher / 导入 / 台账路径都能绕过。
        crate::services::period::ensure_dates_open(tx, &[date.as_str()])?;

        let voucher_no = if new.voucher_no.trim().is_empty() {
            engine.next_no(tx, &date)?
        } else {
            let no = new.voucher_no.trim().to_string();
            if voucher_repo::get_by_no(tx, &no)?.is_some() {
                return Err(CoreError::Invalid(format!("凭证编号 {no} 已存在")));
            }
            no
        };

        let mut v = new.clone();
        v.voucher_no = voucher_no;
        v.voucher_date = date;
        let created = voucher_repo::insert(tx, &v)?;
        // v0.27：凡经本入口新建的条目都要求凭证图片（导入 / 建条目一致）；
        // 历史无图条目在迁移时已被回填为 0。
        voucher_repo::set_attachment_required(tx, created.id, true)?;
        voucher_repo::get(tx, created.id)?
            .ok_or_else(|| CoreError::Invalid("新建条目后读取失败".into()))
    })
}

/// v0.27：建条目并挂凭证（网页/桌面同一条写路径）。
///
/// 安全约束：只接受 `temp/uploads` 下的文件——网页端由 `/api/upload?mode=stage`
/// 落盘，桌面端由 `pick_image_paths` 先复制到同一目录；杜绝任意路径读文件。
/// 失败时删除刚建的条目并清理临时文件；成功时清理临时文件（已复制进 attachments）。
pub fn create_with_attachment(
    ctx: &CoreContext,
    new: NewVoucher,
    paths: &[PathBuf],
    run_ocr: bool,
) -> Result<VoucherDetail> {
    if paths.is_empty() {
        return Err(CoreError::Invalid("请选择凭证图片".into()));
    }
    if paths.len() > 1 {
        return Err(CoreError::Invalid(
            "一条记录只挂一张凭证；请选择一张图片".into(),
        ));
    }
    let upload_dir = ctx.paths.temp.join("uploads");
    std::fs::create_dir_all(&upload_dir)?;
    let upload_dir = upload_dir
        .canonicalize()
        .map_err(|e| CoreError::Invalid(format!("临时上传目录不可用：{e}")))?;
    let path = paths[0]
        .canonicalize()
        .map_err(|e| CoreError::Invalid(format!("凭证文件不可读：{e}")))?;
    if !path.starts_with(&upload_dir) {
        return Err(CoreError::Invalid(
            "只接受本次刚上传的临时文件；请重新选择".into(),
        ));
    }
    let date = if new.voucher_date.trim().is_empty() {
        crate::utils::paths::today()
    } else {
        new.voucher_date.clone()
    };
    ctx.db
        .with_conn(|c| crate::services::period::ensure_dates_open(c, &[date.as_str()]))?;

    let created = create_voucher(ctx, new)?;
    let cleanup = || {
        let _ = std::fs::remove_file(&path);
        if let Some(parent) = path.parent() {
            let _ = std::fs::remove_dir(parent);
        }
    };
    let imported = crate::services::ingestion::import_files(
        ctx,
        std::slice::from_ref(&path),
        Some(created.id),
        run_ocr,
    );
    match imported {
        Ok(_) => {
            let detail = get_detail(ctx, created.id)?;
            if detail.attachments.is_empty() {
                let _ = delete_vouchers(ctx, &[created.id]);
                cleanup();
                return Err(CoreError::Invalid(
                    "凭证图片未能挂上（可能与其他条目重复），条目未创建".into(),
                ));
            }
            cleanup();
            Ok(detail)
        }
        Err(e) => {
            let _ = delete_vouchers(ctx, &[created.id]);
            cleanup();
            Err(e)
        }
    }
}

/// 复核闸门：状态改成「已复核」之前，台账必填项必须齐全（Center v0.26）。
///
/// 为什么卡在状态而不是保存：草稿阶段允许边识别边补，**复核是「这张能入账了」的承诺**，
/// 缺口在这一刻拦住，台账/分录/导出才不会带着半张凭证往下走。
fn ensure_reviewable(tx: &Connection, v: &crate::models::Voucher) -> Result<()> {
    let b = crate::services::biz::load(tx, v.id)?;
    // 闸门只对「要入账的凭证」生效：
    // - 台账凭证（ledger_ref 非空）——它们最终要回写金蝶，字段缺一项都过不去；
    // - 或已经开始填台账字段的凭证（BizFields 非空）——填一半就复核是最常见的漏项。
    // 纯档案凭证（拍照存档、说明型无图凭证）不强制单据类型/分类：
    // 它们的「规范」是能被搜到、能打印，不是能入账。
    if v.ledger_ref.is_none() && b.is_empty() {
        return Ok(());
    }
    crate::services::biz::ensure_required(v, &b)
}

/// v0.27 凭证必填闸门：
/// - 入账 / 已导出 / 已归档：一律要求有附件（财务动作，无凭证不可发生）；
/// - 已复核：只对新条目（`attachment_required=1`）要求，迁移豁免的历史无图条目仍可复核。
fn ensure_attachment_gate(
    tx: &Connection,
    v: &crate::models::Voucher,
    target: VoucherStatus,
) -> Result<()> {
    if !attachment_repo::list_by_voucher(tx, v.id)?.is_empty() {
        return Ok(());
    }
    match target {
        VoucherStatus::Exported | VoucherStatus::Archived => Err(CoreError::Invalid(
            "这张条目还没有凭证图片，不能导出/归档；请先补凭证".into(),
        )),
        VoucherStatus::Reviewed => {
            let required = voucher_repo::row_meta(tx, &[v.id])?
                .remove(&v.id)
                .map(|m| m.attachment_required)
                .unwrap_or(false);
            if required {
                Err(CoreError::Invalid(
                    "这张条目还没有凭证图片，不能复核；请先补凭证".into(),
                ))
            } else {
                Ok(())
            }
        }
        VoucherStatus::Draft => Ok(()),
    }
}

pub fn update_voucher(ctx: &CoreContext, id: i64, update: VoucherUpdate) -> Result<Voucher> {
    let cfg = ctx.config();
    let engine = NamingEngine::new(&cfg.naming.template);

    ctx.db.with_tx(|tx| {
        let current = voucher_repo::get(tx, id)?
            .ok_or_else(|| CoreError::NotFound(format!("凭证 {id} 不存在")))?;
        if let Some(d) = &update.voucher_date {
            validate_date(d)?;
        }
        // v0.11 期间锁：改出月 / 改入月都必须未封账
        let new_date = update.voucher_date.as_deref();
        crate::services::period::ensure_dates_open(
            tx,
            &[current.voucher_date.as_str(), new_date.unwrap_or("")],
        )?;
        // 快照：修改前的完整状态
        snapshot_repo::insert(
            tx,
            &crate::models::snapshot::NewSnapshot {
                voucher_id: id,
                payload: serde_json::to_value(&current)?,
                reason: "update".into(),
            },
        )?;
        if !voucher_repo::update(tx, id, &update)? {
            return Err(CoreError::NotFound(format!("凭证 {id} 不存在")));
        }
        // 状态变更闸门：先过「凭证必填」，到「已复核」再过台账必填
        if let Some(target) = update.status {
            let after = voucher_repo::get(tx, id)?
                .ok_or_else(|| CoreError::NotFound(format!("凭证 {id} 不存在")))?;
            ensure_attachment_gate(tx, &after, target)?;
            if after.status == VoucherStatus::Reviewed {
                ensure_reviewable(tx, &after)?;
            }
        }
        // 档号日期以凭证日期为准：日期变更时按新日期重排编号。
        // 用户显式指定编号则尊重之；已导出/已归档编号锁定（已印在 PDF 中不能变）。
        let new_date = update
            .voucher_date
            .clone()
            .unwrap_or_else(|| current.voucher_date.clone());
        if update.voucher_no.is_none() && new_date != current.voucher_date {
            renumber_for_date(tx, &engine, id, &new_date)?;
        }
        voucher_repo::get(tx, id)?.ok_or_else(|| CoreError::NotFound(format!("凭证 {id} 不存在")))
    })
}

/// 日期变更后的档号重排：按新日期取下一个编号，落 renumber 快照后更新。
/// 仅草稿/已复核状态重排；已导出/已归档返回 None（编号锁定）。
/// 需在事务内调用（修改前状态应由调用方先落快照；本函数再落一份重排前快照）。
pub fn renumber_for_date(
    tx: &Connection,
    engine: &NamingEngine,
    id: i64,
    new_date: &str,
) -> Result<Option<String>> {
    let current = voucher_repo::get(tx, id)?
        .ok_or_else(|| CoreError::NotFound(format!("凭证 {id} 不存在")))?;
    if matches!(
        current.status,
        VoucherStatus::Exported | VoucherStatus::Archived
    ) {
        log::info!(
            "凭证 {id}（{}）已导出/归档，日期改为 {new_date} 时编号保持锁定",
            current.voucher_no
        );
        return Ok(None);
    }
    let new_no = engine.next_no(tx, new_date)?;
    if new_no == current.voucher_no {
        return Ok(None); // 同日重排无需变更
    }
    snapshot_repo::insert(
        tx,
        &crate::models::snapshot::NewSnapshot {
            voucher_id: id,
            payload: serde_json::to_value(&current)?,
            reason: "renumber".into(),
        },
    )?;
    voucher_repo::update(
        tx,
        id,
        &VoucherUpdate {
            voucher_no: Some(new_no.clone()),
            ..Default::default()
        },
    )?;
    log::info!(
        "档号重排：凭证 {id} {} → {new_no}（日期 {new_date}）",
        current.voucher_no
    );
    Ok(Some(new_no))
}

pub fn delete_voucher(ctx: &CoreContext, id: i64) -> Result<()> {
    delete_vouchers(ctx, &[id]).map(|_| ())
}

/// 批量删除凭证（单事务）：附件行随外键级联删除，事务提交后清理磁盘附件文件。
/// 注意：快照表同样级联——历史快照随凭证一并移除，删除不可恢复。
/// 返回实际删除的凭证数（不存在的 id 跳过）。
pub fn delete_vouchers(ctx: &CoreContext, ids: &[i64]) -> Result<u64> {
    if ids.is_empty() {
        return Ok(0);
    }
    let (deleted, attachment_rels) = ctx.db.with_tx(|tx| delete_vouchers_in_tx(tx, ids))?;
    cleanup_attachment_files(ctx, &attachment_rels);
    Ok(deleted)
}

/// 事务内的删除部分：逐个删除凭证（附件行由 ON DELETE CASCADE 移除），
/// 先收集附件相对路径（含增强版）供事务外清理。
///
/// 抽出来是为了给"确认重复后删除多余一份"复用——那条路径必须在**同一事务**里
/// 先写处置留痕再删除（两件事同成同败，否则会出现"删了但没留痕"或"留痕说删了却还在"）。
pub(crate) fn delete_vouchers_in_tx(
    tx: &rusqlite::Transaction<'_>,
    ids: &[i64],
) -> Result<(u64, Vec<String>)> {
    let mut deleted = 0u64;
    let mut rels: Vec<String> = Vec::new();
    for id in ids {
        let Some(v) = voucher_repo::get(tx, *id)? else {
            continue; // 不存在的 id 跳过（幂等）
        };
        // v0.11 期间锁：已封账月份的凭证不可删除
        crate::services::period::ensure_dates_open(tx, &[v.voucher_date.as_str()])?;
        for a in attachment_repo::list_by_voucher(tx, *id)? {
            rels.push(a.file_path);
            if let Some(er) = a.enhanced_path {
                rels.push(er);
            }
        }
        voucher_repo::delete(tx, *id)?;
        deleted += 1;
    }
    Ok((deleted, rels))
}

/// 事务外清理物理文件与空月份目录（尽力而为；失败仅告警，不影响数据一致性）
pub(crate) fn cleanup_attachment_files(ctx: &CoreContext, attachment_rels: &[String]) {
    for rel in attachment_rels {
        let abs = ctx.paths.attachment_abs(rel);
        if ctx.paths.is_inside_attachments(&abs) {
            if let Err(e) = std::fs::remove_file(&abs) {
                log::warn!("删除附件文件失败 {}: {e}", abs.display());
            }
        }
    }
    // 清理可能空掉的月份目录
    let mut parents: Vec<std::path::PathBuf> = attachment_rels
        .iter()
        .filter_map(|rel| {
            ctx.paths
                .attachment_abs(rel)
                .parent()
                .map(|p| p.to_path_buf())
        })
        .collect();
    parents.sort();
    parents.dedup();
    for dir in parents {
        if dir.starts_with(&ctx.paths.attachments)
            && dir
                .read_dir()
                .map(|mut d| d.next().is_none())
                .unwrap_or(false)
        {
            let _ = std::fs::remove_dir(&dir);
        }
    }
}

pub fn get_detail(ctx: &CoreContext, id: i64) -> Result<VoucherDetail> {
    let mut detail = ctx.db.with_conn(|conn| {
        let voucher = voucher_repo::get(conn, id)?
            .ok_or_else(|| CoreError::NotFound(format!("凭证 {id} 不存在")))?;
        let attachments = attachment_repo::list_by_voucher(conn, id)?;
        let snapshots = snapshot_repo::list_by_voucher(conn, id, 20)?;
        let row_meta = voucher_repo::row_meta(conn, &[id])?
            .remove(&id)
            .unwrap_or_default();
        // 挂账 #92：OCR 自动填单时的「期间已锁」此前只进日志，界面看不到。
        // t63 收窄：只有「日期真的被 OCR 填过」的凭证才提示——历史手录单本来就躺在
        // 已结账期间里，按日期派生会让几乎每张历史凭证都挂一条噪音（详见
        // `ocr_fields::date_came_from_ocr_conn` 的口径注释）。
        // 判不出来/查询失败一律按「不提示」退化（宁漏不误报），也绝不拖垮详情。
        let date_came_from_ocr = match crate::services::ocr_fields::date_came_from_ocr_conn(
            conn,
            id,
            voucher.voucher_date.as_str(),
        ) {
            Ok(v) => v,
            Err(e) => {
                log::warn!("判定日期是否来自 OCR 失败（凭证 {id}），按非 OCR 处理：{e}");
                false
            }
        };
        // 单张凭证一次派生，不进列表路径（`list` 不产生 warnings）。
        let warnings = if date_came_from_ocr {
            match crate::services::ocr_fields::period_lock_warnings_conn(
                conn,
                Some(voucher.voucher_date.as_str()),
            ) {
                Ok(warnings) => warnings,
                Err(e) => {
                    log::warn!("检查期间锁失败（凭证 {id}），详情按无警示下发：{e}");
                    Vec::new()
                }
            }
        } else {
            Vec::new()
        };
        Ok(VoucherDetail {
            voucher,
            attachments,
            snapshots,
            row_meta,
            warnings,
        })
    })?;
    // 增强版是"可重建缓存"、不入备份：恢复/清理后可能已不在磁盘上。
    // 下发界面时剥掉这类路径，前端 `enhancedPath ?? filePath` 自然回退原图
    // （与 export.rs / ocr.rs 的 .exists() 回退同口径）。
    crate::services::attachment_view::hide_missing_enhanced_all(ctx, &mut detail.attachments);
    // v0.23.1：附件上带出「上一次识别由哪个引擎完成」，编辑页在「已识别」旁显示来源标签。
    // 一次查询，避免逐附件 N+1。
    let ids: Vec<i64> = detail.attachments.iter().map(|a| a.id).collect();
    let engines = ctx
        .db
        .with_conn(|conn| attachment_repo::ocr_engines_of(conn, &ids))?;
    for a in &mut detail.attachments {
        a.ocr_engine = engines.get(&a.id).cloned();
    }
    Ok(detail)
}

pub fn list(ctx: &CoreContext, query: &VoucherQuery) -> Result<(Vec<Voucher>, u64)> {
    ctx.db.with_conn(|conn| voucher_repo::list(conn, query))
}

/// 批量取行级元数据（列表旁挂；空列表不发 SQL）。
pub fn row_meta(
    ctx: &CoreContext,
    ids: &[i64],
) -> Result<std::collections::HashMap<i64, voucher_repo::RowMeta>> {
    if ids.is_empty() {
        return Ok(std::collections::HashMap::new());
    }
    ctx.db.with_conn(|conn| voucher_repo::row_meta(conn, ids))
}

/// 编辑页上下文导航：同筛选/同排序下的相邻凭证与位置（「保存并下一张」用）
pub fn neighbor(ctx: &CoreContext, id: i64, query: &VoucherQuery) -> Result<VoucherNeighbor> {
    ctx.db
        .with_conn(|conn| voucher_repo::neighbor(conn, id, query))
}

pub fn stats(ctx: &CoreContext) -> Result<VoucherStats> {
    ctx.db.with_conn(voucher_repo::stats)
}

/// 变更状态（事务 + 变更前快照，与其他写操作口径一致）
pub fn set_status(ctx: &CoreContext, id: i64, status: VoucherStatus) -> Result<()> {
    ctx.db.with_tx(|tx| {
        let current = voucher_repo::get(tx, id)?
            .ok_or_else(|| CoreError::NotFound(format!("凭证 {id} 不存在")))?;
        // v0.11 期间锁
        crate::services::period::ensure_dates_open(tx, &[current.voucher_date.as_str()])?;
        if status == VoucherStatus::Reviewed {
            ensure_reviewable(tx, &current)?;
        }
        snapshot_repo::insert(
            tx,
            &crate::models::snapshot::NewSnapshot {
                voucher_id: id,
                payload: serde_json::to_value(&current)?,
                reason: "status".into(),
            },
        )?;
        voucher_repo::set_status(tx, id, status)
    })
}

/// 批量变更状态（单事务逐张快照；不存在的跳过不计入）。
/// 整批一个事务：要么全部生效要么全部回滚，与单张口径一致。
pub fn batch_set_status(ctx: &CoreContext, ids: &[i64], status: VoucherStatus) -> Result<usize> {
    if ids.is_empty() {
        return Ok(0);
    }
    ctx.db.with_tx(|tx| {
        let mut changed = 0usize;
        for id in ids {
            let current = match voucher_repo::get(tx, *id)? {
                Some(v) => v,
                None => continue, // 不存在/已删：跳过
            };
            if current.status == status {
                continue; // 已是目标状态：幂等跳过，不产生无意义快照
            }
            // v0.11 期间锁：已封账月份的凭证不可变更状态
            crate::services::period::ensure_dates_open(tx, &[current.voucher_date.as_str()])?;
            ensure_attachment_gate(tx, &current, status)?;
            if status == VoucherStatus::Reviewed {
                ensure_reviewable(tx, &current)?;
            }
            snapshot_repo::insert(
                tx,
                &crate::models::snapshot::NewSnapshot {
                    voucher_id: *id,
                    payload: serde_json::to_value(&current)?,
                    reason: "batch_status".into(),
                },
            )?;
            voucher_repo::set_status(tx, *id, status)?;
            changed += 1;
        }
        Ok(changed)
    })
}

fn validate_date(d: &str) -> Result<String> {
    if chrono::NaiveDate::parse_from_str(d.trim(), "%Y-%m-%d").is_ok() {
        Ok(d.trim().to_string())
    } else {
        Err(CoreError::Invalid(format!("日期 {d} 格式应为 YYYY-MM-DD")))
    }
}

/// 批量编辑补丁：None = 不修改该字段（仅开放批量安全的字段；金额/对方账户等强业务字段不开放）
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct BatchEditPatch {
    /// 统一日期（变更后按新日期重排档号；已导出/归档的编号锁定）
    pub voucher_date: Option<String>,
    /// 备注（整体替换）
    pub note: Option<String>,
    /// 标签（整体替换）
    pub tags: Option<Vec<String>>,
}

/// 批量编辑（单事务逐张快照，reason=batch_edit）：日期 / 备注 / 标签。
/// 幂等跳过：凭证当前值已与补丁一致（或凭证不存在）时不产生快照、不计入变更数。
/// 返回实际变更数。空补丁报错（避免误触产生一串无意义快照）。
pub fn batch_edit(ctx: &CoreContext, ids: &[i64], patch: &BatchEditPatch) -> Result<usize> {
    if patch == &BatchEditPatch::default() {
        return Err(CoreError::Invalid("批量编辑内容为空：至少填写一项".into()));
    }
    if let Some(d) = &patch.voucher_date {
        validate_date(d)?;
    }
    if ids.is_empty() {
        return Ok(0);
    }
    let cfg = ctx.config();
    let engine = NamingEngine::new(&cfg.naming.template);

    ctx.db.with_tx(|tx| {
        let mut changed = 0usize;
        for id in ids {
            let Some(current) = voucher_repo::get(tx, *id)? else {
                continue; // 不存在/已删：跳过
            };
            // v0.11 期间锁：当前月 / 补丁目标月（改日期）都必须未封账
            let target_date = patch.voucher_date.as_deref().unwrap_or("");
            crate::services::period::ensure_dates_open(
                tx,
                &[current.voucher_date.as_str(), target_date],
            )?;
            let mut update = VoucherUpdate::default();
            let mut date_changed = false;
            if let Some(d) = &patch.voucher_date {
                if *d != current.voucher_date {
                    update.voucher_date = Some(d.clone());
                    date_changed = true;
                }
            }
            if let Some(n) = &patch.note {
                if *n != current.note {
                    update.note = Some(n.clone());
                }
            }
            if let Some(t) = &patch.tags {
                if *t != current.tags {
                    update.tags = Some(t.clone());
                }
            }
            if update == VoucherUpdate::default() {
                continue; // 全部字段已是目标值：幂等跳过，不产生快照
            }
            snapshot_repo::insert(
                tx,
                &crate::models::snapshot::NewSnapshot {
                    voucher_id: *id,
                    payload: serde_json::to_value(&current)?,
                    reason: "batch_edit".into(),
                },
            )?;
            voucher_repo::update(tx, *id, &update)?;
            // 日期变更 → 档号重排（规则同 update_voucher：导出/归档锁定）
            if date_changed {
                let new_date = patch.voucher_date.as_deref().unwrap_or_default();
                if let Some(new_no) = renumber_for_date(tx, &engine, *id, new_date)? {
                    log::info!("批量改日期触发档号重排：凭证 {id} → {new_no}");
                }
            }
            changed += 1;
        }
        Ok(changed)
    })
}

/// 给命令行/测试用：空连接上生成下一个编号
pub fn next_voucher_no(ctx: &CoreContext, date: &str) -> Result<String> {
    let cfg = ctx.config();
    let engine = NamingEngine::new(&cfg.naming.template);
    ctx.db
        .with_conn(|conn: &Connection| engine.next_no(conn, date))
}
