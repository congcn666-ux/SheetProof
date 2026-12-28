mod common;
use common::*;
use sheetproof_core::{
    detail_diff::{preflight_detail_join, JoinKeySpec, JoinStatus, JoinTable},
    engine::{Role, ScanControl},
    package::{Catalog, Package, Workbook},
    spreadsheet::{Binding, CellRange, Selection},
};
use std::io::Cursor;

fn bind_sheet<'a>(
    bytes: &'a [u8],
    role: Role,
    ctl: &'a ScanControl,
    last_row: u32,
    cols: Vec<u16>,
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
            last_col: *cols.iter().max().unwrap(),
        },
        columns: cols,
    };
    let b = if role == Role::Source {
        wb.bind_range(&cat, sel).unwrap()
    } else {
        wb.bind_statistics(&cat, sel).unwrap()
    };
    (wb, cat, b)
}

#[test]
fn trusted_join_pairs_out_of_order_unique_keys_without_leaking_key_values() {
    let src_xml = format!(
        r#"<worksheet xmlns="{MAIN}"><sheetData>
        <row r="1"><c r="A1" t="inlineStr"><is><t>编号</t></is></c><c r="B1" t="inlineStr"><is><t>姓名</t></is></c></row>
        <row r="2"><c r="A2" t="inlineStr"><is><t>KEY_SECRET_1</t></is></c><c r="B2" t="inlineStr"><is><t>张三</t></is></c></row>
        <row r="3"><c r="A3" t="inlineStr"><is><t>KEY_SECRET_2</t></is></c><c r="B3" t="inlineStr"><is><t>李四</t></is></c></row>
        </sheetData></worksheet>"#
    );
    let dst_xml = format!(
        r#"<worksheet xmlns="{MAIN}"><sheetData>
        <row r="1"><c r="A1" t="inlineStr"><is><t>编号</t></is></c><c r="B1" t="inlineStr"><is><t>姓名</t></is></c></row>
        <row r="2"><c r="A2" t="inlineStr"><is><t>KEY_SECRET_2</t></is></c><c r="B2" t="inlineStr"><is><t>李*</t></is></c></row>
        <row r="3"><c r="A3" t="inlineStr"><is><t>KEY_SECRET_1</t></is></c><c r="B3" t="inlineStr"><is><t>张*</t></is></c></row>
        </sheetData></worksheet>"#
    );
    let src_bytes = sheets(
        r#"<sheet name="原表" sheetId="1" r:id="s1"/>"#,
        &link("s1", "worksheet", "../s1.xml"),
        &[("s1.xml", &src_xml)],
    );
    let dst_bytes = sheets(
        r#"<sheet name="脱敏" sheetId="1" r:id="s1"/>"#,
        &link("s1", "worksheet", "../s1.xml"),
        &[("s1.xml", &dst_xml)],
    );
    let ctl = ScanControl::default();
    let (mut sw, sc, sb) = bind_sheet(&src_bytes, Role::Source, &ctl, 3, vec![1, 2]);
    let (mut dw, dc, db) = bind_sheet(&dst_bytes, Role::Published, &ctl, 3, vec![1, 2]);

    let out = preflight_detail_join(
        &mut JoinTable {
            workbook: &mut sw,
            catalog: &sc,
            binding: &sb,
        },
        &mut JoinTable {
            workbook: &mut dw,
            catalog: &dc,
            binding: &db,
        },
        JoinKeySpec {
            source_key: Some(1),
            published_key: Some(1),
        },
    )
    .unwrap();
    assert_eq!(out.report.status, JoinStatus::Trusted);
    assert!(out.report.type_compatible);
    assert_eq!(out.report.joinable_matched_pairs, 2);
    assert!(out.report.set_observation.person_level_assertions_allowed);
    let trusted = out.trusted.unwrap();
    assert_eq!(trusted.matched_pairs().len(), 2);
    assert!(trusted.matched_pairs().contains(&(2, 3)));
    assert!(trusted.matched_pairs().contains(&(3, 2)));

    // 序列化结果不含任何连接键原值
    let json = serde_json::to_string(&out.report).unwrap();
    assert!(!json.contains("KEY_SECRET_1"));
    assert!(!json.contains("KEY_SECRET_2"));
}

#[test]
fn duplicate_missing_and_type_conflict_keys_block_silent_pairing() {
    let dup_xml = format!(
        r#"<worksheet xmlns="{MAIN}"><sheetData>
        <row r="1"><c r="A1" t="inlineStr"><is><t>编号</t></is></c><c r="B1" t="inlineStr"><is><t>值</t></is></c></row>
        <row r="2"><c r="A2" t="inlineStr"><is><t>K1</t></is></c><c r="B2" t="inlineStr"><is><t>A</t></is></c></row>
        <row r="3"><c r="A3" t="inlineStr"><is><t>K1</t></is></c><c r="B3" t="inlineStr"><is><t>B</t></is></c></row>
        <row r="4"><c r="B4" t="inlineStr"><is><t>缺键行</t></is></c></row>
        </sheetData></worksheet>"#
    );
    let num_xml = format!(
        r#"<worksheet xmlns="{MAIN}"><sheetData>
        <row r="1"><c r="A1" t="inlineStr"><is><t>编号</t></is></c><c r="B1" t="inlineStr"><is><t>值</t></is></c></row>
        <row r="2"><c r="A2"><v>1</v></c><c r="B2" t="inlineStr"><is><t>X</t></is></c></row>
        <row r="3"><c r="A3"><v>2</v></c><c r="B3" t="inlineStr"><is><t>Y</t></is></c></row>
        </sheetData></worksheet>"#
    );
    let src_bytes = sheets(
        r#"<sheet name="原表" sheetId="1" r:id="s1"/>"#,
        &link("s1", "worksheet", "../s1.xml"),
        &[("s1.xml", &dup_xml)],
    );
    let dst_bytes = sheets(
        r#"<sheet name="脱敏" sheetId="1" r:id="s1"/>"#,
        &link("s1", "worksheet", "../s1.xml"),
        &[("s1.xml", &num_xml)],
    );
    let ctl = ScanControl::default();
    let (mut sw, sc, sb) = bind_sheet(&src_bytes, Role::Source, &ctl, 4, vec![1, 2]);
    let (mut dw, dc, db) = bind_sheet(&dst_bytes, Role::Published, &ctl, 3, vec![1, 2]);

    let out = preflight_detail_join(
        &mut JoinTable {
            workbook: &mut sw,
            catalog: &sc,
            binding: &sb,
        },
        &mut JoinTable {
            workbook: &mut dw,
            catalog: &dc,
            binding: &db,
        },
        JoinKeySpec {
            source_key: Some(1),
            published_key: Some(1),
        },
    )
    .unwrap();
    assert_eq!(out.report.status, JoinStatus::Blocked);
    assert!(out.trusted.is_none());
    assert!(!out.report.type_compatible);
    assert_eq!(out.report.source.duplicate_key_groups, 1);
    assert_eq!(out.report.source.missing_key_count, 1);
    assert!(!out.report.set_observation.person_level_assertions_allowed);
}

#[test]
fn keyless_comparison_returns_set_observation_only_without_person_level_assertions() {
    let xml = format!(
        r#"<worksheet xmlns="{MAIN}"><sheetData>
        <row r="1"><c r="A1" t="inlineStr"><is><t>值</t></is></c></row>
        <row r="2"><c r="A2" t="inlineStr"><is><t>甲</t></is></c></row>
        <row r="3"><c r="A3" t="inlineStr"><is><t>乙</t></is></c></row>
        </sheetData></worksheet>"#
    );
    let bytes = sheets(
        r#"<sheet name="表1" sheetId="1" r:id="s1"/>"#,
        &link("s1", "worksheet", "../s1.xml"),
        &[("s1.xml", &xml)],
    );
    let ctl = ScanControl::default();
    let (mut sw, sc, sb) = bind_sheet(&bytes, Role::Source, &ctl, 3, vec![1]);
    let (mut dw, dc, db) = bind_sheet(&bytes, Role::Published, &ctl, 3, vec![1]);

    let out = preflight_detail_join(
        &mut JoinTable {
            workbook: &mut sw,
            catalog: &sc,
            binding: &sb,
        },
        &mut JoinTable {
            workbook: &mut dw,
            catalog: &dc,
            binding: &db,
        },
        JoinKeySpec {
            source_key: None,
            published_key: None,
        },
    )
    .unwrap();
    assert_eq!(out.report.status, JoinStatus::SetObservationOnly);
    assert!(out.trusted.is_none());
    assert!(!out.report.set_observation.person_level_assertions_allowed);
    assert_eq!(out.report.set_observation.source_row_count, 2);
    assert_eq!(out.report.set_observation.published_row_count, 2);
    assert_eq!(out.report.set_observation.row_delta, 0);
}
