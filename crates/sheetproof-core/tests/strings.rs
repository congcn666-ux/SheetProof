mod common;
use common::*;
use sheetproof_core::{
    engine::{Budget, Code, ScanControl},
    spreadsheet::{CellPosition, InlineText, WorksheetEvent},
};

const RUNS: &str =
    r#"<r><rPr><b/></rPr><t>S0</t></r><r><t>0&#49;</t></r><rPh sb="0" eb="2"><t>note</t></rPh>"#;

fn sample(linked: bool) -> Vec<u8> {
    let xml = format!(
        r#"<sst xmlns="{MAIN}" count="3" uniqueCount="4"><si>{RUNS}</si><si/><si><t xml:space="preserve"> a&amp;b </t></si><si><t>unused</t></si></sst>"#
    );
    let tab = format!(
        r#"<worksheet xmlns="{MAIN}"><sheetData><row r="1"><c r="A1" t="inlineStr"><is>{RUNS}</is></c></row></sheetData></worksheet>"#
    );
    let mut edges = link("s", "worksheet", "../sheet.xml");
    if linked {
        edges.push_str(&link("k", "sharedStrings", "../texts.xml"));
    }
    sheets(
        r#"<sheet name="A" r:id="s" sheetId="1"/>"#,
        &edges,
        &[("texts.xml", &xml), ("sheet.xml", &tab)],
    )
}

fn pos() -> CellPosition {
    CellPosition {
        row: 7,
        column: 2,
        row_hidden: false,
        column_hidden: false,
    }
}

#[test]
fn rich_runs_phonetics_empty_and_index_error() {
    let data = sample(true);
    let control = ScanControl::default();
    let mut wb = open(&data, &control).unwrap();
    let catalog = wb.catalog().unwrap();
    let table = wb.string_table(&catalog).unwrap();
    assert_eq!(table.part(), Some(5));
    assert_eq!(table.values().len(), 4);
    for (index, expected) in [("0", "S001"), ("1", ""), ("2", " a&b "), ("3", "unused")] {
        assert_eq!(table.resolve(index, 6, pos()).unwrap().text, expected);
    }
    assert_eq!(table.values()[0].phonetic, "note");
    for (index, code) in [
        ("4", Code::StringOutOfRange),
        ("MARKER", Code::InvalidStringIndex),
        ("-1", Code::InvalidStringIndex),
    ] {
        let error = table.resolve(index, 6, pos()).err().unwrap();
        assert_eq!(
            (error.part, error.row, error.column, error.code),
            (6, 7, 2, code)
        );
        assert!(!format!("{error:?}").contains("MARKER"));
    }
    let mut inline = InlineText::new(control.budget().text_bytes);
    wb.walk_sheet(6, |e| {
        if let WorksheetEvent::Content(node) = e {
            inline.push(node)?;
        }
        Ok(())
    })
    .unwrap();
    let value = inline.finish().unwrap();
    assert_eq!(value.text, "S001");
    assert_eq!(value.phonetic, "note");
}

#[test]
fn missing_link_never_borrows_orphan() {
    let data = sample(false);
    let control = ScanControl::default();
    let mut wb = open(&data, &control).unwrap();
    let catalog = wb.catalog().unwrap();
    let table = wb.string_table(&catalog).unwrap();
    assert_eq!(table.part(), None);
    assert_eq!(
        table.resolve("0", 6, pos()).err().unwrap().code,
        Code::MissingStrings
    );
    let mut count = 0;
    wb.walk_strings(5, |i, _| {
        assert_eq!(i, count);
        count += 1;
        Ok(())
    })
    .unwrap();
    assert_eq!(count, 4);
}

#[test]
fn empty_items_consume_index_budget_and_runs_share_text_limit() {
    let xml = format!(r#"<sst xmlns="{MAIN}">{}</sst>"#, "<si/>".repeat(500));
    let data = sheets(
        "",
        &link("s", "sharedStrings", "../s.xml"),
        &[("s.xml", &xml)],
    );
    let c = ScanControl::new(Budget {
        index_bytes: 8192,
        ..Budget::default()
    });
    let mut wb = open(&data, &c).unwrap();
    let catalog = wb.catalog().unwrap();
    assert_eq!(
        wb.string_table(&catalog).err().unwrap().code,
        Code::IndexBudget
    );
    let text = "x".repeat(120);
    let xml =
        format!(r#"<sst xmlns="{MAIN}"><si><r><t>{text}</t></r><r><t>{text}</t></r></si></sst>"#);
    let data = sheets("", "", &[("s.xml", &xml)]);
    let c = ScanControl::new(Budget {
        text_bytes: 200,
        ..Budget::default()
    });
    let mut wb = open(&data, &c).unwrap();
    assert_eq!(
        wb.walk_strings(5, |_, _| Ok(())).err().unwrap().code,
        Code::TextLimit
    );
}

#[test]
fn real_excel_string_order() {
    let c = ScanControl::default();
    let mut wb = open(
        include_bytes!("../../../fixtures/synthetic/m0-02-source.xlsx"),
        &c,
    )
    .unwrap();
    let catalog = wb.catalog().unwrap();
    let table = wb.string_table(&catalog).unwrap();
    assert_eq!(table.values().len(), 7);
    assert_eq!(table.values()[4].text, "S001");
    assert_eq!(table.values()[6].text, "乙院");
}
