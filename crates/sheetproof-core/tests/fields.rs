mod common;
use common::*;
use sheetproof_core::{
    engine::{Code, Role, ScanControl},
    package::Package,
    privacy::{FieldSpec, Placeholder, Semantic, SourceFields},
    spreadsheet::{CellRange, Selection},
};
use std::{io::Cursor, path::Path};
fn data(rows: &str) -> Vec<u8> {
    let xml = format!(
        r#"<worksheet xmlns="{MAIN}"><sheetData><row><c t="str"><v>编号</v></c><c t="str"><v>成员</v></c></row>{rows}</sheetData></worksheet>"#
    );
    sheets(
        r#"<sheet name="A" sheetId="17" r:id="s"/>"#,
        &link("s", "worksheet", "../tab.xml"),
        &[("tab.xml", &xml)],
    )
}
fn fields(rows: &str, role: Role, specs: &[FieldSpec]) -> Result<SourceFields, Code> {
    let c = ScanControl::default();
    let mut wb = Package::open(Cursor::new(data(rows)), Path::new("a.xlsx"), role, &c)
        .unwrap()
        .workbook()
        .unwrap();
    let cat = wb.catalog().unwrap();
    let b = wb
        .bind_range(
            &cat,
            Selection {
                sheet_order: 1,
                header_row: 1,
                data: CellRange::parse("A2:B10").unwrap(),
                columns: vec![1],
            },
        )
        .unwrap();
    wb.source_fields(&cat, &b, specs).map_err(|e| e.code)
}
fn id() -> FieldSpec {
    FieldSpec::new(1, Semantic::Identifier)
}
const ROWS: &str = r#"
<row hidden="1"><c><v>0</v></c></row>
<row><c t="str"><v>无</v></c></row>
<row><c t="str"><v>无</v></c></row>
<row><c t="e"><v>#N/A</v></c></row>
<row><c><v>123456789012345000</v></c></row>
<row><c><f>1+1</f></c></row>
<row><c t="str"><v>  </v></c></row>
<row r="10"><c><f>1+1</f><v>2</v></c></row>
<row><c t="str"><v>outside</v></c></row>"#;
#[test]
fn quality_includes_hidden_and_counts_missing_cells() {
    let result = fields(ROWS, Role::Source, &[id()]).unwrap();
    let f = &result.reviews()[0];
    assert_eq!((f.id, f.column, f.semantic), (1, 1, Semantic::Identifier));
    assert_eq!(
        (f.blank, f.errors, f.unreadable, f.precision_risk, f.cached),
        (2, 1, 1, 1, 1)
    );
    assert_eq!(
        (f.hidden_rows, f.distinct, f.duplicates, f.excluded),
        (1, 4, 1, 0)
    );
    assert_eq!(f.placeholders[&Placeholder::Zero], 1);
    assert_eq!(f.placeholders[&Placeholder::NoneText], 2);
    assert!(f.has_gaps());
}
#[test]
fn only_confirmed_exclusions_apply_and_empty_fields_block() {
    let mut spec = id();
    spec.confirm_exclusion(Placeholder::NoneText);
    let result = fields(ROWS, Role::Source, &[spec.clone()]).unwrap();
    let f = &result.reviews()[0];
    assert_eq!((f.distinct, f.duplicates, f.excluded), (3, 0, 2));
    for rows in [
        r#"<row><c t="str"><v>无</v></c></row>"#,
        r#"<row><c/><c><v>1</v></c></row>"#,
        r#"<row><c t="e"><v>#REF!</v></c></row>"#,
    ] {
        let result = fields(rows, Role::Source, &[spec.clone()]).unwrap();
        assert!(!result.can_index());
        assert!(result.reviews()[0].has_gaps());
    }
}
#[test]
fn require_unique_bound_source_columns() {
    for specs in [
        vec![],
        vec![id(), id()],
        vec![FieldSpec::new(2, Semantic::Name)],
    ] {
        assert_eq!(
            fields(ROWS, Role::Source, &specs).err(),
            Some(Code::InvalidField)
        );
    }
    assert_eq!(
        fields(ROWS, Role::Published, &[id()]).err(),
        Some(Code::InvalidField)
    );
}

use sheetproof_core::{engine::Budget, privacy::ValueKind};
fn pair(rows: &str, limit: usize) -> Result<SourceFields, Code> {
    let control = ScanControl::new(Budget {
        index_bytes: limit,
        ..Budget::default()
    });
    let mut wb = Package::open(
        Cursor::new(data(rows)),
        Path::new("a.xlsx"),
        Role::Source,
        &control,
    )
    .unwrap()
    .workbook()
    .unwrap();
    let cat = wb.catalog().unwrap();
    let b = wb
        .bind_range(
            &cat,
            Selection {
                sheet_order: 1,
                header_row: 1,
                data: CellRange::parse("A2:B30").unwrap(),
                columns: vec![1, 2],
            },
        )
        .unwrap();
    wb.source_fields(&cat, &b, &[id(), FieldSpec::new(2, Semantic::Text)])
        .map_err(|e| e.code)
}
#[test]
fn exact_preserves_type_zeros_and_every_source() {
    let rows = r#"<row><c t="str"><v>00123</v></c><c t="str"><v>00123</v></c></row>
        <row><c t="str"><v>00123</v></c><c><v>123</v></c></row>
        <row><c t="str"><v>123</v></c></row>"#;
    let set = pair(rows, 1 << 20).unwrap();
    let found = set.exact(ValueKind::Text, "00123").unwrap();
    assert_eq!(found.len(), 2);
    assert_eq!(
        (found[0].field, found[0].count, found[0].sample_rows),
        (1, 2, &[2, 3][..])
    );
    assert_eq!((found[1].field, found[1].count), (2, 1));
    assert_eq!(set.exact(ValueKind::Text, "123").unwrap()[0].field, 1);
    assert_eq!(set.exact(ValueKind::Number, "123").unwrap()[0].field, 2);
    assert!(set.exact(ValueKind::Number, "00123").unwrap().is_empty());
    let set = fields(ROWS, Role::Source, &[id()]).unwrap();
    assert!(set.exact(ValueKind::Text, "outside").unwrap().is_empty());
    assert_eq!(
        set.exact(ValueKind::Number, "0").unwrap()[0].sample_rows,
        &[2]
    );
}
#[test]
fn cap_examples_not_counts_and_fail_closed_on_budget_or_blank() {
    let rows = r#"<row><c t="str"><v>STU123</v></c><c t="str"><v>STU123</v></c></row>"#.repeat(29);
    let set = pair(&rows, 1 << 20).unwrap();
    let found = set.exact(ValueKind::Text, "STU123").unwrap();
    assert_eq!((found[0].count, found[0].sample_rows.len()), (29, 20));
    let unique = (0..29)
        .map(|n| format!(r#"<row><c><v>{n}</v></c><c><v>{n}</v></c></row>"#))
        .collect::<String>();
    assert_eq!(pair(&unique, 8192).err(), Some(Code::IndexBudget));
    let set = pair("<row><c><v>1</v></c></row>", 1 << 20).unwrap();
    assert_eq!(
        set.exact(ValueKind::Number, "1").err(),
        Some(Code::EmptySelection)
    );
}

use sheetproof_core::privacy::{Hit, Strength};
fn lookup(semantic: Semantic, rows: &str, kind: ValueKind, value: &str) -> Vec<Hit> {
    let set = fields(rows, Role::Source, &[FieldSpec::new(1, semantic)]).unwrap();
    let control = ScanControl::default();
    let index = set.matcher(&control).unwrap();
    index.whole(kind, value).unwrap()
}
fn text(semantic: Semantic, source: &str, value: &str) -> Vec<Hit> {
    lookup(
        semantic,
        &format!(r#"<row><c t="str"><v>{source}</v></c></row>"#),
        ValueKind::Text,
        value,
    )
}
#[test]
fn normalization_preserves_country_tag_local_part_and_zeros() {
    use Semantic::*;
    let h = text(Identifier, "００１２３４５x", "0012345X");
    assert!(h[0].changes.width && h[0].changes.final_x && !h[0].exact);
    assert_eq!((h[0].version, h[0].strength), (1, Strength::Review));
    assert!(text(Identifier, "0012345", "12345").is_empty());
    assert!(text(Phone, "+86 (010) 1234-5678", "01012345678").is_empty());
    assert!(
        text(Phone, "+86 (010) 1234-5678", "+8601012345678")[0]
            .changes
            .phone
    );
    let addr = "Demo+tag@Example.invalid";
    assert!(
        text(Email, addr, "Demo+tag@example.invalid")[0]
            .changes
            .domain
    );
    assert!(text(Email, addr, "demo+tag@example.invalid").is_empty());
    assert!(text(Email, addr, "Demo@example.invalid").is_empty());
    assert!(text(Text, "Cafe\u{301}", "Café")[0].changes.nfc);
}
#[test]
fn weak_sources_and_collisions_cannot_assert_identity() {
    use Semantic::*;
    let h = text(Identifier, "ID000001", "ID000001");
    assert_eq!(h[0].strength, Strength::Exact);
    for h in [
        text(Identifier, "123", "123"),
        text(Name, "同名测试样例", "同名测试样例"),
        lookup(
            Identifier,
            r#"<row><c><v>123456789012345000</v></c></row>"#,
            ValueKind::Number,
            "123456789012345000",
        ),
        lookup(
            Identifier,
            r#"<row><c t="str"><f>A1</f><v>ID000001</v></c></row>"#,
            ValueKind::Text,
            "ID000001",
        ),
    ] {
        assert_eq!(h[0].strength, Strength::Review);
    }
    let h = lookup(
        Identifier,
        r#"<row><c t="str"><v>123456X</v></c></row><row><c t="str"><v>１２３４５６x</v></c></row>"#,
        ValueKind::Text,
        "123456X",
    );
    assert_eq!(h.len(), 2);
    assert_ne!(h[0].value_id, h[1].value_id);
    assert!(h
        .iter()
        .all(|v| v.collision && v.strength == Strength::Review));
    assert_eq!(h.iter().filter(|v| v.exact).count(), 1);
}

#[test]
fn mixed_boundaries_masks_and_deduplication() {
    let set=fields(r#"<row><c t="str"><v>STU00001</v></c></row><row><c t="str"><v>12345678</v></c></row><row><c t="str"><v>9876</v></c></row>"#,Role::Source,&[id()]).unwrap();
    let c = ScanControl::default();
    let index = set.matcher(&c).unwrap();
    let h = index
        .text("编号 STU００００１、STU00001，STU00001")
        .unwrap();
    assert_eq!(h.len(), 1);
    assert_eq!(h[0].strength, Strength::Exact);
    assert!(index.text("编号 STU００００１").unwrap()[0].changes.width);
    for negative in [
        "STU000012",
        "A12345678",
        "１２3456789",
        "*12345678*",
        "1234****",
        "5678",
        "STU0",
        "0001",
        "尾号9876",
    ] {
        assert!(index.text(negative).unwrap().is_empty());
    }
    assert_eq!(index.text("9876").unwrap().len(), 1);
    let c = ScanControl::new(Budget {
        text_bytes: 64,
        match_candidates: 2,
        ..Budget::default()
    });
    let index = set.matcher(&c).unwrap();
    assert_eq!(
        index.text("STU00001 STU00001 STU00001").err(),
        Some(Code::CandidateLimit)
    );
    assert_eq!(index.text(&"a".repeat(65)).err(), Some(Code::TextLimit));
    c.cancellation().cancel();
    assert_eq!(index.text("STU00001").err(), Some(Code::Cancelled));
}
#[test]
fn mixed_phone_and_email_validate_original_span() {
    for (semantic, source, ok, bad) in [
        (
            Semantic::Phone,
            "01012345678",
            "Tel 010-1234-5678。",
            "联系 +86 010-1234-5678",
        ),
        (
            Semantic::Email,
            "Demo+tag@example.invalid",
            "联系 Demo+tag@EXAMPLE.invalid",
            "联系 demo+tag@example.invalid",
        ),
    ] {
        let set = fields(
            &format!(r#"<row><c t="str"><v>{source}</v></c></row>"#),
            Role::Source,
            &[FieldSpec::new(1, semantic)],
        )
        .unwrap();
        let c = ScanControl::default();
        let matcher = set.matcher(&c).unwrap();
        assert_eq!(matcher.text(ok).unwrap()[0].strength, Strength::Review);
        assert!(matcher.text(bad).unwrap().is_empty());
    }
}
