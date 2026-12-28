mod common;
use common::*;
use sheetproof_core::engine::{Code, ScanControl};

fn inspect(content: &str, relationships: &str, xml: &str) -> Result<(), Code> {
    let bytes = zip(&[
        ("[Content_Types].xml", content),
        ("_rels/.rels", relationships),
        ("custom/book.xml", xml),
    ]);
    let control = ScanControl::default();
    let wb = open(&bytes, &control)?;
    assert_eq!(wb.workbook_id(), 3);
    assert_eq!(wb.content_type(3), Some(BOOK));
    Ok(())
}

#[test]
fn override_and_default_follow_nonstandard_target() {
    assert_eq!(inspect(&types(&main_type()), &root(), &book()), Ok(()));
    assert_eq!(
        inspect(
            &types("").replace("application/xml", BOOK),
            &root().replace("/custom/", "custom/"),
            &book()
        ),
        Ok(())
    );
    let control = ScanControl::default();
    let wb = open(
        include_bytes!("../../../fixtures/synthetic/m0-02-published.xlsx"),
        &control,
    )
    .unwrap();
    assert_eq!(wb.content_type(wb.workbook_id()), Some(BOOK));
}

#[test]
fn conflicting_or_missing_main() {
    let good = types(&main_type());
    let dup = types(&main_type().repeat(2));
    assert_eq!(
        inspect(&dup, &root(), &book()),
        Err(Code::InvalidContentTypes)
    );
    assert_eq!(
        inspect(&types(""), &root(), &book()),
        Err(Code::WorkbookType)
    );
    assert_eq!(
        inspect(&good, &rels(""), &book()),
        Err(Code::MissingWorkbook)
    );
    assert_eq!(
        inspect(&good, &root().replace("book.xml", "absent.xml"), &book()),
        Err(Code::MissingWorkbook)
    );
    assert_eq!(
        inspect(
            &good,
            &root().replace("Target=", r#"TargetMode="External" Target="#),
            &book()
        ),
        Err(Code::InvalidRelationship)
    );
    assert_eq!(
        inspect(&good, &root(), &book().replace("workbook", "worksheet")),
        Err(Code::WorkbookType)
    );
    let bytes = zip(&[("[Content_Types].xml", &good)]);
    assert_eq!(
        open(&bytes, &ScanControl::default()).err(),
        Some(Code::MissingRoot)
    );
    let bytes = zip(&[("_rels/.rels", &root())]);
    assert_eq!(
        open(&bytes, &ScanControl::default()).err(),
        Some(Code::InvalidContentTypes)
    );
}

#[test]
fn strict_and_macro_are_explicit() {
    let good = types(&main_type());
    assert_eq!(
        inspect(
            &good,
            &root(),
            &book().replace(MAIN, "http://purl.oclc.org/ooxml/spreadsheetml/main")
        ),
        Err(Code::StrictWorkbook)
    );
    assert_eq!(
        inspect(
            &good,
            &root().replace(
                OFFICE,
                "http://purl.oclc.org/ooxml/officeDocument/relationships"
            ),
            &book()
        ),
        Err(Code::StrictWorkbook)
    );
    assert_eq!(
        inspect(
            &good.replace(BOOK, "application/vnd.ms-excel.sheet.macroEnabled.main+xml"),
            &root(),
            &book()
        ),
        Err(Code::MacroWorkbook)
    );
}
