mod common;
use common::*;
use sheetproof_core::{
    engine::{Code, ScanControl},
    spreadsheet::Storage,
};

fn fixture(rows: &str, tail: &str) -> Vec<u8> {
    let xml = format!(
        r#"<worksheet xmlns="{MAIN}"><dimension ref="A1:XFD1048576"/><sheetData>{rows}</sheetData>{tail}</worksheet>"#
    );
    let sst = format!(r#"<sst xmlns="{MAIN}"><si><t>S001</t></si><si><t>unused</t></si></sst>"#);
    let edges = link("a", "worksheet", "../tab.xml") + &link("t", "sharedStrings", "../sst.xml");
    sheets(
        r#"<sheet name="test" r:id="a" sheetId="17"/>"#,
        &edges,
        &[("tab.xml", &xml), ("sst.xml", &sst)],
    )
}

#[test]
fn sparse_actual_bounds_and_merged_anchor() {
    let data = fixture(
        r#"<row r="4"><c r="B4"/><c r="E4"><v>0</v></c><c><v>001.2300</v></c></row>
    <row r="90" hidden="true"><c r="B90" t="inlineStr"><is><t> title </t></is></c></row>"#,
        r#"<mergeCells><mergeCell ref="B90:E90"/></mergeCells>"#,
    );
    let c = ScanControl::default();
    let mut wb = open(&data, &c).unwrap();
    let catalog = wb.catalog().unwrap();
    let table = wb.string_table(&catalog).unwrap();
    let mut cells = vec![];
    let summary = wb
        .read_cells(5, &table, |cell| {
            let p = cell.position;
            cells.push((
                p.row,
                p.column,
                p.row_hidden,
                cell.value().map(str::to_owned),
            ));
            Ok(())
        })
        .unwrap();
    assert_eq!(
        cells,
        [
            (4, 2, false, None),
            (4, 5, false, Some("0".into())),
            (4, 6, false, Some("001.2300".into())),
            (90, 2, true, Some(" title ".into()))
        ]
    );
    let bounds = summary.bounds.unwrap();
    assert_eq!(
        (
            bounds.first_row,
            bounds.last_row,
            bounds.first_col,
            bounds.last_col
        ),
        (4, 90, 2, 6)
    );
    assert_eq!(summary.merges.len(), 1);
    assert_eq!(summary.merges[0].last_col, 5);
    assert_eq!(summary.cell_count, 4);
}

#[test]
fn shared_and_inline_keep_storage_and_bad_index() {
    let data = fixture(
        r#"<row><c t="s"><v>0</v></c><c t="s"><v>0</v></c><c t="inlineStr"><is><r><t>S0</t></r><r><t>01</t></r></is></c><c t="s"><v>8</v></c></row>"#,
        "",
    );
    let c = ScanControl::default();
    let mut wb = open(&data, &c).unwrap();
    let catalog = wb.catalog().unwrap();
    let table = wb.string_table(&catalog).unwrap();
    let mut storage = vec![];
    wb.read_cells(5, &table, |cell| {
        storage.push(cell.storage);
        if cell.position.column <= 3 {
            assert_eq!(cell.value(), Some("S001"));
        } else {
            assert!(cell.value().is_none());
            assert_eq!(cell.issue, Some(Code::StringOutOfRange));
        }
        Ok(())
    })
    .unwrap();
    assert_eq!(
        storage,
        [
            Storage::Shared,
            Storage::Shared,
            Storage::Inline,
            Storage::Shared
        ]
    );
    assert_eq!(table.values()[1].text, "unused");
}

#[test]
fn conflict_identifies_physical_cell() {
    let data = fixture(r#"<row r="12"><c r="D12"/><c r="D12"/></row>"#, "");
    let c = ScanControl::default();
    let mut wb = open(&data, &c).unwrap();
    let catalog = wb.catalog().unwrap();
    let table = wb.string_table(&catalog).unwrap();
    let err = wb.read_cells(5, &table, |_| Ok(())).err().unwrap();
    assert_eq!(
        (err.part, err.coordinate, err.code),
        (5, Some((12, 4)), Code::CoordinateConflict)
    );
}

#[test]
fn real_detail_counts_and_last_physical_cell() {
    let c = ScanControl::default();
    let mut wb = open(
        include_bytes!("../../../fixtures/synthetic/m0-02-source.xlsx"),
        &c,
    )
    .unwrap();
    let catalog = wb.catalog().unwrap();
    let map = wb.sheet_map(&catalog).unwrap();
    let table = wb.string_table(&catalog).unwrap();
    let mut ids = Vec::new();
    let mut amounts = Vec::new();
    let summary = wb
        .read_cells(map.sheets[0].part.unwrap(), &table, |cell| {
            if cell.position.row > 1 {
                match cell.position.column {
                    2 => ids.push(cell.value().unwrap().to_owned()),
                    3 => amounts.push(cell.raw.unwrap()),
                    _ => {}
                }
            }
            Ok(())
        })
        .unwrap();
    assert_eq!((summary.cell_count, summary.cell_issues), (15, 0));
    assert_eq!(ids, ["S001", "S001", "S002", "S002"]);
    assert_eq!(amounts, ["0.1", "0.2", "100", "50"]);
}

#[test]
fn last_possible_coordinate_and_invalid_merge() {
    use sheetproof_core::spreadsheet::CellRange;
    assert_eq!(CellRange::parse("XFD1048576").unwrap().first_col, 16384);
    for invalid in ["XFE1", "A1048577", "A1:Z0", "D2:C3", "A1:C2:D3", "A1:"] {
        assert!(CellRange::parse(invalid).is_none());
    }
    let data = fixture("", r#"<mergeCells><mergeCell ref="Z9:A1"/></mergeCells>"#);
    let c = ScanControl::default();
    let mut wb = open(&data, &c).unwrap();
    let catalog = wb.catalog().unwrap();
    let table = wb.string_table(&catalog).unwrap();
    assert_eq!(
        wb.read_cells(5, &table, |_| Ok(())).err().unwrap().code,
        Code::InvalidMerge
    );
}
