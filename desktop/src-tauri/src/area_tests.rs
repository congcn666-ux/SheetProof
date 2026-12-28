use super::*;
use std::path::Path;

fn query(sheet: Option<u32>, header: Option<u32>, data: Option<&str>) -> Query {
    Query {
        sheet,
        header,
        data: data.map(str::to_owned),
    }
}

#[test]
fn candidates_hide_values_until_a_header_is_requested() {
    let role = Role::Source;
    let input = SelectedInput::open(
        Path::new("../../fixtures/synthetic/m0-02-source.xlsx"),
        role,
        &ScanControl::default(),
    )
    .unwrap();
    let sheets = inspect(&input, role, query(None, None, None)).unwrap();
    assert!(!sheets.sheets.is_empty());
    assert!(sheets.candidates.is_empty());
    let auto = inspect(&input, role, query(Some(1), None, None)).unwrap();
    assert!(!auto.candidates.is_empty());
    assert!(auto.columns.is_empty());
    assert!(!serde_json::to_string(&auto).unwrap().contains("学号"));
    let header = inspect(&input, role, query(Some(1), Some(1), None)).unwrap();
    assert!(header.columns.iter().any(|c| c.title == "学号"));
    assert!(header.columns.iter().all(|c| c.empty.is_none()));
    let a = inspect(&input, role, query(Some(1), Some(1), Some("B2:B3"))).unwrap();
    assert_eq!(a.columns.len(), 1);
    assert_eq!(a.columns[0].letter, "B");
    assert_eq!(a.columns[0].empty, Some(0));
    for (request, code) in [
        (
            query(Some(1), Some(1), Some("B1:B3")),
            Code::InvalidSelection,
        ),
        (
            query(Some(1), Some(1), Some("B800:B810")),
            Code::EmptySelection,
        ),
        (query(None, Some(1), None), Code::InvalidSelection),
        (query(Some(999), None, None), Code::InvalidSheet),
        (query(Some(1), Some(0), None), Code::InvalidHeader),
        (query(Some(1), None, Some("B2:B3")), Code::InvalidSelection),
    ] {
        assert_eq!(inspect(&input, role, request).err(), Some(code));
    }
}
