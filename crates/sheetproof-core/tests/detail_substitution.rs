mod common;
use common::*;
use sheetproof_core::{
    detail_diff::{
        check_substitution_consistency, preflight_detail_join, ColumnPair, JoinKeySpec, JoinStatus,
        JoinTable,
    },
    engine::{Role, ScanControl},
    package::{Catalog, Package, Workbook},
    spreadsheet::{Binding, CellRange, Selection},
};
use std::io::Cursor;

fn bind_two<'a>(
    bytes: &'a [u8],
    role: Role,
    ctl: &'a ScanControl,
    last_row: u32,
) -> (Workbook<'a, Cursor<&'a [u8]>>, Catalog, Binding) {
    let mut wb = Package::open(Cursor::new(bytes), "book.xlsx".as_ref(), role, ctl)
        .unwrap()
        .workbook()
        .unwrap();
    let cat = wb.catalog().unwrap();
    let sel = Selection {
        sheet_order: 1,
        header_row: 1,
        data: CellRange {
            first_row: 2,
            last_row,
            first_col: 1,
            last_col: 2,
        },
        columns: vec![1, 2],
    };
    let b = if role == Role::Source {
        wb.bind_range(&cat, sel).unwrap()
    } else {
        wb.bind_statistics(&cat, sel).unwrap()
    };
    (wb, cat, b)
}

fn make_book(rows: &[(&str, &str)]) -> Vec<u8> {
    let mut body = String::from(
        r#"<row r="1"><c r="A1" t="inlineStr"><is><t>键</t></is></c><c r="B1" t="inlineStr"><is><t>姓名</t></is></c></row>"#,
    );
    for (idx, &(k, v)) in rows.iter().enumerate() {
        let r = idx + 2;
        body.push_str(&format!(
            r#"<row r="{r}"><c r="A{r}" t="inlineStr"><is><t>{k}</t></is></c><c r="B{r}" t="inlineStr"><is><t>{v}</t></is></c></row>"#
        ));
    }
    let xml = format!(r#"<worksheet xmlns="{MAIN}"><sheetData>{body}</sheetData></worksheet>"#);
    sheets(
        r#"<sheet name="明细" sheetId="1" r:id="s1"/>"#,
        &link("s1", "worksheet", "../s1.xml"),
        &[("s1.xml", &xml)],
    )
}

#[test]
fn clean_bijective_substitution_is_consistent_regardless_of_row_order() {
    let src_rows = [
        ("K01", "原值甲"),
        ("K02", "原值甲"),
        ("K03", "原值乙"),
        ("K04", "原值丙"),
    ];
    // 乱序但严格双射一致脱敏：原值甲->代号A，原值乙->代号B，原值丙->代号C
    let dst_rows_shuffled = [
        ("K04", "代号C"),
        ("K02", "代号A"),
        ("K01", "代号A"),
        ("K03", "代号B"),
    ];
    let src_bytes = make_book(&src_rows);
    let dst_bytes = make_book(&dst_rows_shuffled);
    let ctl = ScanControl::default();
    let (mut sw, sc, sb) = bind_two(&src_bytes, Role::Source, &ctl, 5);
    let (mut dw, dc, db) = bind_two(&dst_bytes, Role::Published, &ctl, 5);

    let mut st = JoinTable {
        workbook: &mut sw,
        catalog: &sc,
        binding: &sb,
    };
    let mut dt = JoinTable {
        workbook: &mut dw,
        catalog: &dc,
        binding: &db,
    };
    let pre = preflight_detail_join(
        &mut st,
        &mut dt,
        JoinKeySpec {
            source_key: Some(1),
            published_key: Some(1),
        },
    )
    .unwrap();
    assert_eq!(pre.report.status, JoinStatus::Trusted);
    let sub = check_substitution_consistency(
        &pre.trusted.unwrap(),
        &mut st,
        &mut dt,
        &[ColumnPair {
            source_column: 2,
            published_column: 2,
        }],
    )
    .unwrap();
    assert!(sub.consistent);
    assert_eq!(sub.deleted_row_count, 0);
    assert_eq!(sub.added_row_count, 0);
    assert_eq!(sub.columns[0].unchanged_count, 0);
    assert_eq!(sub.columns[0].multi_substitution_groups, 0);
    assert_eq!(sub.columns[0].collision_groups, 0);
}

#[test]
fn all_five_substitution_problems_detected_order_independently_and_without_leaking_keys() {
    // 构造同时触发 5 类问题的合成对照：
    // 1) 删行：K_DEL 在原表存在、发布表缺失
    // 2) 增行：K_ADD 在发布表新增、原表不存在
    // 3) 未变原值：K_RAW 原值 RAW_SECRET 未被替换
    // 4) 同值多替换：K_M1/K_M2 相同原值 SAME_SRC 被分别替换为 SUB_1 和 SUB_2
    // 5) 不同值碰撞：K_C1(DIFF_A) 与 K_C2(DIFF_B) 被碰撞映射到同一替换值 COLLIDED_TOKEN
    let src_rows = [
        ("K_DEL", "被删值"),
        ("K_RAW", "RAW_SECRET"),
        ("K_M1", "SAME_SRC"),
        ("K_M2", "SAME_SRC"),
        ("K_C1", "DIFF_A"),
        ("K_C2", "DIFF_B"),
    ];
    let dst_ordered = [
        ("K_RAW", "RAW_SECRET"),
        ("K_M1", "SUB_1"),
        ("K_M2", "SUB_2"),
        ("K_C1", "COLLIDED_TOKEN"),
        ("K_C2", "COLLIDED_TOKEN"),
        ("K_ADD", "NEW_ROW_VAL"),
    ];
    let dst_reversed: Vec<_> = dst_ordered.iter().copied().rev().collect();

    let run = |dst_slice: &[(&str, &str)]| {
        let src_bytes = make_book(&src_rows);
        let dst_bytes = make_book(dst_slice);
        let ctl = ScanControl::default();
        let (mut sw, sc, sb) = bind_two(&src_bytes, Role::Source, &ctl, 7);
        let (mut dw, dc, db) = bind_two(&dst_bytes, Role::Published, &ctl, 7);
        let mut st = JoinTable {
            workbook: &mut sw,
            catalog: &sc,
            binding: &sb,
        };
        let mut dt = JoinTable {
            workbook: &mut dw,
            catalog: &dc,
            binding: &db,
        };
        let pre = preflight_detail_join(
            &mut st,
            &mut dt,
            JoinKeySpec {
                source_key: Some(1),
                published_key: Some(1),
            },
        )
        .unwrap();
        assert_eq!(pre.report.status, JoinStatus::Trusted);
        check_substitution_consistency(
            &pre.trusted.unwrap(),
            &mut st,
            &mut dt,
            &[ColumnPair {
                source_column: 2,
                published_column: 2,
            }],
        )
        .unwrap()
    };

    let r1 = run(&dst_ordered);
    let r2 = run(&dst_reversed);

    // 乱序不影响五类问题的检出结论与计数
    for r in [&r1, &r2] {
        assert!(!r.consistent);
        assert_eq!(r.deleted_row_count, 1);
        assert_eq!(r.added_row_count, 1);
        assert_eq!(r.columns[0].unchanged_count, 1);
        assert_eq!(r.columns[0].multi_substitution_groups, 1);
        assert_eq!(r.columns[0].collision_groups, 1);
    }

    // 序列化结果绝不含任何连接键原值或敏感字段值
    let json = serde_json::to_string(&r1).unwrap();
    for secret in [
        "K_DEL",
        "K_ADD",
        "K_RAW",
        "RAW_SECRET",
        "SAME_SRC",
        "SUB_1",
        "COLLIDED_TOKEN",
        "DIFF_A",
        "DIFF_B",
    ] {
        assert!(
            !json.contains(secret),
            "substitution report leaked {secret}"
        );
    }
}
