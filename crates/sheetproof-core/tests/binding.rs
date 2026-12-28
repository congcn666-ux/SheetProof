mod common;
use common::*;
use sheetproof_core::{
    engine::{Code, ScanControl},
    spreadsheet::{Binding, CellRange, Selection},
};

fn data(header: &str, merge: &str) -> Vec<u8> {
    let sheet = format!(
        r#"<worksheet xmlns="{MAIN}"><cols><col min="3" max="3" hidden="true"/></cols>
    <sheetData>
    <row r="4">{header}</row>
    <row r="5" hidden="1"><c t="str"><v>A</v></c><c t="str"><v>X</v></c><c t="str"><v>Y</v></c></row>
    <row r="7" hidden="1"/>
    <row r="8"><c r="C8"><v>0</v></c></row>
    </sheetData>{merge}</worksheet>"#
    );
    sheets(
        r#"<sheet name="A" sheetId="17" r:id="s"/>"#,
        &link("s", "worksheet", "../tab.xml"),
        &[("tab.xml", &sheet)],
    )
}

const HEADER: &str =
    r#"<c t="str"><v>学院</v></c><c t="str"><v>编号</v></c><c t="str"><v>编号</v></c>"#;

fn selection() -> Selection {
    Selection {
        sheet_order: 1,
        header_row: 4,
        data: CellRange::parse("A5:C8").unwrap(),
        columns: vec![3],
    }
}

fn bind(bytes: &[u8], s: Selection) -> Result<Binding, Code> {
    let c = ScanControl::default();
    let mut wb = open(bytes, &c).unwrap();
    let catalog = wb.catalog().unwrap();
    wb.bind_range(&catalog, s).map_err(|err| err.code)
}

#[cfg(windows)]
#[test]
fn desktop_selection_rechecks_file_and_discards_cancelled_preview() {
    use sheetproof_core::{engine::Role, package::SelectedInput};
    let dir = tempfile::tempdir_in(".").unwrap();
    let path = dir.path().join("synthetic.xlsx");
    std::fs::write(&path, data(HEADER, "")).unwrap();
    let ctl = ScanControl::default();
    let input = SelectedInput::open(&path, Role::Source, &ctl).unwrap();
    let result = input
        .with_workbook(Role::Source, &ctl, |book, catalog| {
            book.bind_range(catalog, selection())
        })
        .unwrap();
    assert_eq!(result.selected()[0].column, 3);
    assert!(result.selected()[0].hidden);
    let empty = input.with_workbook(Role::Source, &ctl, |book, catalog| {
        let mut area = selection();
        area.data = CellRange::parse("B6:C7").unwrap();
        book.bind_range(catalog, area)
    });
    assert_eq!(empty.err().unwrap().code, Code::EmptySelection);
    let cancelled = input.with_workbook(Role::Source, &ctl, |book, catalog| {
        let bound = book.rebind(catalog, &result)?;
        ctl.cancellation().cancel();
        Ok(bound)
    });
    assert_eq!(cancelled.err().unwrap().code, Code::Cancelled);
}

#[test]
fn second_duplicate_reopens_and_empty_hidden_counts_include_last_row() {
    let bytes = data(HEADER, "");
    let binding = bind(&bytes, selection()).unwrap();
    assert_eq!(binding.selected()[0].column, 3);
    assert_eq!(binding.selected()[0].title, "编号");
    assert!(binding.selected()[0].hidden);
    assert_eq!(binding.selected()[0].nonempty, 2);
    assert_eq!((binding.hidden_rows, binding.empty_rows), (2, 2));
    let c = ScanControl::default();
    let mut wb = open(&bytes, &c).unwrap();
    let catalog = wb.catalog().unwrap();
    let reopened = wb.rebind(&catalog, &binding).unwrap();
    assert_eq!(reopened.selected()[0].column, 3);
    // 插列后 C 的标题仍为“编号”，但原 C 已移到 D，旧绑定必须失效。
    let changed = data(&format!("<c/>{HEADER}"), "");
    let mut wb = open(&changed, &c).unwrap();
    let catalog = wb.catalog().unwrap();
    assert_eq!(
        wb.rebind(&catalog, &binding).err().unwrap().code,
        Code::BindingChanged
    );
}

#[test]
fn reject_duplicate_selection_empty_or_key_merge() {
    let bytes = data(HEADER, "");
    let mut s = selection();
    s.columns = vec![3, 3];
    assert_eq!(bind(&bytes, s).err(), Some(Code::InvalidSelection));
    let mut s = selection();
    s.data = CellRange::parse("A6:C7").unwrap();
    assert_eq!(bind(&bytes, s).err(), Some(Code::EmptySelection));
    for area in ["B4:C4", "C7:D7"] {
        let bytes = data(
            HEADER,
            &format!(r#"<mergeCells><mergeCell ref="{area}"/></mergeCells>"#),
        );
        assert_eq!(bind(&bytes, selection()).err(), Some(Code::InvalidMerge));
    }
    let bytes = data(
        HEADER,
        r#"<mergeCells><mergeCell ref="E4:F8"/></mergeCells>"#,
    );
    assert!(bind(&bytes, selection()).is_ok());
}
