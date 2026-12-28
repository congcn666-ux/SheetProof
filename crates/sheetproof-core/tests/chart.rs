mod common;
use common::*;
use sheetproof_core::{
    engine::{Assessment, Code, Coverage, Decision, Execution, Role, ScanControl},
    package::Package,
    privacy::{FieldSpec, ObjectKind, PartState, PrivacyRule, Semantic, SourceFields},
    report::SafeReport,
    spreadsheet::{CellRange, Selection},
};
use std::io::Cursor;

const CHART_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/chart";
const DRAW_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing";
const DRAW_MAIN: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";

fn source_with_ids() -> SourceFields {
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
    wb.source_fields(&cat, &binding, &[FieldSpec::new(2, Semantic::Identifier)])
        .unwrap()
}

fn drawing_to_chart(rid: &str) -> String {
    format!(
        r#"<d:wsDr xmlns:d="{DRAW_NS}" xmlns:r="{OFFICE}" xmlns:c="{CHART_NS}">
        <d:twoCellAnchor>
          <d:from><d:col>1</d:col><d:row>1</d:row></d:from>
          <d:to><d:col>5</d:col><d:row>10</d:row></d:to>
          <d:graphicFrame><d:graphic><d:graphicData><c:chart r:id="{rid}"/></d:graphicData></d:graphic></d:graphicFrame>
        </d:twoCellAnchor></d:wsDr>"#
    )
}

fn chart_pkg(sheet_entries: &[(&str, &str)], workbook_sheets: &str, wb_rels: &str) -> Vec<u8> {
    let mut overrides = main_type().to_owned();
    for &(name, _) in sheet_entries {
        if name.ends_with(".rels") {
            continue;
        }
        let ct = if name.starts_with('s') {
            "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"
        } else if name.starts_with('d') {
            "application/vnd.openxmlformats-officedocument.drawing+xml"
        } else {
            "application/vnd.openxmlformats-officedocument.drawingml.chart+xml"
        };
        overrides.push_str(&format!(
            r#"<Override PartName="/{name}" ContentType="{ct}"/>"#
        ));
    }
    let ct_xml = types(&overrides);
    let wb_xml = format!(
        r#"<workbook xmlns="{MAIN}" xmlns:r="{OFFICE}"><sheets>{workbook_sheets}</sheets></workbook>"#
    );
    let wb_rels_xml = rels(wb_rels);
    let root_xml = root();
    let mut entries: Vec<(&str, &str)> = vec![
        ("[Content_Types].xml", &ct_xml),
        ("_rels/.rels", &root_xml),
        ("custom/book.xml", &wb_xml),
        ("custom/_rels/book.xml.rels", &wb_rels_xml),
    ];
    entries.extend_from_slice(sheet_entries);
    zip(&entries)
}

#[test]
fn chart_cache_detects_deleted_source_ids_and_clean_summary_has_no_false_positive() {
    let fields = source_with_ids();
    let sheet_clean = format!(
        r#"<worksheet xmlns="{MAIN}" xmlns:r="{OFFICE}"><sheetData>
        <row r="1"><c r="A1" t="inlineStr"><is><t>学院</t></is></c><c r="B1" t="inlineStr"><is><t>人数</t></is></c></row>
        <row r="2"><c r="A2" t="inlineStr"><is><t>甲院</t></is></c><c r="B2"><v>1</v></c></row>
        </sheetData><drawing r:id="dr1"/></worksheet>"#
    );
    let leaked_chart = format!(
        r#"<c:chartSpace xmlns:c="{CHART_NS}" xmlns:a="{DRAW_MAIN}"><c:chart><c:plotArea><c:barChart>
        <c:ser>
          <c:tx><c:v>人数分布</c:v></c:tx>
          <c:cat><c:strRef><c:strCache>
            <c:pt idx="0"><c:v>STU202601</c:v></c:pt>
            <c:pt idx="1"><c:v>STU202602</c:v></c:pt>
          </c:strCache></c:strRef></c:cat>
          <c:val><c:numRef><c:numCache>
            <c:pt idx="0"><c:v>100</c:v></c:pt>
            <c:pt idx="1"><c:v>200</c:v></c:pt>
          </c:numCache></c:numRef></c:val>
        </c:ser></c:barChart></c:plotArea></c:chart></c:chartSpace>"#
    );
    let bytes = chart_pkg(
        &[
            ("s1.xml", &sheet_clean),
            (
                "_rels/s1.xml.rels",
                &rels(&link("dr1", "drawing", "d1.xml")),
            ),
            ("d1.xml", &drawing_to_chart("ch1")),
            ("_rels/d1.xml.rels", &rels(&link("ch1", "chart", "c1.xml"))),
            ("c1.xml", &leaked_chart),
        ],
        r#"<sheet name="公示" sheetId="1" r:id="s1"/>"#,
        &link("s1", "worksheet", "../s1.xml"),
    );
    let ctl = ScanControl::default();
    let mut wb = open(&bytes, &ctl).unwrap();
    let cat = wb.catalog().unwrap();
    let report = wb.check_privacy(&cat, &fields).unwrap();

    assert_eq!(report.charts.len(), 1);
    assert!(report.charts[0].complete);
    assert_eq!(report.charts[0].users.len(), 1);
    let chart_part = wb.lookup("c1.xml").unwrap();
    assert_eq!(
        report.objects.parts[chart_part - 1].state,
        PartState::Checked
    );
    assert_eq!(report.groups.len(), 1);
    assert_eq!(report.groups[0].rule, PrivacyRule::Text);
    assert_eq!(report.groups[0].part, chart_part);
    assert_eq!(report.groups[0].positions, 2);
    assert_eq!(report.groups[0].distinct, 2);

    let assess = Assessment::evaluate(&report, Ok(None));
    assert_eq!(assess.decision, Decision::Fix);
    assert_eq!(assess.runtime_exit(), 1);

    // 纯汇总图表无误报
    let clean_chart = format!(
        r#"<c:chartSpace xmlns:c="{CHART_NS}" xmlns:a="{DRAW_MAIN}"><c:chart><c:plotArea><c:barChart>
        <c:ser>
          <c:tx><c:v>院系人数</c:v></c:tx>
          <c:cat><c:strRef><c:strCache>
            <c:pt idx="0"><c:v>甲院</c:v></c:pt>
            <c:pt idx="1"><c:v>乙院</c:v></c:pt>
          </c:strCache></c:strRef></c:cat>
          <c:val><c:numRef><c:numCache>
            <c:pt idx="0"><c:v>1</c:v></c:pt>
            <c:pt idx="1"><c:v>1</c:v></c:pt>
          </c:numCache></c:numRef></c:val>
        </c:ser></c:barChart></c:plotArea></c:chart></c:chartSpace>"#
    );
    let clean_bytes = sheets(
        r#"<sheet name="公示" sheetId="1" r:id="s1"/>"#,
        &link("s1", "worksheet", "../s1.xml"),
        &[
            ("s1.xml", &sheet_clean),
            (
                "_rels/s1.xml.rels",
                &rels(&link("dr1", "drawing", "d1.xml")),
            ),
            ("d1.xml", &drawing_to_chart("ch1")),
            ("_rels/d1.xml.rels", &rels(&link("ch1", "chart", "c1.xml"))),
            ("c1.xml", &clean_chart),
        ],
    );
    let mut wb2 = open(&clean_bytes, &ctl).unwrap();
    let cat2 = wb2.catalog().unwrap();
    let report2 = wb2.check_privacy(&cat2, &fields).unwrap();
    assert!(report2.groups.is_empty());
    let chart_part2 = wb2.lookup("c1.xml").unwrap();
    assert_eq!(
        report2.objects.parts[chart_part2 - 1].state,
        PartState::Checked
    );
}

#[test]
fn shared_chart_counted_once_while_preserving_multiple_consumers() {
    let fields = source_with_ids();
    let s1 = format!(
        r#"<worksheet xmlns="{MAIN}" xmlns:r="{OFFICE}"><sheetData/><drawing r:id="dr1"/></worksheet>"#
    );
    let s2 = format!(
        r#"<worksheet xmlns="{MAIN}" xmlns:r="{OFFICE}"><sheetData/><drawing r:id="dr2"/></worksheet>"#
    );
    let shared_chart = format!(
        r#"<c:chartSpace xmlns:c="{CHART_NS}"><c:chart><c:plotArea><c:barChart><c:ser>
        <c:cat><c:strRef><c:strCache><c:pt idx="0"><c:v>STU202601</c:v></c:pt></c:strCache></c:strRef></c:cat>
        </c:ser></c:barChart></c:plotArea></c:chart></c:chartSpace>"#
    );
    let bytes = sheets(
        r#"<sheet name="甲表" sheetId="1" r:id="s1"/><sheet name="乙表" sheetId="2" r:id="s2"/>"#,
        &format!(
            "{}{}",
            link("s1", "worksheet", "../s1.xml"),
            link("s2", "worksheet", "../s2.xml")
        ),
        &[
            ("s1.xml", &s1),
            ("s2.xml", &s2),
            (
                "_rels/s1.xml.rels",
                &rels(&link("dr1", "drawing", "d1.xml")),
            ),
            (
                "_rels/s2.xml.rels",
                &rels(&link("dr2", "drawing", "d2.xml")),
            ),
            ("d1.xml", &drawing_to_chart("ch1")),
            ("d2.xml", &drawing_to_chart("ch2")),
            (
                "_rels/d1.xml.rels",
                &rels(&link("ch1", "chart", "shared.xml")),
            ),
            (
                "_rels/d2.xml.rels",
                &rels(&link("ch2", "chart", "shared.xml")),
            ),
            ("shared.xml", &shared_chart),
        ],
    );
    let ctl = ScanControl::default();
    let mut wb = open(&bytes, &ctl).unwrap();
    let cat = wb.catalog().unwrap();
    let report = wb.check_privacy(&cat, &fields).unwrap();

    assert_eq!(report.charts.len(), 1);
    assert_eq!(report.charts[0].users.len(), 2);
    assert_eq!(report.groups.len(), 1);
    // 共享图表只计一次，绝不重复加倍
    assert_eq!(report.groups[0].positions, 1);
    assert_eq!(report.groups[0].distinct, 1);
}

#[test]
fn broken_chart_link_and_malformed_chart_are_marked_incomplete() {
    let fields = source_with_ids();
    let s1 = format!(
        r#"<worksheet xmlns="{MAIN}" xmlns:r="{OFFICE}"><sheetData/><drawing r:id="dr1"/></worksheet>"#
    );
    // 1) 断链图表
    let broken_bytes = sheets(
        r#"<sheet name="公示" sheetId="1" r:id="s1"/>"#,
        &link("s1", "worksheet", "../s1.xml"),
        &[
            ("s1.xml", &s1),
            (
                "_rels/s1.xml.rels",
                &rels(&link("dr1", "drawing", "d1.xml")),
            ),
            ("d1.xml", &drawing_to_chart("ch1")),
            (
                "_rels/d1.xml.rels",
                &rels(&link("ch1", "chart", "missing-chart.xml")),
            ),
        ],
    );
    let ctl = ScanControl::default();
    let mut wb = open(&broken_bytes, &ctl).unwrap();
    let cat = wb.catalog().unwrap();
    let report = wb.check_privacy(&cat, &fields).unwrap();
    let assess = Assessment::evaluate(&report, Ok(None));
    assert_eq!(assess.execution, Execution::Partial);
    assert_ne!(assess.coverage, Coverage::Checked);
    assert_eq!(assess.runtime_exit(), 4);

    // 2) 损坏的图表 XML 绝不标为 Checked
    let malformed_bytes = sheets(
        r#"<sheet name="公示" sheetId="1" r:id="s1"/>"#,
        &link("s1", "worksheet", "../s1.xml"),
        &[
            ("s1.xml", &s1),
            (
                "_rels/s1.xml.rels",
                &rels(&link("dr1", "drawing", "d1.xml")),
            ),
            ("d1.xml", &drawing_to_chart("ch1")),
            ("_rels/d1.xml.rels", &rels(&link("ch1", "chart", "bad.xml"))),
            ("bad.xml", "<c:chartSpace><broken"),
        ],
    );
    let mut wb2 = open(&malformed_bytes, &ctl).unwrap();
    let cat2 = wb2.catalog().unwrap();
    let report2 = wb2.check_privacy(&cat2, &fields).unwrap();
    let bad_part = wb2.lookup("bad.xml").unwrap();
    assert_ne!(
        report2.objects.parts[bad_part - 1].state,
        PartState::Checked
    );
    assert_eq!(
        report2.objects.parts[bad_part - 1].state,
        PartState::Review(ObjectKind::Chart)
    );
    let assess2 = Assessment::evaluate(&report2, Ok(None));
    assert_eq!(assess2.runtime_exit(), 4);
    let _ = (Code::InvalidXml, SafeReport::failed);
}
