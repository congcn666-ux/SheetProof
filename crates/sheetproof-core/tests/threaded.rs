mod common;
use common::*;
use sheetproof_core::{
    engine::{Assessment, Decision, Execution, Role, ScanControl},
    package::Package,
    privacy::{FieldSpec, PartState, PrivacyRule, Semantic, SourceFields},
    report::SafeReport,
    spreadsheet::{CellRange, Selection},
};
use std::io::Cursor;

const THREADED_NS: &str = "http://schemas.microsoft.com/office/spreadsheetml/2018/threadedcomments";

fn source_names_and_ids() -> SourceFields {
    let sheet = format!(
        r#"<worksheet xmlns="{MAIN}"><sheetData>
        <row r="1"><c r="A1" t="inlineStr"><is><t>姓名</t></is></c><c r="B1" t="inlineStr"><is><t>学号</t></is></c></row>
        <row r="2"><c r="A2" t="inlineStr"><is><t>张明远</t></is></c><c r="B2" t="inlineStr"><is><t>STU202601</t></is></c></row>
        <row r="3"><c r="A3" t="inlineStr"><is><t>李嘉宁</t></is></c><c r="B3" t="inlineStr"><is><t>STU202602</t></is></c></row>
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
                columns: vec![1, 2],
            },
        )
        .unwrap();
    wb.source_fields(
        &cat,
        &binding,
        &[
            FieldSpec::new(1, Semantic::Name),
            FieldSpec::new(2, Semantic::Identifier),
        ],
    )
    .unwrap()
}

fn threaded_pkg(entries: &[(&str, &str)], wb_rels: &str) -> Vec<u8> {
    let mut overrides = main_type().to_owned();
    for &(name, _) in entries {
        if name.ends_with(".rels") {
            continue;
        }
        let ct = if name.starts_with("s1") {
            "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"
        } else if name.contains("person") {
            "application/vnd.ms-excel.person+xml"
        } else {
            "application/vnd.ms-excel.threadedcomments+xml"
        };
        overrides.push_str(&format!(
            r#"<Override PartName="/{name}" ContentType="{ct}"/>"#
        ));
    }
    let ct_xml = types(&overrides);
    let wb_xml = format!(
        r#"<workbook xmlns="{MAIN}" xmlns:r="{OFFICE}"><sheets><sheet name="公示" sheetId="1" r:id="s1"/></sheets></workbook>"#
    );
    let wb_rels_xml = rels(wb_rels);
    let root_xml = root();
    let mut all: Vec<(&str, &str)> = vec![
        ("[Content_Types].xml", &ct_xml),
        ("_rels/.rels", &root_xml),
        ("custom/book.xml", &wb_xml),
        ("custom/_rels/book.xml.rels", &wb_rels_xml),
    ];
    all.extend_from_slice(entries);
    zip(&all)
}

#[test]
fn display_name_and_orphan_person_detected_without_leaking_names_in_safe_report() {
    let fields = source_names_and_ids();
    let sheet = format!(r#"<worksheet xmlns="{MAIN}"><sheetData/></worksheet>"#);
    // 正文无任何敏感值，但人员显示名含原表姓名与学号，且另有一条未被引用的孤立人员项含第二位学号
    let persons = format!(
        r#"<personList xmlns="{THREADED_NS}">
        <person id="{{P1}}" displayName="张明远" userId="STU202601"/>
        <person id="{{ORPHAN}}" displayName="STU202602"/>
        </personList>"#
    );
    let tc = format!(
        r#"<ThreadedComments xmlns="{THREADED_NS}">
        <threadedComment ref="A1" personId="{{P1}}" id="{{C1}}"><text>已核对无误</text></threadedComment>
        </ThreadedComments>"#
    );
    let bytes = threaded_pkg(
        &[
            ("s1.xml", &sheet),
            (
                "_rels/s1.xml.rels",
                &rels(&link("tc1", "threadedComment", "tc1.xml")),
            ),
            ("tc1.xml", &tc),
            ("persons.xml", &persons),
        ],
        &format!(
            "{}{}",
            link("s1", "worksheet", "../s1.xml"),
            link("p1", "person", "../persons.xml")
        ),
    );
    let ctl = ScanControl::default();
    let mut wb = open(&bytes, &ctl).unwrap();
    let cat = wb.catalog().unwrap();
    let report = wb.check_privacy(&cat, &fields).unwrap();

    // 字段 1（姓名->REVIEW-VALUE）与字段 2（学号->PRIV-TEXT，命中 2 个不同值）均检出
    assert!(report
        .groups
        .iter()
        .any(|g| g.field == 1 && g.rule == PrivacyRule::Review));
    assert!(report
        .groups
        .iter()
        .any(|g| g.field == 2 && g.rule == PrivacyRule::Text && g.distinct == 2));

    let tc_part = wb.lookup("tc1.xml").unwrap();
    let p_part = wb.lookup("persons.xml").unwrap();
    assert_eq!(report.objects.parts[tc_part - 1].state, PartState::Checked);
    assert_eq!(report.objects.parts[p_part - 1].state, PartState::Checked);

    let assess = Assessment::evaluate(&report, Ok(None));
    assert_eq!(assess.decision, Decision::Fix);
    assert_eq!(assess.runtime_exit(), 1);

    // 真实端到端 SafeReport 外发摘要中绝不含姓名或学号
    let dir = tempfile::tempdir_in(".").unwrap();
    let src_path = dir.path().join("source.xlsx");
    let dst_path = dir.path().join("published.xlsx");
    let src_sheet = format!(
        r#"<worksheet xmlns="{MAIN}"><sheetData>
        <row r="1"><c r="A1" t="inlineStr"><is><t>姓名</t></is></c><c r="B1" t="inlineStr"><is><t>学号</t></is></c></row>
        <row r="2"><c r="A2" t="inlineStr"><is><t>张明远</t></is></c><c r="B2" t="inlineStr"><is><t>STU202601</t></is></c></row>
        <row r="3"><c r="A3" t="inlineStr"><is><t>李嘉宁</t></is></c><c r="B3" t="inlineStr"><is><t>STU202602</t></is></c></row>
        </sheetData></worksheet>"#
    );
    let src_bytes = sheets(
        r#"<sheet name="原表" sheetId="1" r:id="s1"/>"#,
        &link("s1", "worksheet", "../s1.xml"),
        &[("s1.xml", &src_sheet)],
    );
    std::fs::write(&src_path, &src_bytes).unwrap();
    std::fs::write(&dst_path, &bytes).unwrap();
    let policy_json = serde_json::json!({
        "policy_version": 1,
        "normalization_version": 1,
        "source": {
            "sheet_order": 1,
            "sheet_id": 1,
            "sheet_name": "原表",
            "state": "visible",
            "header_row": 1,
            "headers": [{"column": 1, "title": "姓名"}, {"column": 2, "title": "学号"}],
            "data": "A2:B3"
        },
        "prohibited": [
            {"column": 1, "semantic": "name", "matching": "semantic_v1", "exclude": []},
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
    let policy =
        sheetproof_core::policy::Policy::parse(&serde_json::to_vec(&policy_json).unwrap()).unwrap();
    let check = sheetproof_core::engine::Session::new(&policy)
        .run(&src_path, &dst_path, |_| {})
        .unwrap();
    let safe = SafeReport::from_check(&check).unwrap();
    assert_eq!(safe.exit_code(), 1);
    let check_json = String::from_utf8(safe.to_json().unwrap()).unwrap();
    for secret in [
        "张明远",
        "李嘉宁",
        "STU202601",
        "STU202602",
        "{P1}",
        "{ORPHAN}",
    ] {
        assert!(!check_json.contains(secret), "safe report leaked {secret}");
    }
}

#[test]
fn missing_person_relation_preserves_comment_body_evidence_and_flags_gap() {
    let fields = source_names_and_ids();
    let sheet = format!(r#"<worksheet xmlns="{MAIN}"><sheetData/></worksheet>"#);
    let tc = format!(
        r#"<ThreadedComments xmlns="{THREADED_NS}">
        <threadedComment ref="B2" personId="{{MISSING}}" id="{{C1}}"><text>请删除 STU202601 的记录</text></threadedComment>
        </ThreadedComments>"#
    );
    let bytes = threaded_pkg(
        &[
            ("s1.xml", &sheet),
            (
                "_rels/s1.xml.rels",
                &rels(&link("tc1", "threadedComment", "tc1.xml")),
            ),
            ("tc1.xml", &tc),
        ],
        &link("s1", "worksheet", "../s1.xml"),
    );
    let ctl = ScanControl::default();
    let mut wb = open(&bytes, &ctl).unwrap();
    let cat = wb.catalog().unwrap();
    let report = wb.check_privacy(&cat, &fields).unwrap();

    // 正文命中完整保留，且因缺失人员关联不标为完整通过
    assert!(report
        .groups
        .iter()
        .any(|g| g.field == 2 && g.rule == PrivacyRule::Text && g.positions == 1));
    let assess = Assessment::evaluate(&report, Ok(None));
    assert_eq!(assess.decision, Decision::Fix);
    assert_eq!(assess.execution, Execution::Partial);
    assert_eq!(assess.runtime_exit(), 4);
}

#[test]
fn clean_threaded_comment_and_person_produce_zero_hits_and_upgrade_to_checked() {
    let fields = source_names_and_ids();
    let sheet = format!(r#"<worksheet xmlns="{MAIN}"><sheetData/></worksheet>"#);
    let persons = format!(
        r#"<personList xmlns="{THREADED_NS}"><person id="{{P1}}" displayName="审阅员甲"/></personList>"#
    );
    let tc = format!(
        r#"<ThreadedComments xmlns="{THREADED_NS}">
        <threadedComment ref="A1" personId="{{P1}}" id="{{C1}}"><text>格式核验通过</text></threadedComment>
        </ThreadedComments>"#
    );
    let bytes = threaded_pkg(
        &[
            ("s1.xml", &sheet),
            (
                "_rels/s1.xml.rels",
                &rels(&link("tc1", "threadedComment", "tc1.xml")),
            ),
            ("tc1.xml", &tc),
            ("persons.xml", &persons),
        ],
        &format!(
            "{}{}",
            link("s1", "worksheet", "../s1.xml"),
            link("p1", "person", "../persons.xml")
        ),
    );
    let ctl = ScanControl::default();
    let mut wb = open(&bytes, &ctl).unwrap();
    let cat = wb.catalog().unwrap();
    let report = wb.check_privacy(&cat, &fields).unwrap();
    assert!(report.groups.is_empty());
    let assess = Assessment::evaluate(&report, Ok(None));
    assert_eq!(assess.decision, Decision::PrivacyOnly);
    assert_eq!(assess.runtime_exit(), 0);
}
