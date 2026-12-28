mod common;
use common::*;
use sheetproof_core::{
    engine::{Code, ScanControl},
    spreadsheet::{CacheState, FormulaKind, Storage},
};

fn sample(cells: &str) -> Vec<u8> {
    let xml = format!(
        r#"<worksheet xmlns="{MAIN}"><sheetData><row>{cells}</row></sheetData></worksheet>"#
    );
    sheets("", "", &[("tab.xml", &xml)])
}

#[test]
fn formula_cache_is_not_recalculated() {
    let bytes = sample(
        r#"
    <c><f>1+1</f><v>42</v></c>
    <c><f>1+1</f></c>
    <c t="e"><f>1/0</f><v>#DIV/0!</v></c>
    <c t="str"><f>"a"&amp;"b"</f><v/></c>
    <c><f t="shared" si="7"/><v>5</v></c>
    <c><f t="array" ref="F1:F1">SUM(A1)</f><v>42</v></c>"#,
    );
    let c = ScanControl::default();
    let mut wb = open(&bytes, &c).unwrap();
    let catalog = wb.catalog().unwrap();
    let strings = wb.string_table(&catalog).unwrap();
    let mut states = vec![];
    wb.read_cells(5, &strings, |cell| {
        let f = cell.formula.as_ref().unwrap();
        states.push(cell.cache_state().unwrap());
        match cell.position.column {
            1 => {
                assert_eq!(f.text, "1+1");
                assert_eq!(cell.value(), Some("42"));
            }
            2 => assert_eq!(cell.value(), None),
            3 => assert_eq!(cell.storage, Storage::Error),
            4 => assert_eq!(f.text, r#""a"&"b""#),
            5 => assert_eq!(
                (f.kind, cell.issue),
                (FormulaKind::Shared, Some(Code::UnsupportedFormula))
            ),
            6 => assert_eq!(
                (f.kind, cell.issue),
                (FormulaKind::Array, Some(Code::UnsupportedFormula))
            ),
            _ => unreachable!(),
        }
        Ok(())
    })
    .unwrap();
    use CacheState::*;
    assert_eq!(states, [Value, Missing, Error, Empty, Value, Value]);
}

#[test]
fn long_number_boolean_and_constant_error() {
    let bytes = sample(
        r#"<c s="3"><v>12345678901234567890</v></c><c t="b"><v>0</v></c><c t="b"><v>bad</v></c><c t="e"><v>#N/A</v></c>"#,
    );
    let c = ScanControl::default();
    let mut wb = open(&bytes, &c).unwrap();
    let catalog = wb.catalog().unwrap();
    let strings = wb.string_table(&catalog).unwrap();
    wb.read_cells(5, &strings, |cell| {
        assert_eq!(cell.cache_state(), None);
        match cell.position.column {
            1 => {
                assert_eq!(cell.style, Some(3));
                assert_eq!(cell.value(), Some("12345678901234567890"));
            }
            2 => assert_eq!(cell.boolean(), Some(false)),
            3 => assert_eq!(cell.issue, Some(Code::InvalidCell)),
            4 => assert_eq!((cell.storage, cell.value()), (Storage::Error, Some("#N/A"))),
            _ => unreachable!(),
        }
        Ok(())
    })
    .unwrap();
}
