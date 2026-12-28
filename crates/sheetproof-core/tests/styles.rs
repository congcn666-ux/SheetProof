mod common;
use common::*;
use sheetproof_core::{
    engine::{Code, ScanControl},
    spreadsheet::{DateSystem, Scalar},
};

fn sample(styles: &str) -> Vec<u8> {
    let workbook = format!(r#"<workbook xmlns="{MAIN}"><workbookPr date1904="true"/></workbook>"#);
    let sheet = format!(
        r#"<worksheet xmlns="{MAIN}"><sheetData><row>
    <c s="1"><v>44567</v></c><c s="2"><v>44567.5</v></c><c s="3"><v>12345678901234567890</v></c>
    <c s="4"><v>1</v></c><c s="5"><v>2</v></c><c s="99"><v>3</v></c><c t="d"><v>2020-01-02</v></c>
    <c><v>not-a-number</v></c><c><v>-1.250E+02</v></c>
    </row></sheetData></worksheet>"#
    );
    zip(&[
        ("[Content_Types].xml", &types(&main_type())),
        ("_rels/.rels", &root()),
        ("custom/book.xml", &workbook),
        (
            "custom/_rels/book.xml.rels",
            &rels(&link("s", "styles", "../formats.xml")),
        ),
        ("formats.xml", styles),
        ("tab.xml", &sheet),
    ])
}

#[test]
fn classified_dates_are_never_numeric_identifiers() {
    let styles = format!(
        r#"<styleSheet xmlns="{MAIN}">
        <numFmts><numFmt numFmtId="164" formatCode="yyyy-mm-dd hh:mm"/>
        <numFmt numFmtId="165" formatCode="[Red]0.00&quot; days&quot;"/>
        <numFmt numFmtId="166" formatCode="[h]:mm"/></numFmts>
        <cellStyleXfs><xf numFmtId="0"/><xf numFmtId="27"/></cellStyleXfs>
        <cellXfs><xf numFmtId="0"/><xf numFmtId="14"/><xf numFmtId="164"/><xf numFmtId="165"/>
        <xf numFmtId="166"/><xf xfId="1" applyNumberFormat="0" numFmtId="0"/></cellXfs></styleSheet>"#
    );
    let data = sample(&styles);
    let c = ScanControl::default();
    let mut wb = open(&data, &c).unwrap();
    let catalog = wb.catalog().unwrap();
    let table = wb.string_table(&catalog).unwrap();
    let styles = wb.styles(&catalog).unwrap();
    let mut count = 0;
    wb.read_cells(6, &table, |cell| {
        count += 1;
        let v = cell.scalar(&styles);
        match cell.position.column {
            1 | 2 | 4 | 5 => assert!(matches!(v, Scalar::DateSerial(_, DateSystem::Excel1904))),
            3 => assert!(matches!(v, Scalar::Number("12345678901234567890"))),
            6 | 8 => assert!(matches!(v, Scalar::Uncertain)),
            7 => assert!(matches!(v, Scalar::IsoDate("2020-01-02"))),
            9 => assert!(matches!(v, Scalar::Number("-1.250E+02"))),
            _ => panic!(),
        }
        Ok(())
    })
    .unwrap();
    assert_eq!(count, 9);
}

#[test]
fn excel_style_order_and_duplicate_number_format() {
    let c = ScanControl::default();
    let mut wb = open(
        include_bytes!("../../../fixtures/synthetic/m0-02-source.xlsx"),
        &c,
    )
    .unwrap();
    let catalog = wb.catalog().unwrap();
    let styles = wb.styles(&catalog).unwrap();
    assert_eq!(styles.date_system, DateSystem::Excel1900);
    assert_eq!(styles.format_id(1), Some(49));
    assert_eq!(styles.format_id(2), Some(2));
    let duplicate = format!(
        r#"<styleSheet xmlns="{MAIN}"><numFmts><numFmt numFmtId="170" formatCode="0"/><numFmt numFmtId="170" formatCode="mm"/></numFmts></styleSheet>"#
    );
    let data = sample(&duplicate);
    let mut wb = open(&data, &c).unwrap();
    let catalog = wb.catalog().unwrap();
    assert_eq!(wb.styles(&catalog).err().unwrap().code, Code::InvalidStyles);
}
