mod common;
use common::*;
use sheetproof_core::{
    engine::{Assessment, Decision, Role, ScanControl, Session},
    package::Package,
    policy::Policy,
    privacy::{FieldSpec, ObjectKind, PartState, PrivacyRule, Semantic, SourceFields},
    report::SafeReport,
    spreadsheet::{CellRange, Selection},
};
use std::io::Cursor;

fn source_ids() -> (SourceFields, Vec<u8>) {
    let sheet = format!(
        r#"<worksheet xmlns="{MAIN}"><sheetData>
        <row r="1"><c r="A1" t="inlineStr"><is><t>学院</t></is></c><c r="B1" t="inlineStr"><is><t>学号</t></is></c></row>
        <row r="2"><c r="A2" t="inlineStr"><is><t>甲院</t></is></c><c r="B2" t="inlineStr"><is><t>STU202601</t></is></c></row>
        <row r="3"><c r="A3" t="inlineStr"><is><t>乙院</t></is></c><c r="B3" t="inlineStr"><is><t>STU202602</t></is></c></row>
        </sheetData></worksheet>"#
    );
    let data = sheets(
        r#"<sheet name="原表" sheetId="1" r:id="s1"/>"#,
        &link("s1", "worksheet", "../s1.xml"),
        &[("s1.xml", &sheet)],
    );
    let ctl = ScanControl::default();
    let mut wb = Package::open(
        Cursor::new(&data),
        "source.xlsx".as_ref(),
        Role::Source,
        &ctl,
    )
    .unwrap()
    .workbook()
    .unwrap();
    let cat = wb.catalog().unwrap();
    let binding = wb
        .bind_range(
            &cat,
            Selection {
                sheet_order: 1,
                header_row: 1,
                data: CellRange {
                    first_row: 2,
                    last_row: 3,
                    first_col: 1,
                    last_col: 2,
                },
                columns: vec![2],
            },
        )
        .unwrap();
    let fields = wb
        .source_fields(&cat, &binding, &[FieldSpec::new(2, Semantic::Identifier)])
        .unwrap();
    (fields, data)
}

fn external_pkg(ext_xml: &str, ext_target: &str) -> Vec<u8> {
    let overrides = format!(
        r#"{}<Override PartName="/s1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/><Override PartName="/ext1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.externalLink+xml"/>"#,
        main_type()
    );
    let ct_xml = types(&overrides);
    let wb_xml = format!(
        r#"<workbook xmlns="{MAIN}" xmlns:r="{OFFICE}"><sheets><sheet name="公示" sheetId="1" r:id="s1"/></sheets><externalReferences><externalReference r:id="e1"/></externalReferences></workbook>"#
    );
    let wb_rels = rels(&format!(
        "{}{}",
        link("s1", "worksheet", "../s1.xml"),
        link("e1", "externalLink", "../ext1.xml")
    ));
    let ext_rels = format!(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/externalLinkPath" Target="{ext_target}" TargetMode="External"/></Relationships>"#
    );
    let s1 = format!(r#"<worksheet xmlns="{MAIN}"><sheetData/></worksheet>"#);
    let root_xml = root();
    zip(&[
        ("[Content_Types].xml", &ct_xml),
        ("_rels/.rels", &root_xml),
        ("custom/book.xml", &wb_xml),
        ("custom/_rels/book.xml.rels", &wb_rels),
        ("s1.xml", &s1),
        ("ext1.xml", ext_xml),
        ("_rels/ext1.xml.rels", &ext_rels),
    ])
}

#[test]
fn unreachable_external_target_detects_cached_ids_offline_without_leaking_target() {
    let (fields, src_bytes) = source_ids();
    let ext_xml = format!(
        r#"<externalLink xmlns="{MAIN}" xmlns:r="{OFFICE}">
        <externalBook r:id="rId1">
          <sheetNames><sheetName val="内部源表"/></sheetNames>
          <sheetDataSet>
            <sheetData sheetId="0">
              <row r="2"><cell r="B2" t="str"><v>STU202601</v></cell></row>
              <row r="3"><cell r="B3" t="str"><v>STU202602</v></cell></row>
            </sheetData>
          </sheetDataSet>
        </externalBook>
        </externalLink>"#
    );
    let unreachable = "https://127.0.0.1:1/never-reachable/secret-path.xlsx";
    let dst_bytes = external_pkg(&ext_xml, unreachable);

    let ctl = ScanControl::default();
    let mut wb = open(&dst_bytes, &ctl).unwrap();
    let cat = wb.catalog().unwrap();
    let report = wb.check_privacy(&cat, &fields).unwrap();

    let ext_part = wb.lookup("ext1.xml").unwrap();
    assert_eq!(report.objects.parts[ext_part - 1].state, PartState::Checked);
    assert!(report
        .groups
        .iter()
        .any(|g| g.part == ext_part && g.rule == PrivacyRule::Text && g.distinct == 2));

    // 端到端 SafeReport 验证目标 URL 绝不外泄
    let dir = tempfile::tempdir_in(".").unwrap();
    let src_path = dir.path().join("src.xlsx");
    let dst_path = dir.path().join("dst.xlsx");
    std::fs::write(&src_path, &src_bytes).unwrap();
    std::fs::write(&dst_path, &dst_bytes).unwrap();
    let policy_json = serde_json::json!({
        "policy_version": 1,
        "normalization_version": 1,
        "source": {
            "sheet_order": 1,
            "sheet_id": 1,
            "sheet_name": "原表",
            "state": "visible",
            "header_row": 1,
            "headers": [{"column": 1, "title": "学院"}, {"column": 2, "title": "学号"}],
            "data": "A2:B3"
        },
        "prohibited": [
            {"column": 2, "semantic": "identifier", "matching": "semantic_v1", "exclude": []}
        ],
        "statistics": "off",
        "automation": {
            "require_statistics": false,
            "privacy": "all_supported",
            "report": "safe_summary",
            "budget": {"version": 1}
        }
    });
    let policy = Policy::parse(&serde_json::to_vec(&policy_json).unwrap()).unwrap();
    let check = Session::new(&policy)
        .run(&src_path, &dst_path, |_| {})
        .unwrap();
    let safe = SafeReport::from_check(&check).unwrap();
    assert_eq!(safe.exit_code(), 1);
    let text = String::from_utf8(safe.to_json().unwrap()).unwrap();
    for forbidden in ["secret-path.xlsx", "127.0.0.1", "STU202601", "内部源表"] {
        assert!(!text.contains(forbidden), "safe report leaked {forbidden}");
    }
}

#[test]
fn clean_external_cache_has_no_false_positive_and_corrupt_or_dde_degrades() {
    let (fields, _) = source_ids();
    let clean_xml = format!(
        r#"<externalLink xmlns="{MAIN}" xmlns:r="{OFFICE}">
        <externalBook r:id="rId1">
          <sheetNames><sheetName val="汇总表"/></sheetNames>
          <sheetDataSet>
            <sheetData sheetId="0">
              <row r="2"><cell r="A2" t="str"><v>甲院</v></cell><cell r="B2"><v>2</v></cell></row>
            </sheetData>
          </sheetDataSet>
        </externalBook>
        </externalLink>"#
    );
    let ctl = ScanControl::default();
    let clean_bytes = external_pkg(&clean_xml, "file:///Z:/offline/summary.xlsx");
    let mut wb = open(&clean_bytes, &ctl).unwrap();
    let cat = wb.catalog().unwrap();
    let report = wb.check_privacy(&cat, &fields).unwrap();
    assert!(report.groups.is_empty());
    let assess = Assessment::evaluate(&report, Ok(None));
    assert_eq!(assess.decision, Decision::PrivacyOnly);
    assert_eq!(assess.runtime_exit(), 0);

    // 损坏 XML 降级
    let bad_bytes = external_pkg("<externalLink><broken", "file:///Z:/bad.xlsx");
    let mut wb_bad = open(&bad_bytes, &ctl).unwrap();
    let cat_bad = wb_bad.catalog().unwrap();
    let report_bad = wb_bad.check_privacy(&cat_bad, &fields).unwrap();
    let ext_part = wb_bad.lookup("ext1.xml").unwrap();
    assert_eq!(
        report_bad.objects.parts[ext_part - 1].state,
        PartState::Review(ObjectKind::ExternalLink)
    );
    assert_eq!(
        Assessment::evaluate(&report_bad, Ok(None)).runtime_exit(),
        4
    );

    // DDE 外链非 externalBook 降级为复核/不放行
    let dde_xml = format!(
        r#"<externalLink xmlns="{MAIN}"><ddeLink ddeService="Excel" ddeTopic="Sheet1"/></externalLink>"#
    );
    let dde_bytes = external_pkg(&dde_xml, "file:///Z:/dde.xlsx");
    let mut wb_dde = open(&dde_bytes, &ctl).unwrap();
    let cat_dde = wb_dde.catalog().unwrap();
    let report_dde = wb_dde.check_privacy(&cat_dde, &fields).unwrap();
    let dde_part = wb_dde.lookup("ext1.xml").unwrap();
    assert_eq!(
        report_dde.objects.parts[dde_part - 1].state,
        PartState::Review(ObjectKind::ExternalLink)
    );
    assert_ne!(
        Assessment::evaluate(&report_dde, Ok(None)).runtime_exit(),
        0
    );
}
