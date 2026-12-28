mod common;
use common::*;
use sheetproof_core::{
    engine::ScanControl,
    privacy::ObjectKind,
    report::{read_compatible_report, ReportReadError},
    single_file::{
        inspect_single_file, inspect_single_workbook, CandidateKind, SINGLE_FILE_SCHEMA,
    },
};
use std::path::Path;

#[test]
fn single_file_lists_hidden_structures_objects_and_heuristic_candidates_without_dual_clear() {
    let overrides = format!(
        r#"{}<Default Extension="png" ContentType="image/png"/>
        <Override PartName="/s1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
        <Override PartName="/s2.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
        <Override PartName="/d1.xml" ContentType="application/vnd.openxmlformats-officedocument.drawing+xml"/>"#,
        main_type()
    );
    let ct = types(&overrides);
    let wb_xml = format!(
        r#"<workbook xmlns="{MAIN}" xmlns:r="{OFFICE}"><sheets>
        <sheet name="公示" sheetId="1" r:id="s1"/>
        <sheet name="隐藏明细" sheetId="2" state="veryHidden" r:id="s2"/>
        </sheets></workbook>"#
    );
    let wb_rels = rels(&format!(
        "{}{}",
        link("s1", "worksheet", "../s1.xml"),
        link("s2", "worksheet", "../s2.xml")
    ));
    let s1 = format!(
        r#"<worksheet xmlns="{MAIN}" xmlns:r="{OFFICE}"><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>甲院汇总</t></is></c></row></sheetData><drawing r:id="dr1"/></worksheet>"#
    );
    // 虚构校验码合法的 18 位合成身份证 + 合成手机号 + 合成邮箱（绝非真实个人信息）
    let s2 = format!(
        r#"<worksheet xmlns="{MAIN}"><sheetData>
        <row r="1" hidden="1">
          <c r="A1" t="inlineStr"><is><t>11010519491231002X</t></is></c>
          <c r="B1" t="inlineStr"><is><t>13800138000</t></is></c>
          <c r="C1" t="inlineStr"><is><t>demo@example.invalid</t></is></c>
        </row>
        </sheetData></worksheet>"#
    );
    let d1 = format!(
        r#"<xdr:wsDr xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="{OFFICE}">
        <xdr:twoCellAnchor><xdr:from><xdr:col>0</xdr:col><xdr:row>0</xdr:row></xdr:from>
        <xdr:pic><xdr:nvPicPr><xdr:cNvPr id="1" name="img"/></xdr:nvPicPr><xdr:blipFill><a:blip r:embed="img1"/></xdr:blipFill></xdr:pic></xdr:twoCellAnchor></xdr:wsDr>"#
    );
    let root_xml = root();
    let bytes = zip(&[
        ("[Content_Types].xml", &ct),
        ("_rels/.rels", &root_xml),
        ("custom/book.xml", &wb_xml),
        ("custom/_rels/book.xml.rels", &wb_rels),
        ("s1.xml", &s1),
        (
            "_rels/s1.xml.rels",
            &rels(&link("dr1", "drawing", "d1.xml")),
        ),
        ("s2.xml", &s2),
        ("d1.xml", &d1),
        ("_rels/d1.xml.rels", &rels(&link("img1", "image", "p.png"))),
        ("p.png", "fake-png"),
    ]);

    let ctl = ScanControl::default();
    let mut wb = open(&bytes, &ctl).unwrap();
    let cat = wb.catalog().unwrap();
    let report = inspect_single_workbook(&mut wb, &cat).unwrap();

    assert_eq!(report.schema, SINGLE_FILE_SCHEMA);
    assert!(!report.source_present);
    assert_eq!(report.statistics_truth, "unavailable");
    assert!(!report.can_clear_dual_file_gate);
    assert_eq!(report.hidden_structures.very_hidden_sheets, 1);
    assert_eq!(report.hidden_structures.hidden_rows, 1);
    assert_eq!(report.object_coverage.get(&ObjectKind::Image), Some(&1));

    // 三类格式候选均检出且标注仅启发式，不写来自原表，且报告 JSON 绝不泄露原值
    assert!(report
        .format_candidates
        .iter()
        .all(|c| c.attribution == "heuristic_format_only"));
    assert!(report
        .format_candidates
        .iter()
        .any(|c| c.kind == CandidateKind::CnIdCard18));
    assert!(report
        .format_candidates
        .iter()
        .any(|c| c.kind == CandidateKind::CnMobile11));
    assert!(report
        .format_candidates
        .iter()
        .any(|c| c.kind == CandidateKind::EmailAddress));

    let json_bytes = report.to_json().unwrap();
    let json_text = String::from_utf8(json_bytes.clone()).unwrap();
    for secret in ["11010519491231002X", "13800138000", "demo@example.invalid"] {
        assert!(
            !json_text.contains(secret),
            "single file report leaked {secret}"
        );
    }
    assert!(!json_text.contains("\"clear\""));

    // 单文件报告绝不能通过双表 CI 报告契约校验
    assert_eq!(
        read_compatible_report(&json_bytes).err(),
        Some(ReportReadError::MissingVersion)
    );
}

#[test]
fn single_file_path_inspects_pivot_cache_fixture_without_source() {
    let path = Path::new("../../fixtures/synthetic/m0-03-pivot-hidden.xlsx");
    let report = inspect_single_file(path, &ScanControl::default()).unwrap();
    assert!(!report.source_present);
    assert!(!report.can_clear_dual_file_gate);
    assert!(report.hidden_structures.hidden_sheets >= 1);
    assert!(report.hidden_structures.pivot_cache_definitions >= 1);
    assert!(report.hidden_structures.pivot_cache_records >= 1);
}
