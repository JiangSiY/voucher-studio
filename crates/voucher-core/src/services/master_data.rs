//! 主数据：往来对象（客户/供应商）与项目（方案 §3.5）
//!
//! 两条方案原话决定了这里的形状：
//! 1. 「客户与供应商共用一张表，用 `type` 区分」——物理表 `counterparties` 一张，
//!    主数据**集合**三类（客户/供应商/项目）；不拆 customers/suppliers 两张物理表。
//! 2. 「同名允许，但同名时 remark 必填」——因此 `name` 不建唯一索引，校验在服务层；
//!    项目名重复只由每周巡检报警，不阻止创建，也**不**建唯一索引。

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{SecondsFormat, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::{CoreContext, CoreError, Result};

static ID_SEQ: AtomicU64 = AtomicU64::new(0);

fn new_id(prefix: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = ID_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("{prefix}-{nanos:x}-{seq:x}")
}

fn now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn kind_label(kind: &str) -> Result<&'static str> {
    match kind {
        "customer" => Ok("客户"),
        "supplier" => Ok("供应商"),
        other => Err(CoreError::Invalid(format!(
            "未知的往来对象类型「{other}」（可用：customer / supplier）"
        ))),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Counterparty {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub short_name: String,
    pub tax_no: String,
    pub contact: String,
    pub remark: String,
    pub status: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CounterpartyInput {
    pub kind: String,
    pub name: String,
    pub short_name: String,
    pub tax_no: String,
    pub contact: String,
    pub remark: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: String,
    pub customer_key: String,
    pub name: String,
    pub biz_type: String,
    pub capacity_kw: Option<f64>,
    pub module_spec: String,
    pub sign_date: Option<String>,
    pub remark: String,
    pub status: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ProjectInput {
    pub customer_key: String,
    pub name: String,
    pub biz_type: String,
    pub capacity_kw: Option<f64>,
    pub module_spec: String,
    pub sign_date: Option<String>,
    pub remark: String,
}

fn row_counterparty(r: &rusqlite::Row<'_>) -> rusqlite::Result<Counterparty> {
    Ok(Counterparty {
        id: r.get(0)?,
        kind: r.get(1)?,
        name: r.get(2)?,
        short_name: r.get(3)?,
        tax_no: r.get(4)?,
        contact: r.get(5)?,
        remark: r.get(6)?,
        status: r.get(7)?,
        created_at: r.get(8)?,
        updated_at: r.get(9)?,
    })
}

fn row_project(r: &rusqlite::Row<'_>) -> rusqlite::Result<Project> {
    Ok(Project {
        id: r.get(0)?,
        customer_key: r.get(1)?,
        name: r.get(2)?,
        biz_type: r.get(3)?,
        capacity_kw: r.get(4)?,
        module_spec: r.get(5)?,
        sign_date: r.get(6)?,
        remark: r.get(7)?,
        status: r.get(8)?,
        created_at: r.get(9)?,
        updated_at: r.get(10)?,
    })
}

const CP_COLS: &str =
    "id, kind, name, short_name, tax_no, contact, remark, status, created_at, updated_at";
const PROJECT_COLS: &str = "id, customer_key, name, biz_type, capacity_kw, module_spec, \
                            sign_date, remark, status, created_at, updated_at";

/// 同 kind + 同 name 是否已有记录（同名允许，但用于决定是否强制 remark）
fn same_name_exists(
    conn: &Connection,
    kind: &str,
    name: &str,
    exclude_id: Option<&str>,
) -> Result<bool> {
    let n: i64 = conn.query_row(
        "SELECT COUNT(*) FROM counterparties
          WHERE kind = ?1 AND name = ?2 AND (?3 IS NULL OR id <> ?3)",
        params![kind, name, exclude_id],
        |r| r.get(0),
    )?;
    Ok(n > 0)
}

fn find_counterparty(conn: &Connection, id: &str) -> Result<Option<Counterparty>> {
    Ok(conn
        .query_row(
            &format!("SELECT {CP_COLS} FROM counterparties WHERE id = ?1"),
            params![id],
            row_counterparty,
        )
        .optional()?)
}

pub fn list_counterparties(
    conn: &Connection,
    kind: Option<&str>,
    include_inactive: bool,
) -> Result<Vec<Counterparty>> {
    if let Some(k) = kind {
        kind_label(k)?;
    }
    let sql = format!(
        "SELECT {CP_COLS} FROM counterparties
          WHERE (?1 IS NULL OR kind = ?1)
            AND (?2 = 1 OR status = 'active')
          ORDER BY kind, name, id"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![kind, include_inactive as i64], row_counterparty)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn get_counterparty(conn: &Connection, id: &str) -> Result<Counterparty> {
    find_counterparty(conn, id)?.ok_or_else(|| CoreError::NotFound(format!("往来对象 {id} 不存在")))
}

pub fn create_counterparty(conn: &Connection, input: &CounterpartyInput) -> Result<Counterparty> {
    kind_label(&input.kind)?;
    let name = input.name.trim();
    if name.is_empty() {
        return Err(CoreError::Invalid("往来对象名称不能为空".into()));
    }
    let remark = input.remark.trim();
    if same_name_exists(conn, &input.kind, name, None)? && remark.is_empty() {
        return Err(CoreError::Invalid(format!(
            "{}「{name}」已存在；同名允许，但必须填写备注以区分",
            kind_label(&input.kind)?
        )));
    }
    let id = new_id("cp");
    let at = now();
    conn.execute(
        "INSERT INTO counterparties
         (id, kind, name, short_name, tax_no, contact, remark, status, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'active', ?8, ?8)",
        params![
            id,
            input.kind,
            name,
            input.short_name.trim(),
            input.tax_no.trim(),
            input.contact.trim(),
            remark,
            at
        ],
    )?;
    get_counterparty(conn, &id)
}

pub fn update_counterparty(
    conn: &Connection,
    id: &str,
    input: &CounterpartyInput,
) -> Result<Counterparty> {
    let old = get_counterparty(conn, id)?;
    let kind = if input.kind.trim().is_empty() {
        old.kind.clone()
    } else {
        input.kind.trim().to_string()
    };
    kind_label(&kind)?;
    let name = if input.name.trim().is_empty() {
        old.name.clone()
    } else {
        input.name.trim().to_string()
    };
    let remark = input.remark.trim();
    if same_name_exists(conn, &kind, &name, Some(id))? && remark.is_empty() {
        return Err(CoreError::Invalid(format!(
            "{}「{name}」已存在；同名允许，但必须填写备注以区分",
            kind_label(&kind)?
        )));
    }
    conn.execute(
        "UPDATE counterparties
            SET kind=?2, name=?3, short_name=?4, tax_no=?5, contact=?6, remark=?7, updated_at=?8
          WHERE id=?1",
        params![
            id,
            kind,
            name,
            input.short_name.trim(),
            input.tax_no.trim(),
            input.contact.trim(),
            if remark.is_empty() {
                old.remark.as_str()
            } else {
                remark
            },
            now()
        ],
    )?;
    get_counterparty(conn, id)
}

/// 停用：写 `status='inactive'`，不物理删除；历史引用仍可解析。
pub fn deactivate_counterparty(conn: &Connection, id: &str) -> Result<Counterparty> {
    get_counterparty(conn, id)?;
    conn.execute(
        "UPDATE counterparties SET status='inactive', updated_at=?2 WHERE id=?1",
        params![id, now()],
    )?;
    get_counterparty(conn, id)
}

/// 恢复启用（不在验收里，但停用后误点需要能反悔；不物理删除即可）
pub fn activate_counterparty(conn: &Connection, id: &str) -> Result<Counterparty> {
    get_counterparty(conn, id)?;
    conn.execute(
        "UPDATE counterparties SET status='active', updated_at=?2 WHERE id=?1",
        params![id, now()],
    )?;
    get_counterparty(conn, id)
}

fn validate_customer(conn: &Connection, key: &str) -> Result<()> {
    if key.trim().is_empty() {
        return Ok(());
    }
    let exists: i64 = conn.query_row(
        "SELECT COUNT(*) FROM counterparties WHERE id=?1 AND kind='customer'",
        params![key.trim()],
        |r| r.get(0),
    )?;
    if exists == 0 {
        return Err(CoreError::RequiredMissing(vec![format!(
            "客户主数据（{key} 不存在）"
        )]));
    }
    Ok(())
}

pub fn list_projects(conn: &Connection, include_inactive: bool) -> Result<Vec<Project>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {PROJECT_COLS} FROM projects
          WHERE (?1 = 1 OR status = 'active')
          ORDER BY name, id"
    ))?;
    let rows = stmt.query_map(params![include_inactive as i64], row_project)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// 项目重名巡检：按名称分组，返回 `(名称, 条数)`，只含条数 > 1 的组。
///
/// 放在 core 而不是 center-server，是为了让 HTTP/调度层不直连 DB（越层门禁）。
pub fn duplicate_project_names(ctx: &CoreContext) -> Result<Vec<(String, usize)>> {
    ctx.db.with_conn(|conn| {
        let projects = list_projects(conn, true)?;
        let mut counts: std::collections::BTreeMap<String, usize> =
            std::collections::BTreeMap::new();
        for project in projects {
            let name = project.name.trim().to_string();
            if !name.is_empty() {
                *counts.entry(name).or_insert(0) += 1;
            }
        }
        Ok(counts.into_iter().filter(|(_, count)| *count > 1).collect())
    })
}

pub fn get_project(conn: &Connection, id: &str) -> Result<Project> {
    conn.query_row(
        &format!("SELECT {PROJECT_COLS} FROM projects WHERE id=?1"),
        params![id],
        row_project,
    )
    .optional()?
    .ok_or_else(|| CoreError::NotFound(format!("项目 {id} 不存在")))
}

pub fn create_project(conn: &Connection, input: &ProjectInput) -> Result<Project> {
    let name = input.name.trim();
    if name.is_empty() {
        return Err(CoreError::Invalid("项目名称不能为空".into()));
    }
    validate_customer(conn, &input.customer_key)?;
    let dup: i64 = conn.query_row(
        "SELECT COUNT(*) FROM projects WHERE name=?1",
        params![name],
        |r| r.get(0),
    )?;
    if dup > 0 {
        // 方案 §3.5：项目名重复不阻止创建，只由每周巡检报警。
        log::warn!("项目名称重复（已允许创建，周巡检会报警）：{name}");
    }
    let id = new_id("prj");
    let at = now();
    conn.execute(
        "INSERT INTO projects
         (id, customer_key, name, biz_type, capacity_kw, module_spec, sign_date, remark,
          status, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'active', ?9, ?9)",
        params![
            id,
            input.customer_key.trim(),
            name,
            input.biz_type.trim(),
            input.capacity_kw,
            input.module_spec.trim(),
            input.sign_date.as_deref().filter(|s| !s.trim().is_empty()),
            input.remark.trim(),
            at
        ],
    )?;
    get_project(conn, &id)
}

pub fn update_project(conn: &Connection, id: &str, input: &ProjectInput) -> Result<Project> {
    let old = get_project(conn, id)?;
    let name = if input.name.trim().is_empty() {
        old.name.clone()
    } else {
        input.name.trim().to_string()
    };
    let customer_key = if input.customer_key.trim().is_empty() {
        old.customer_key.clone()
    } else {
        input.customer_key.trim().to_string()
    };
    validate_customer(conn, &customer_key)?;
    conn.execute(
        "UPDATE projects
            SET customer_key=?2, name=?3, biz_type=?4, capacity_kw=?5, module_spec=?6,
                sign_date=?7, remark=?8, updated_at=?9
          WHERE id=?1",
        params![
            id,
            customer_key,
            name,
            if input.biz_type.trim().is_empty() {
                old.biz_type.as_str()
            } else {
                input.biz_type.trim()
            },
            input.capacity_kw.or(old.capacity_kw),
            if input.module_spec.trim().is_empty() {
                old.module_spec.as_str()
            } else {
                input.module_spec.trim()
            },
            input
                .sign_date
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .or(old.sign_date.as_deref()),
            if input.remark.trim().is_empty() {
                old.remark.as_str()
            } else {
                input.remark.trim()
            },
            now()
        ],
    )?;
    get_project(conn, id)
}

pub fn deactivate_project(conn: &Connection, id: &str) -> Result<Project> {
    get_project(conn, id)?;
    conn.execute(
        "UPDATE projects SET status='inactive', updated_at=?2 WHERE id=?1",
        params![id, now()],
    )?;
    get_project(conn, id)
}

pub fn activate_project(conn: &Connection, id: &str) -> Result<Project> {
    get_project(conn, id)?;
    conn.execute(
        "UPDATE projects SET status='active', updated_at=?2 WHERE id=?1",
        params![id, now()],
    )?;
    get_project(conn, id)
}

/// 引用校验：凭证保存/复核时调用。键为空视为未填；填了但不存在 → RequiredMissing。
pub fn require_reference(conn: &Connection, table: &str, key: &str, label: &str) -> Result<()> {
    let key = key.trim();
    if key.is_empty() {
        return Ok(());
    }
    let sql = match table {
        "counterparties" => "SELECT COUNT(*) FROM counterparties WHERE id=?1",
        "projects" => "SELECT COUNT(*) FROM projects WHERE id=?1",
        other => {
            return Err(CoreError::Invalid(format!(
                "未知的主数据表「{other}」（仅 counterparties / projects）"
            )))
        }
    };
    let n: i64 = conn.query_row(sql, params![key], |r| r.get(0))?;
    if n == 0 {
        return Err(CoreError::RequiredMissing(vec![format!(
            "{label}主数据（{key} 不存在）"
        )]));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::schema::init(&conn).unwrap();
        conn
    }

    fn cp(kind: &str, name: &str, remark: &str) -> CounterpartyInput {
        CounterpartyInput {
            kind: kind.into(),
            name: name.into(),
            remark: remark.into(),
            ..Default::default()
        }
    }

    #[test]
    fn counterparties_allow_same_name_but_require_remark() {
        let conn = db();
        let a = create_counterparty(&conn, &cp("customer", "凯诗蓝德", "")).unwrap();
        assert_eq!(a.status, "active");
        let err = create_counterparty(&conn, &cp("customer", "凯诗蓝德", "")).unwrap_err();
        assert!(err.to_string().contains("备注"), "{err}");
        let b = create_counterparty(&conn, &cp("customer", "凯诗蓝德", "张帅项目")).unwrap();
        assert_ne!(a.id, b.id);
        // 供应商与客户同名不算同名
        create_counterparty(&conn, &cp("supplier", "凯诗蓝德", "")).unwrap();
    }

    #[test]
    fn deactivate_hides_from_new_candidates_but_keeps_history() {
        let conn = db();
        let a = create_counterparty(&conn, &cp("supplier", "施工队甲", "")).unwrap();
        deactivate_counterparty(&conn, &a.id).unwrap();
        assert_eq!(get_counterparty(&conn, &a.id).unwrap().status, "inactive");
        assert!(list_counterparties(&conn, Some("supplier"), false)
            .unwrap()
            .is_empty());
        assert_eq!(
            list_counterparties(&conn, Some("supplier"), true)
                .unwrap()
                .len(),
            1
        );
        // 历史引用仍能解析（不是物理删除）
        require_reference(&conn, "counterparties", &a.id, "供应商").unwrap();
    }

    #[test]
    fn projects_allow_duplicate_names_and_validate_customer() {
        let conn = db();
        let c = create_counterparty(&conn, &cp("customer", "客户甲", "")).unwrap();
        let input = ProjectInput {
            customer_key: c.id.clone(),
            name: "张帅-585kW".into(),
            ..Default::default()
        };
        let p = create_project(&conn, &input).unwrap();
        assert_eq!(p.customer_key, c.id);
        // 重名不阻止
        create_project(&conn, &input).unwrap();
        assert_eq!(list_projects(&conn, false).unwrap().len(), 2);
        // 不存在的客户被拒
        let err = create_project(
            &conn,
            &ProjectInput {
                customer_key: "cp-nope".into(),
                name: "新项目".into(),
                ..Default::default()
            },
        )
        .unwrap_err();
        assert!(err.to_string().contains("客户主数据"), "{err}");
    }

    #[test]
    fn inactive_project_still_resolves_for_history() {
        let conn = db();
        let p = create_project(
            &conn,
            &ProjectInput {
                name: "老项目".into(),
                ..Default::default()
            },
        )
        .unwrap();
        deactivate_project(&conn, &p.id).unwrap();
        assert!(list_projects(&conn, false).unwrap().is_empty());
        assert_eq!(list_projects(&conn, true).unwrap().len(), 1);
        require_reference(&conn, "projects", &p.id, "项目").unwrap();
    }

    #[test]
    fn empty_reference_is_treated_as_unfilled() {
        let conn = db();
        require_reference(&conn, "projects", "", "项目").unwrap();
        let err = require_reference(&conn, "projects", "prj-nope", "项目").unwrap_err();
        assert!(err.to_string().contains("项目主数据"), "{err}");
    }
}
