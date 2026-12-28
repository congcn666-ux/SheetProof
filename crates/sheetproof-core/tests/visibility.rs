mod common;
use common::*;
use sheetproof_core::{
    engine::{Code, ScanControl},
    spreadsheet::{SheetState, WorksheetEvent},
};

#[test]
fn four_physical_cells_keep_all_hidden_reasons_once() {
    let declarations = r#"<sheet name="A" sheetId="3" r:id="a"/><sheet name="B" sheetId="2" r:id="b" state="hidden"/><sheet name="C" sheetId="1" r:id="c" state="veryHidden"/>"#;
    let edges = link("a", "worksheet", "../a.xml")
        + &link("b", "worksheet", "../b.xml")
        + &link("c", "worksheet", "../c.xml");
    let cell = r#"<c r="A1" t="inlineStr"><is><t>S001</t></is></c>"#;
    let one = format!(
        r#"<worksheet xmlns="{MAIN}"><sheetData><row r="1">{cell}</row></sheetData></worksheet>"#
    );
    let two = format!(
        r#"<worksheet xmlns="{MAIN}"><cols>
    <col min="2" max="4" hidden="1"/><col min="3" max="6" hidden="true"/>
    </cols><sheetData><row r="1">{cell}</row><row r="9" hidden="1">{}</row></sheetData></worksheet>"#,
        cell.replace("A1", "C9")
    );
    let data = sheets(
        declarations,
        &edges,
        &[("a.xml", &two), ("c.xml", &one), ("b.xml", &one)],
    );
    let c = ScanControl::default();
    let mut wb = open(&data, &c).unwrap();
    let catalog = wb.catalog().unwrap();
    let map = wb.sheet_map(&catalog).unwrap();
    let mut positions = Vec::new();
    let mut values = Vec::new();
    for s in &map.sheets {
        let layout = wb
            .walk_sheet(s.part.unwrap(), |event| {
                match event {
                    WorksheetEvent::CellStart(pos, _) => positions.push((
                        s.state,
                        pos.row,
                        pos.column,
                        pos.row_hidden,
                        pos.column_hidden,
                    )),
                    WorksheetEvent::Content(sheetproof_core::package::xml::Node::Text(value)) => {
                        values.push(value.to_owned())
                    }
                    _ => {}
                }
                Ok(())
            })
            .unwrap();
        if s.order == 1 {
            assert!(layout.column_hidden(2) && layout.column_hidden(6));
            assert!(!layout.column_hidden(7));
            assert_eq!(layout.hidden_rows, 1);
        }
    }
    assert_eq!(values, ["S001"; 4]);
    assert_eq!(
        positions,
        [
            (SheetState::Visible, 1, 1, false, false),
            (SheetState::Visible, 9, 3, true, true),
            (SheetState::Hidden, 1, 1, false, false),
            (SheetState::VeryHidden, 1, 1, false, false)
        ]
    );
}

#[test]
fn invalid_hidden_range_or_flag_stops_layout() {
    for part in [
        r#"<cols><col min="4" max="2" hidden="1"/></cols><sheetData/>"#,
        r#"<sheetData><row hidden="maybe"/></sheetData>"#,
        r#"<cols><col min="1" max="16385"/></cols><sheetData/>"#,
    ] {
        let xml = format!(r#"<worksheet xmlns="{MAIN}">{part}</worksheet>"#);
        let data = sheets("", "", &[("tab.xml", &xml)]);
        let control = ScanControl::default();
        let mut wb = open(&data, &control).unwrap();
        assert_eq!(
            wb.walk_sheet(5, |_| Ok(())).err().unwrap().code,
            Code::InvalidSheet
        );
    }
}
