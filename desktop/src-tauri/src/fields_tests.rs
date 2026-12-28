use super::*;
use std::path::Path;

#[test]
fn quality_has_no_examples_and_sample_is_single_column_and_bounded() {
    let input = SelectedInput::open(
        Path::new("../../fixtures/synthetic/m0-02-source.xlsx"),
        Role::Source,
        &ScanControl::default(),
    )
    .unwrap();
    let range = Area {
        sheet: 1,
        header: 1,
        data: "A2:C5".into(),
    };
    let field = Choice {
        column: 2,
        semantic: Semantic::Identifier,
    };
    let quality = review(&input, &range, &[field]).unwrap();
    assert_eq!(quality.len(), 1);
    let col = &quality[0];
    assert_eq!(col.column, 2);
    assert_eq!((col.blank, col.distinct, col.duplicates), (0, 2, 2));
    assert!(!serde_json::to_string(&quality).unwrap().contains("S001"));
    assert!(review(&input, &range, &[]).is_err());
    assert!(review(&input, &range, &[field, field]).is_err());
    let values = examples(&input, &range, 2).unwrap();
    assert_eq!(values.len(), 3);
    assert_eq!(values[0], "S001");
    assert_eq!(
        examples(&input, &range, 4).err(),
        Some(Code::InvalidSelection)
    );
    let one = Area {
        data: "B2:B2".into(),
        ..range
    };
    assert_eq!(examples(&input, &one, 2).unwrap(), ["S001"]);
    assert_eq!(
        examples(&input, &one, 1).err(),
        Some(Code::InvalidSelection)
    );
    assert_eq!(bounded("字".repeat(41).as_str()), "字".repeat(40) + "…");
}
