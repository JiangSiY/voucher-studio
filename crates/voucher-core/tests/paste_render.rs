//! P5-b 验收：台账粘贴模板（T1 单据 17 列 / T2 资金流水 8 列）。
//!
//! 列序以 `docs/验收基线/证据/2026-11-24-扫描设计/get_schema-副本-20261124.json`
//! 的真实结构为准，**不是**旧方案文档里的 22 列 / 流水序号第 11 位口径：
//! 1. T1 只输出台账第 2–18 列，首列是「日期」（第 1 列单据号是 AutoNumber，不写）；
//! 2. T2 只输出第 1–8 列，首列是「原单号」；
//! 3. 金额 123456 分 → `1234.56`；调整额可为负（`-200.00`）；
//! 4. 非法行（金额 0 / 日期坏 / 专票发票号不是 20 位 / 调整额无原因）进 `problems`，
//!    带 1 基行号与列名，且 `to_tsv()` 拒绝导出（整批不导出）；
//! 5. 空库出空表、不报错；
//! 6. 分类映射这一版直传 `biz_type`（TODO(P5 分类映射)：等用户给对照表后只改该函数）。

mod common;

use common::*;
use rusqlite::params;
use voucher_core::services::documents::{self, DocumentFilter, DocumentInput};
use voucher_core::services::paste::{
    biz_type_to_category, format_cents, render_documents, render_payments, DOC_COLUMNS,
    PAYMENT_COLUMNS,
};
use voucher_core::services::payments::{self, PaymentFilter, PaymentInput};
use voucher_core::CoreContext;

fn doc_input(direction: &str, biz_type: &str, date: &str, amount_cents: i64) -> DocumentInput {
    DocumentInput {
        direction: direction.to_string(),
        biz_type: biz_type.to_string(),
        doc_date: date.to_string(),
        amount_cents,
        party_code: "CUST-PASTE".to_string(),
        ..Default::default()
    }
}

fn pay_input(direction: &str, date: &str, amount_cents: i64) -> PaymentInput {
    PaymentInput {
        direction: direction.to_string(),
        pay_date: date.to_string(),
        amount_cents,
        account: "银行转账".to_string(),
        party_code: "CUST-PASTE".to_string(),
        note: "流水备注".to_string(),
        ..Default::default()
    }
}

fn doc_filter() -> DocumentFilter {
    DocumentFilter {
        party_code: Some("CUST-PASTE".to_string()),
        ..Default::default()
    }
}

fn pay_filter() -> PaymentFilter {
    PaymentFilter {
        party_code: Some("CUST-PASTE".to_string()),
        ..Default::default()
    }
}

/// 绕过服务层直接落一张「坏单」：服务层会先拦掉非法入参，但粘贴模板要覆盖
/// 存量/导入进来的脏数据，所以这里直接写库（表上 CHECK 只拦金额负值）。
fn insert_raw_document(ctx: &CoreContext, id: &str, date: &str, amount_cents: i64) {
    insert_raw_adj_document(ctx, id, date, amount_cents, 0);
}

fn insert_raw_adj_document(
    ctx: &CoreContext,
    id: &str,
    date: &str,
    amount_cents: i64,
    adj_cents: i64,
) {
    ctx.db
        .with_conn(|conn| {
            conn.execute(
                "INSERT INTO documents
                   (id, direction, biz_type, doc_date, party_code, project_code,
                    amount_cents, adj_cents, adj_reason, invoice_no, ticket_type,
                    gl_voucher_no, note, created_at, updated_at)
                 VALUES (?1, 'receivable', '工商业安装款', ?2, 'CUST-PASTE', '',
                         ?3, ?4, '', '', '', '', '', '2026-11-27T00:00:00.000Z',
                         '2026-11-27T00:00:00.000Z')",
                params![id, date, amount_cents, adj_cents],
            )?;
            Ok(())
        })
        .expect("落坏单");
}

/// 验收①：T1 出 17 列，首列是「日期」，列名与台账第 2–18 列逐字一致。
#[test]
fn documents_render_seventeen_columns_starting_with_date() {
    let (_dir, ctx) = test_ctx();
    let input = DocumentInput {
        quantity: Some(12.0),
        unit: "块".to_string(),
        material_name: "组件".to_string(),
        note: "粘贴测试".to_string(),
        ticket_type: "增值税专票".to_string(),
        invoice_no: "12345678901234567890".to_string(),
        invoice_date: Some("2026-11-02".to_string()),
        adj_cents: -20000,
        adj_reason: "抹零".to_string(),
        gl_voucher_no: "记-001".to_string(),
        ..doc_input("receivable", "工商业安装款", "2026-11-01", 123456)
    };
    ctx.db
        .with_conn(|conn| documents::create(conn, &input))
        .expect("建单");

    let table = ctx
        .db
        .with_conn(|conn| render_documents(conn, &doc_filter()))
        .expect("渲染 T1");

    assert_eq!(
        table.header,
        DOC_COLUMNS.to_vec(),
        "列名与台账第 2–18 列一致"
    );
    assert_eq!(
        table.header.len(),
        17,
        "T1 只输出 17 列（不含单据号与 Link/公式列）"
    );
    assert_eq!(table.rows.len(), 1);
    let row = &table.rows[0];
    assert_eq!(row.len(), 17, "每行 17 格");
    assert_eq!(row[0], "2026/11/01", "首列是日期（第 2 列），不是单据号");
    assert_eq!(row[1], "应收", "类型 ← direction");
    assert_eq!(row[2], "工商业安装款", "分类 ← biz_type（本版直传）");
    assert_eq!(
        row[3], "公司费用",
        "去向：应收一律公司费用（2026-11-27 口径）"
    );
    assert_eq!(row[4], "1234.56");
    assert_eq!(row[5], "粘贴测试", "摘要 ← documents.note");
    assert_eq!(row[6], "组件");
    assert_eq!(row[7], "12", "数量 12.0 → 12");
    assert_eq!(row[8], "块");
    assert_eq!(row[9], "增值税专票");
    assert_eq!(row[10], "12345678901234567890");
    assert_eq!(row[11], "2026/11/02", "开票日期也归一成 yyyy/MM/dd");
    assert_eq!(row[12], "-200.00", "调整额可负");
    assert_eq!(row[13], "抹零");
    assert_eq!(row[14], "已记账", "有凭证号即已记账");
    assert_eq!(row[15], "记-001");
    assert_eq!(row[16], "", "备注留空——note 已填在摘要列，一个字段只填一处");
    assert!(table.problems.is_empty(), "{:?}", table.problems);
}

/// 验收②：T2 出 8 列，首列是「原单号」（软件无此字段，留空）。
#[test]
fn payments_render_eight_columns_starting_with_source_doc_no() {
    let (_dir, ctx) = test_ctx();
    ctx.db
        .with_conn(|conn| payments::create(conn, &pay_input("in", "2026-11-03", 60000)))
        .expect("建收款");

    let table = ctx
        .db
        .with_conn(|conn| render_payments(conn, &pay_filter()))
        .expect("渲染 T2");

    assert_eq!(
        table.header,
        PAYMENT_COLUMNS.to_vec(),
        "列名与台账第 1–8 列一致"
    );
    assert_eq!(
        table.header.len(),
        8,
        "T2 只输出 8 列（Link/公式/自动编号列不写）"
    );
    assert_eq!(table.rows.len(), 1);
    let row = &table.rows[0];
    assert_eq!(row.len(), 8);
    assert_eq!(row[0], "", "首列是原单号：这笔没填，就该是空单元格");
    assert_eq!(row[1], "2026/11/03");
    assert_eq!(row[2], "收", "in → 收");
    assert_eq!(row[3], "600.00");
    assert_eq!(row[4], "银行转账");
    assert_eq!(row[5], "流水备注");
    assert_eq!(row[6], "未记账", "没挂凭证即未记账");
    assert_eq!(row[7], "", "没挂凭证就没有凭证号");
    assert!(table.problems.is_empty(), "{:?}", table.problems);
}

/// 验收③：123456 分 → `1234.56`（两位小数、无千分位）；负调整额保留符号。
#[test]
fn cents_are_rendered_as_two_decimal_yuan() {
    let (_dir, ctx) = test_ctx();
    ctx.db
        .with_conn(|conn| {
            documents::create(conn, &doc_input("payable", "材料", "2026-11-04", 123456))
        })
        .expect("建单");

    let table = ctx
        .db
        .with_conn(|conn| render_documents(conn, &doc_filter()))
        .expect("渲染");
    assert_eq!(table.rows[0][4], "1234.56");
    assert_eq!(format_cents(123456), "1234.56");
    assert_eq!(format_cents(-20050), "-200.50");
    assert_eq!(format_cents(5), "0.05");
}

/// 验收④：坏行进 problems（行号 + 列名），且整批不导出。
#[test]
fn invalid_rows_are_reported_with_row_and_column_and_block_export() {
    let (_dir, ctx) = test_ctx();
    // 两张好单 + 两张坏单（金额 0 / 日期 2026-02-30），好单也要一起被拦下。
    ctx.db
        .with_conn(|conn| {
            documents::create(
                conn,
                &doc_input("receivable", "工商业安装款", "2026-11-05", 100000),
            )?;
            documents::create(conn, &doc_input("payable", "材料", "2026-11-06", 50000))
        })
        .expect("建两张好单");
    insert_raw_document(&ctx, "doc-bad-amount", "2026-11-07", 0);
    insert_raw_document(&ctx, "doc-bad-date", "2026-02-30", 30000);

    let table = ctx
        .db
        .with_conn(|conn| render_documents(conn, &doc_filter()))
        .expect("渲染不报错，问题进 problems");

    assert_eq!(table.rows.len(), 4, "四行都渲染出来（便于逐行改）");
    assert!(!table.is_exportable());
    assert_eq!(table.problems.len(), 2, "{:?}", table.problems);

    // 排序是 doc_date DESC → 2026-11-07(坏金额)、2026-11-06、2026-11-05、2026-02-30(坏日期)
    let by_column = |column: &str| {
        table
            .problems
            .iter()
            .find(|p| p.column == column)
            .unwrap_or_else(|| panic!("缺 {column} 的问题，实得 {:?}", table.problems))
    };
    let amount = by_column("单据金额");
    assert_eq!(amount.row, 1, "金额 0 的是第 1 行（按日期倒序）");
    assert!(amount.message.contains("必须大于 0"), "{}", amount.message);

    let date = by_column("日期");
    assert_eq!(date.row, 4, "坏日期是第 4 行");
    assert!(date.message.contains("2026-02-30"), "{}", date.message);

    let err = table.to_tsv().expect_err("有问题必须整批不导出");
    let msg = err.to_string();
    assert!(msg.contains("整批不导出"), "{msg}");
    assert!(msg.contains("第 1 行「单据金额」"), "{msg}");
}

/// 专票发票号不是 20 位纯数字、调整额非 0 却没原因，都要被点名到列。
#[test]
fn special_vat_invoice_no_and_adj_reason_are_checked() {
    let (_dir, ctx) = test_ctx();
    ctx.db
        .with_conn(|conn| {
            documents::create(
                conn,
                &DocumentInput {
                    ticket_type: "增值税专票".to_string(),
                    invoice_no: "12345".to_string(),
                    ..doc_input("receivable", "工商业安装款", "2026-11-08", 100000)
                },
            )?;
            Ok::<_, voucher_core::CoreError>(())
        })
        .expect("建单");
    // 调整额非 0 却没原因：服务层会拦，存量脏数据只能直接写库，正好考模板的兜底校验。
    insert_raw_adj_document(&ctx, "doc-adj-no-reason", "2026-11-09", 200000, 5000);

    let table = ctx
        .db
        .with_conn(|conn| render_documents(conn, &doc_filter()))
        .expect("渲染");
    let columns: Vec<&str> = table.problems.iter().map(|p| p.column).collect();
    assert!(columns.contains(&"发票号"), "{:?}", table.problems);
    assert!(columns.contains(&"调整原因"), "{:?}", table.problems);
    assert!(table.to_tsv().is_err());
}

/// 验收⑤：空库出空表，不报错，TSV 是空串（不是含表头的一段文本）。
#[test]
fn empty_data_renders_empty_table_without_error() {
    let (_dir, ctx) = test_ctx();
    let docs = ctx
        .db
        .with_conn(|conn| render_documents(conn, &doc_filter()))
        .expect("T1 空表不报错");
    assert!(docs.rows.is_empty());
    assert!(docs.problems.is_empty());
    assert_eq!(docs.header.len(), 17);
    assert_eq!(docs.to_tsv().expect("空表可导出"), "");

    let pays = ctx
        .db
        .with_conn(|conn| render_payments(conn, &pay_filter()))
        .expect("T2 空表不报错");
    assert!(pays.rows.is_empty());
    assert_eq!(pays.header.len(), 8);
    assert_eq!(pays.to_tsv().expect("空表可导出"), "");
}

/// TSV 本体：制表符分隔、**无表头**、无尾随换行。
#[test]
fn tsv_has_no_header_and_uses_tabs() {
    let (_dir, ctx) = test_ctx();
    ctx.db
        .with_conn(|conn| {
            documents::create(
                conn,
                &doc_input("receivable", "工商业安装款", "2026-11-10", 100000),
            )?;
            documents::create(
                conn,
                &doc_input("payable", "施工外包", "2026-11-09", 200000),
            )
        })
        .expect("建单");

    let table = ctx
        .db
        .with_conn(|conn| render_documents(conn, &doc_filter()))
        .expect("渲染");
    let tsv = table.to_tsv().expect("无问题可导出");
    let lines: Vec<&str> = tsv.split('\n').collect();
    assert_eq!(lines.len(), 2, "两行数据，无表头");
    assert!(!tsv.contains("日期\t类型"), "TSV 不带表头");
    assert!(
        lines[0].starts_with("2026/11/10\t应收\t"),
        "首列日期：{}",
        lines[0]
    );
    assert_eq!(lines[0].split('\t').count(), 17);
    assert_eq!(lines[1].split('\t').count(), 17);
    assert!(!tsv.ends_with('\n'), "不留尾随换行");
}

/// 分类映射的现状：这一版**直传** biz_type，映射表等用户拍板（TODO(P5 分类映射)）。
/// B3：21 值逐个过一遍——只有两处按台账词表改名，其余原样，且输出都在台账选项里。
#[test]
fn category_mapping_uses_ledger_names_for_all_21_types() {
    let software = voucher_core::db::schema::BIZ_TYPES;
    assert_eq!(software.len(), 21, "t81 之后软件侧就是 21 值");

    // 台账 21 选项 = 软件 21 值里换掉那两个改名（台账侧不动，故它写旧名）。
    let ledger: Vec<&str> = software
        .iter()
        .map(|v| match *v {
            "并网费用" => "并网费",
            "未分类" => "其他",
            other => other,
        })
        .collect();

    for biz_type in software {
        let out = biz_type_to_category(biz_type);
        assert!(
            ledger.contains(&out),
            "「{biz_type}」映射成「{out}」，不在台账 21 选项里"
        );
        match *biz_type {
            "并网费用" => assert_eq!(out, "并网费", "软件叫并网费用，台账叫并网费"),
            "未分类" => assert_eq!(out, "其他", "软件叫未分类，台账叫其他"),
            other => assert_eq!(out, other, "其余 19 值原样直传"),
        }
    }
    assert!(
        !ledger.contains(&"并网费用"),
        "台账侧没有「并网费用」这个选项"
    );
    assert!(!ledger.contains(&"未分类"), "台账侧没有「未分类」这个选项");
}

/// P5-e：T2 首列「原单号」取 `payments.original_no`——填了就有值。
#[test]
fn t2_first_column_is_the_payment_original_no() {
    let (_dir, ctx) = test_ctx();
    let mut input = pay_input("out", "2026-11-04", 88800);
    input.original_no = Some("YSD-2026-0007".to_string());
    ctx.db
        .with_conn(|conn| payments::create(conn, &input))
        .expect("建付款（带原单号）");

    let table = ctx
        .db
        .with_conn(|conn| render_payments(conn, &pay_filter()))
        .expect("渲染 T2");

    assert_eq!(table.rows.len(), 1);
    let row = &table.rows[0];
    assert_eq!(row.len(), 8, "列数不因接线而变");
    assert_eq!(row[0], "YSD-2026-0007", "首列应是付款的原单号");
    // 其余列一字不动：方向/金额/账户都还是原来那套格式。
    assert_eq!(row[1], "2026/11/04");
    assert_eq!(row[2], "付");
    assert_eq!(row[3], "888.00");
    assert_eq!(row[4], "银行转账");
    assert!(table.problems.is_empty(), "{:?}", table.problems);
}

/// P5-e：没有原单号（NULL）时首列是**空串**，绝不能出现字面 `None`/`null`。
#[test]
fn t2_first_column_is_empty_string_when_original_no_is_null() {
    let (_dir, ctx) = test_ctx();
    ctx.db
        .with_conn(|conn| payments::create(conn, &pay_input("in", "2026-11-05", 10000)))
        .expect("建收款（无原单号）");

    let table = ctx
        .db
        .with_conn(|conn| render_payments(conn, &pay_filter()))
        .expect("渲染 T2");

    let row = &table.rows[0];
    assert!(row[0].is_empty(), "空单元格，实际 {:?}", row[0]);
    assert_ne!(row[0], "None", "不许把 Option 的 Debug 输出粘进台账");
    assert_ne!(row[0], "null", "不许把 JSON 的 null 粘进台账");

    // TSV 路径同样：首列后面紧跟制表符，不能是 "None\t"。
    let tsv = table.to_tsv().expect("可导出");
    let first_line = tsv.lines().next().expect("有数据行");
    assert!(
        first_line.starts_with('\t'),
        "第一格应直接是空的，实际 {:?}",
        first_line
    );
}

// ---------------------------------------------------------------------------
// t82 复核三处阻塞（P5-f）：B1 负数丢号 / B2 tab 换行串列 / B3 分类映射
// 外加数量浮点尾巴（建议级）。
// ---------------------------------------------------------------------------

/// B1：`-1` 分是 `-0.01`，不是 `0.01`（截断会把负号吞掉）。
#[test]
fn format_cents_keeps_sign_for_minus_one_cent() {
    assert_eq!(format_cents(-1), "-0.01");
}

/// B1：`-50` 分是 `-0.50`——抹零的典型值，丢了负号就变成加价。
#[test]
fn format_cents_keeps_sign_for_minus_fifty_cents() {
    assert_eq!(format_cents(-50), "-0.50");
}

/// B1：`-99` 分是 `-0.99`。
#[test]
fn format_cents_keeps_sign_for_minus_ninety_nine_cents() {
    assert_eq!(format_cents(-99), "-0.99");
}

/// B1：`-100` 分是 `-1.00`（整数位为负）。
#[test]
fn format_cents_keeps_sign_for_minus_one_yuan() {
    assert_eq!(format_cents(-100), "-1.00");
}

/// B1：`-123456` 分是 `-1234.56`。
#[test]
fn format_cents_keeps_sign_for_minus_large_amount() {
    assert_eq!(format_cents(-123456), "-1234.56");
}

/// B1：`0` 分是 `"0.00"`（不能出现 `-0.00`）。
#[test]
fn format_cents_renders_zero_without_sign() {
    assert_eq!(format_cents(0), "0.00");
}

/// B2：T1 物料名含制表符 → 整批拒出（该行会从 17 段变 18 段）。
#[test]
fn t1_material_name_with_tab_blocks_export() {
    let (_dir, ctx) = test_ctx();
    let input = DocumentInput {
        sub_type: Some("采购入库".to_string()),
        material_name: "电缆\t2 米".to_string(),
        ..doc_input("stock", "材料", "2026-11-01", 100)
    };
    ctx.db
        .with_conn(|conn| documents::create(conn, &input))
        .expect("建库存单");

    let table = ctx
        .db
        .with_conn(|conn| render_documents(conn, &doc_filter()))
        .expect("渲染 T1");
    assert!(
        table
            .problems
            .iter()
            .any(|p| p.column == "物料名称" && p.message.contains("制表符或换行")),
        "物料名里的 tab 应进 problems：{:?}",
        table.problems
    );
    let err = table.to_tsv().unwrap_err();
    assert!(err.to_string().contains("制表符或换行"), "{err}");
}

/// B2：T1 备注含换行 → 整批拒出（WPS 会把换行当成一条新记录）。
#[test]
fn t1_note_with_newline_blocks_export() {
    let (_dir, ctx) = test_ctx();
    let input = DocumentInput {
        note: "第一行\n第二行".to_string(),
        ..doc_input("receivable", "工商业安装款", "2026-11-01", 100)
    };
    ctx.db
        .with_conn(|conn| documents::create(conn, &input))
        .expect("建单");

    let table = ctx
        .db
        .with_conn(|conn| render_documents(conn, &doc_filter()))
        .expect("渲染 T1");
    assert!(
        table
            .problems
            .iter()
            .any(|p| p.column == "摘要" && p.message.contains("制表符或换行")),
        "摘要（note）里的换行应进 problems：{:?}",
        table.problems
    );
    assert!(table.to_tsv().is_err());
}

/// B2：T2 备注含制表符 → 整批拒出（该行会从 8 段变 9 段）。
#[test]
fn t2_note_with_tab_blocks_export() {
    let (_dir, ctx) = test_ctx();
    let mut input = pay_input("in", "2026-11-06", 5000);
    input.note = "备注\t多一列".to_string();
    ctx.db
        .with_conn(|conn| payments::create(conn, &input))
        .expect("建收款");

    let table = ctx
        .db
        .with_conn(|conn| render_payments(conn, &pay_filter()))
        .expect("渲染 T2");
    assert!(
        table
            .problems
            .iter()
            .any(|p| p.column == "备注" && p.message.contains("制表符或换行")),
        "备注里的 tab 应进 problems：{:?}",
        table.problems
    );
    assert!(table.to_tsv().is_err());
}

/// 顺带：数量 `0.30000000000000004` 收成 `0.3`，不能把 17 位浮点尾巴写进台账。
#[test]
fn t1_quantity_float_tail_is_trimmed_to_three_decimals() {
    let (_dir, ctx) = test_ctx();
    let input = DocumentInput {
        quantity: Some(0.30000000000000004),
        unit: "米".to_string(),
        material_name: "电缆".to_string(),
        ..doc_input("receivable", "材料", "2026-11-01", 100)
    };
    ctx.db
        .with_conn(|conn| documents::create(conn, &input))
        .expect("建单");

    let table = ctx
        .db
        .with_conn(|conn| render_documents(conn, &doc_filter()))
        .expect("渲染 T1");
    let row = &table.rows[0];
    let quantity = &row[7];
    assert_eq!(quantity, "0.3", "浮点尾巴应收成 0.3，实际 {quantity:?}");
    assert!(table.problems.is_empty(), "{:?}", table.problems);
}

// ---------------------------------------------------------------------------
// t85（P5-g）：T1 列 7 摘要 ← documents.note；列 18 备注留空；列 5 去向按方向/子类型推
// ---------------------------------------------------------------------------

/// ① 有备注 → 第 7 列出该文本、第 18 列空（一个字段只填一处）。
#[test]
fn t1_summary_column_carries_note_and_remark_column_stays_empty() {
    let (_dir, ctx) = test_ctx();
    let input = DocumentInput {
        note: "津桓 11 月安装款".to_string(),
        ..doc_input("receivable", "工商业安装款", "2026-11-01", 100_000)
    };
    ctx.db
        .with_conn(|conn| documents::create(conn, &input))
        .expect("建单");

    let table = ctx
        .db
        .with_conn(|conn| render_documents(conn, &doc_filter()))
        .expect("渲染 T1");
    let row = &table.rows[0];
    assert_eq!(row[5], "津桓 11 月安装款", "列 7 摘要 ← documents.note");
    assert_eq!(row[16], "", "列 18 备注留空");
    assert!(table.problems.is_empty(), "{:?}", table.problems);
}

/// ② 无备注 → 第 7 列空串（不出 `None`/`null`）。
#[test]
fn t1_summary_is_empty_string_when_note_is_empty() {
    let (_dir, ctx) = test_ctx();
    ctx.db
        .with_conn(|conn| {
            documents::create(conn, &doc_input("payable", "材料", "2026-11-03", 50_000))
        })
        .expect("建单");

    let table = ctx
        .db
        .with_conn(|conn| render_documents(conn, &doc_filter()))
        .expect("渲染 T1");
    let row = &table.rows[0];
    assert_eq!(row[5], "", "无备注时摘要列是空串");
    assert!(
        !row[5].contains("None") && !row[5].contains("null"),
        "{row:?}"
    );
    assert_eq!(row[16], "", "备注列同样留空");
}

fn stock_doc_input(sub_type: &str, material: &str, amount_cents: i64) -> DocumentInput {
    DocumentInput {
        sub_type: Some(sub_type.to_string()),
        material_name: material.to_string(),
        ..doc_input("stock", "材料", "2026-11-05", amount_cents)
    }
}

fn row_of(table: &voucher_core::services::paste::PasteTable, material: &str) -> Vec<String> {
    table
        .rows
        .iter()
        .find(|row| row[6] == material)
        .unwrap_or_else(|| panic!("没找到物料「{material}」的行：{:?}", table.rows))
        .clone()
}

/// ③ 领用出库 / 盘亏 → 去向「出库」。
#[test]
fn t1_stock_out_subtypes_render_outbound_destination() {
    let (_dir, ctx) = test_ctx();
    ctx.db
        .with_conn(|conn| {
            documents::create(conn, &stock_doc_input("领用出库", "出库电缆", 10_000))?;
            documents::create(conn, &stock_doc_input("盘亏", "盘亏电缆", 20_000))
        })
        .expect("建两张出库单");

    let table = ctx
        .db
        .with_conn(|conn| render_documents(conn, &doc_filter()))
        .expect("渲染 T1");
    assert_eq!(row_of(&table, "出库电缆")[3], "出库", "领用出库 → 出库");
    assert_eq!(row_of(&table, "盘亏电缆")[3], "出库", "盘亏 → 出库");
}

/// ④ 采购入库 / 退货入库 / 盘盈 → 去向「入库」。
#[test]
fn t1_stock_in_subtypes_render_inbound_destination() {
    let (_dir, ctx) = test_ctx();
    ctx.db
        .with_conn(|conn| {
            documents::create(conn, &stock_doc_input("采购入库", "入库电缆", 10_000))?;
            documents::create(conn, &stock_doc_input("退货入库", "退库电缆", 20_000))?;
            documents::create(conn, &stock_doc_input("盘盈", "盘盈电缆", 30_000))
        })
        .expect("建三张入库单");

    let table = ctx
        .db
        .with_conn(|conn| render_documents(conn, &doc_filter()))
        .expect("渲染 T1");
    for material in ["入库电缆", "退库电缆", "盘盈电缆"] {
        assert_eq!(row_of(&table, material)[3], "入库", "{material} 应去入库");
    }
}

/// ⑤ 应收与应付各一条 → 去向都是「公司费用」（用户 2026-11-27 拍板，含应收）。
#[test]
fn t1_receivable_and_payable_render_company_expense_destination() {
    let (_dir, ctx) = test_ctx();
    ctx.db
        .with_conn(|conn| {
            let mut receivable = doc_input("receivable", "工商业安装款", "2026-11-01", 100_000);
            receivable.material_name = "应收物料".to_string();
            documents::create(conn, &receivable)?;
            let mut payable = doc_input("payable", "材料", "2026-11-02", 60_000);
            payable.material_name = "应付物料".to_string();
            documents::create(conn, &payable)
        })
        .expect("建应收应付各一张");

    let table = ctx
        .db
        .with_conn(|conn| render_documents(conn, &doc_filter()))
        .expect("渲染 T1");
    assert_eq!(row_of(&table, "应收物料")[3], "公司费用", "应收 → 公司费用");
    assert_eq!(row_of(&table, "应付物料")[3], "公司费用", "应付 → 公司费用");
}

/// ⑥ 库存单据子类型为空 → 去向进 problems 且整批拒出（不猜一个去向）。
#[test]
fn t1_stock_without_sub_type_blocks_export() {
    let (_dir, ctx) = test_ctx();
    let doc = ctx
        .db
        .with_conn(|conn| {
            documents::create(conn, &stock_doc_input("采购入库", "无类型电缆", 10_000))
        })
        .expect("先建合法库存单");
    // 直插把子类型置 NULL，绕开服务层「stock 必须有子类型」的写入校验——
    // 历史脏数据/手工改库正是这个形状（CHECK 允许 NULL，不允许空串），导出这层必须自己挡住。
    ctx.db
        .with_conn(|conn| {
            let doc = doc.clone();
            conn.execute(
                "UPDATE documents SET sub_type = NULL WHERE id = ?1",
                [&doc.id],
            )?;
            Ok(())
        })
        .expect("清空子类型");

    let table = ctx
        .db
        .with_conn(|conn| render_documents(conn, &doc_filter()))
        .expect("渲染 T1");
    assert!(
        table
            .problems
            .iter()
            .any(|p| p.column == "去向" && p.message.contains("缺少子类型")),
        "库存无子类型应进去向 problems：{:?}",
        table.problems
    );
    let err = table.to_tsv().unwrap_err();
    assert!(err.to_string().contains("去向"), "{err}");
}
