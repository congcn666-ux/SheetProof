mod common;
use common::*;
use sheetproof_core::{
    engine::{Code, ScanControl},
    spreadsheet::{column_letter, Confidence},
};

fn sample() -> Vec<u8> {
    let mut rows = String::from(
        r#"
      <row r="1"><c t="str"><v>MARKER</v></c></row>
      <row r="2"><c/></row><row r="3"/>
      <row r="4"><c t="str"><v>学院</v></c><c t="str"><v>编号</v></c><c t="str"><v>编号</v></c><c t="str"><v>金额</v></c></row>"#,
    );
    for i in 5..=34 {
        rows.push_str(&format!(r#"<row r="{i}"><c t="str"><v>A</v></c><c><v>1</v></c><c><v>2</v></c><c><v>3</v></c></row>"#));
    }
    rows.push_str(r#"<row r="90"><c r="AA90" t="str"><v>手动</v></c></row>"#);
    let xml = format!(
        r#"<worksheet xmlns="{MAIN}"><cols><col min="3" max="3" hidden="1"/></cols><sheetData>{rows}</sheetData></worksheet>"#
    );
    sheets("", "", &[("tab.xml", &xml)])
}

#[test]
fn ranked_candidates_and_manual_row() {
    let bytes = sample();
    let c = ScanControl::default();
    let mut wb = open(&bytes, &c).unwrap();
    let catalog = wb.catalog().unwrap();
    let strings = wb.string_table(&catalog).unwrap();
    let probe = wb.probe_headers(5, &strings, None).unwrap();
    assert_eq!(probe.sampled, 30);
    assert_eq!(probe.candidates.len(), 30);
    assert!(probe.candidates.iter().all(|row| row.row <= 32));
    let candidate = &probe.candidates[0];
    assert_eq!(candidate.row, 4);
    assert_eq!(candidate.confidence, Confidence::Review);
    assert!(candidate.columns[1].duplicate && candidate.columns[2].duplicate);
    assert_eq!(candidate.columns[1].letter, "B");
    assert_eq!(candidate.columns[2].letter, "C");
    assert!(candidate.columns[2].hidden);
    assert!(candidate.columns.iter().all(|col| col.title.is_none()));
    let manual = wb.probe_headers(5, &strings, Some(90)).unwrap();
    assert_eq!(
        manual.candidates[0].columns[0].title.as_deref(),
        Some("手动")
    );
    assert_eq!(manual.candidates[0].columns[0].letter, "AA");
    assert_eq!(
        wb.probe_headers(5, &strings, Some(2)).err().unwrap().code,
        Code::InvalidHeader
    );
    assert_eq!(column_letter(16384).as_deref(), Some("XFD"));
    assert_eq!(column_letter(0), None);
}

#[test]
fn real_header_is_first() {
    let c = ScanControl::default();
    let mut wb = open(
        include_bytes!("../../../fixtures/synthetic/m0-02-source.xlsx"),
        &c,
    )
    .unwrap();
    let catalog = wb.catalog().unwrap();
    let map = wb.sheet_map(&catalog).unwrap();
    let strings = wb.string_table(&catalog).unwrap();
    let probe = wb
        .probe_headers(map.sheets[0].part.unwrap(), &strings, None)
        .unwrap();
    let first = &probe.candidates[0];
    assert_eq!(
        (first.row, first.columns.len(), first.confidence),
        (1, 3, Confidence::Likely)
    );
}

#[test]
fn tied_rows_remain_review_only() {
    let row = r#"<row><c t="str"><v>A</v></c><c t="str"><v>B</v></c></row>"#;
    let xml = format!(
        r#"<worksheet xmlns="{MAIN}"><sheetData>{}</sheetData></worksheet>"#,
        row.repeat(5)
    );
    let data = sheets("", "", &[("t.xml", &xml)]);
    let c = ScanControl::default();
    let mut wb = open(&data, &c).unwrap();
    let catalog = wb.catalog().unwrap();
    let strings = wb.string_table(&catalog).unwrap();
    let probe = wb.probe_headers(5, &strings, None).unwrap();
    for (i, row) in probe.candidates[..2].iter().enumerate() {
        assert_eq!(row.row, i as u32 + 1);
        assert_eq!(row.confidence, Confidence::Review);
    }
}
