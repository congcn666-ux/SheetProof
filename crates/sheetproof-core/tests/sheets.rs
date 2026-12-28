mod common;
use common::*;
use sheetproof_core::{
    engine::{Code, ScanControl},
    spreadsheet::SheetState,
};

#[test]
fn order_is_independent_from_sheet_and_part_numbers() {
    let decl = r#"<sheet name="A" sheetId="21" r:id="z" state="veryHidden"/>
        <sheet name="B" sheetId="7" r:id="b" state="hidden"/>
        <sheet name="C" sheetId="5" r:id="c"/>"#;
    let edges = link("z", "worksheet", "../z.xml") + &link("b", "worksheet", "../b.xml");
    let xml = format!(r#"<worksheet xmlns="{MAIN}"><sheetData/></worksheet>"#);
    let data = sheets(
        decl,
        &edges,
        &[("b.xml", &xml), ("other.xml", &xml), ("z.xml", &xml)],
    );
    let control = ScanControl::default();
    let mut wb = open(&data, &control).unwrap();
    let catalog = wb.catalog().unwrap();
    let map = wb.sheet_map(&catalog).unwrap();
    let sheet = &map.sheets[0];
    assert_eq!((sheet.order, sheet.sheet_id, sheet.part), (1, 21, Some(7)));
    assert_eq!(
        (sheet.name.as_str(), sheet.relationship_id.as_str()),
        ("A", "z")
    );
    assert_eq!(sheet.state, SheetState::VeryHidden);
    assert_eq!(map.sheets[1].part, Some(5));
    assert_eq!(map.sheets[1].state, SheetState::Hidden);
    assert_eq!(map.sheets[2].state, SheetState::Visible);
    assert!(map.sheets[2].part.is_none());
    assert_eq!(map.unbound, [6]);
}

#[test]
fn real_excel_hidden_source() {
    let c = ScanControl::default();
    let mut wb = open(
        include_bytes!("../../../fixtures/synthetic/m0-03-pivot-hidden.xlsx"),
        &c,
    )
    .unwrap();
    let catalog = wb.catalog().unwrap();
    let map = wb.sheet_map(&catalog).unwrap();
    assert_eq!(map.sheets.len(), 2);
    assert_eq!(map.sheets[0].state, SheetState::Hidden);
    assert_eq!(map.sheets[1].state, SheetState::Visible);
    assert!(map.sheets.iter().all(|s| s.part.is_some()));
    assert!(map.unbound.is_empty());
}

#[test]
fn duplicate_or_invalid_sheet_bindings_are_not_guessed() {
    let first = r#"<sheet name="A" sheetId="1" r:id="a"/>"#;
    for bad in [
        r#"<sheet name="B" sheetId="1" r:id="b"/>"#,
        r#"<sheet name="B" sheetId="2" r:id="a"/>"#,
        r#"<sheet name="B" sheetId="3" state="invisible" r:id="b"/>"#,
    ] {
        let data = sheets(&format!("{first}{bad}"), "", &[]);
        let c = ScanControl::default();
        let mut wb = open(&data, &c).unwrap();
        let catalog = wb.catalog().unwrap();
        assert_eq!(
            wb.sheet_map(&catalog).err().unwrap().code,
            Code::InvalidSheet
        );
    }
}
