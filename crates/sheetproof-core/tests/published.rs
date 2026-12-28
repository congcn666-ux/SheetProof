mod common;
use common::*;
use sheetproof_core::{
    engine::{Role, ScanControl},
    package::Package,
    privacy::{FieldSpec, Semantic, SourceFields},
    spreadsheet::{CellRange, Selection, SheetState, Storage},
};
use std::{io::Cursor, path::Path};

fn source() -> SourceFields {
    let control = ScanControl::default();
    let xml = format!(
        r#"<worksheet xmlns="{MAIN}"><sheetData><row><c t="str"><v>编号</v></c></row>
        <row><c t="str"><v>STU00001</v></c></row><row><c t="str"><v>STU00002</v></c></row>
        </sheetData></worksheet>"#
    );
    let data = sheets(
        r#"<sheet name="A" sheetId="1" r:id="a"/>"#,
        &link("a", "worksheet", "../a.xml"),
        &[("a.xml", &xml)],
    );
    let mut wb = Package::open(
        Cursor::new(data),
        Path::new("source.xlsx"),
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
                data: CellRange::parse("A2:A3").unwrap(),
                columns: vec![1],
            },
        )
        .unwrap();
    wb.source_fields(&cat, &b, &[FieldSpec::new(1, Semantic::Identifier)])
        .unwrap()
}
fn page(rows: &str) -> String {
    format!(
        r#"<worksheet xmlns="{MAIN}"><cols><col min="7" max="7" hidden="1"/></cols><sheetData>{rows}</sheetData></worksheet>"#
    )
}

#[test]
fn all_physical_parts_and_cross_hidden_count_once() {
    let xml = page(r#"<row r="50" hidden="1"><c r="G50" t="str"><v>STU00001</v></c></row>"#);
    let inline =
        page(r#"<row><c t="inlineStr"><is><r><t>STU</t></r><r><t>00001</t></r></is></c></row>"#);
    let decl = r#"<sheet name="A" sheetId="7" r:id="a"/><sheet name="B" state="hidden" sheetId="2" r:id="b"/><sheet name="C" state="veryHidden" sheetId="3" r:id="c"/>"#;
    let links = ["a", "b", "c"]
        .map(|n| link(n, "worksheet", &format!("../{n}.xml")))
        .join("");
    let data = sheets(
        decl,
        &links,
        &[
            ("a.xml", &xml),
            ("b.xml", &inline),
            ("c.xml", &xml),
            ("unknown.xml", &xml),
        ],
    );
    let control = ScanControl::default();
    let mut wb = open(&data, &control).unwrap();
    let cat = wb.catalog().unwrap();
    let fields = source();
    let index = fields.matcher(&control).unwrap();
    let mut locations = Vec::new();
    let result = wb
        .scan_sheets(&cat, &index, |p, hits| {
            assert_eq!(hits.len(), 1);
            locations.push(p);
            Ok(())
        })
        .unwrap();
    assert_eq!(
        (result.sheets.len(), result.positions, result.distinct),
        (4, 4, 1)
    );
    assert_eq!(locations.len(), 4);
    assert_eq!(locations[0].sheet, Some((1, SheetState::Visible)));
    let p = locations[0].position;
    assert_eq!(
        (p.row, p.column, p.row_hidden, p.column_hidden),
        (50, 7, true, true)
    );
    assert_eq!(locations[1].sheet, Some((2, SheetState::Hidden)));
    assert_eq!(locations[1].storage, Storage::Inline);
    assert_eq!(locations[2].sheet, Some((3, SheetState::VeryHidden)));
    assert_eq!(locations[3].sheet, None);
    assert!(result.sheets.iter().all(|s| s.failure.is_none()));
}

#[test]
fn local_failure_preserves_other_sheets_but_callback_error_aborts() {
    use sheetproof_core::engine::Code;
    let bad = page(r#"<row r="4"/><row r="4"/>"#);
    let good =
        page(r#"<row><c t="str"><v>STU00001 和 STU00002</v></c><c t="str"><v>允许</v></c></row>"#);
    let bytes = sheets(
        r#"<sheet name="a" r:id="a" sheetId="1"/>"#,
        &link("a", "worksheet", "../a.xml"),
        &[("a.xml", &bad), ("b.xml", &good)],
    );
    let c = ScanControl::default();
    let set = source();
    let index = set.matcher(&c).unwrap();
    let mut wb = open(&bytes, &c).unwrap();
    let cat = wb.catalog().unwrap();
    let scan = wb
        .scan_sheets(&cat, &index, |_, hits| {
            assert_eq!(hits.len(), 2);
            Ok(())
        })
        .unwrap();
    assert!(scan.sheets[0].failure.is_some());
    assert_eq!((scan.positions, scan.distinct), (1, 2));
    assert_eq!(
        wb.scan_sheets(&cat, &index, |_, _| Err(Code::IndexBudget))
            .err()
            .unwrap()
            .code,
        Code::IndexBudget
    );
}

#[test]
fn dictionary_counts_links_and_requires_complete_sheets_for_negative_claim() {
    use sheetproof_core::privacy::ReferenceState::*;
    let dict = format!(
        r#"<sst xmlns="{MAIN}"><si><r><t>STU00</t></r><r><t>001</t></r></si><si><t>STU00002</t></si><si><t>allowed</t></si></sst>"#
    );
    let links = link("a", "worksheet", "../a.xml") + &link("d", "sharedStrings", "../d.xml");
    for (tail, expected) in [
        ("", Unused),
        (r#"<row r="1"/>"#, Unknown),
        (r#"<row><c t="s"><v>99</v></c></row>"#, Unknown),
    ] {
        let xml = page(&format!(
            r#"<row><c t="s"><v>0</v></c><c t="s"><v>0</v></c></row>{tail}"#
        ));
        let bytes = sheets(
            r#"<sheet name="a" sheetId="1" r:id="a"/>"#,
            &links,
            &[("a.xml", &xml), ("d.xml", &dict), ("orphan.xml", &dict)],
        );
        let c = ScanControl::default();
        let set = source();
        let index = set.matcher(&c).unwrap();
        let mut wb = open(&bytes, &c).unwrap();
        let cat = wb.catalog().unwrap();
        let scan = wb
            .scan_sheets(&cat, &index, |site, _| {
                assert_eq!(site.shared_index, Some(0));
                Ok(())
            })
            .unwrap();
        assert_eq!(scan.positions, 2);
        let items = &scan.strings;
        assert_eq!(items.len(), 4);
        assert_eq!(items[0].state, Referenced(2));
        assert_eq!(items[0].examples.len(), 2);
        assert_eq!((items[1].index, items[1].state), (1, expected));
        assert_ne!(items[2].part, items[0].part);
        assert_eq!(items[2].state, Unknown);
    }
}

use sheetproof_core::privacy::{TextIssue, TextSource};
#[test]
fn comment_author_body_and_thread_gap_are_independent() {
    let notes = format!(
        r#"<comments xmlns="{MAIN}"><authors><author>STU00001</author><author>Allowed</author></authors>
        <commentList>
        <comment ref="D7" authorId="0"><text><t>无</t></text></comment>
        <comment ref="E9" authorId="99"><text><r><t>STU00</t></r><r><t>002</t></r></text></comment>
        </commentList></comments>"#
    );
    let modern = r#"<ThreadedComments xmlns="http://schemas.microsoft.com/office/spreadsheetml/2018/threadedcomments"/>"#;
    let bytes = sheets(
        r#"<sheet name="A" sheetId="1" r:id="a"/>"#,
        &link("a", "worksheet", "../a.xml"),
        &[
            ("a.xml", &page("")),
            (
                "_rels/a.xml.rels",
                &rels(&link("n", "comments", "notes.xml")),
            ),
            ("notes.xml", &notes),
            ("thread.xml", modern),
        ],
    );
    let c = ScanControl::default();
    let set = source();
    let index = set.matcher(&c).unwrap();
    let mut wb = open(&bytes, &c).unwrap();
    let cat = wb.catalog().unwrap();
    let mut found = Vec::new();
    let scan = wb
        .scan_comments(&cat, &index, |site, hits| {
            assert_eq!(hits.len(), 1);
            found.push((site, hits[0].value_id));
            Ok(())
        })
        .unwrap();
    found.sort_by_key(|(site, _)| site.source);
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].0.source, TextSource::CommentAuthor(0));
    assert_eq!(found[0].0.area, CellRange::parse("D7"));
    assert_eq!(found[1].0.source, TextSource::CommentBody(None));
    assert_eq!(found[1].0.area, CellRange::parse("E9"));
    assert_ne!(found[0].1, found[1].1);
    assert_eq!(found[1].0.sheet, wb.lookup("a.xml"));
    assert!(scan
        .gaps
        .contains(&(wb.lookup("thread.xml").unwrap(), TextIssue::Threaded)));
    assert!(scan
        .gaps
        .contains(&(wb.lookup("notes.xml").unwrap(), TextIssue::AuthorIndex)));
}

#[test]
fn names_and_properties_use_safe_source_labels() {
    let xml = format!(
        r#"<workbook xmlns="{MAIN}" xmlns:r="{OFFICE}">
    <sheets><sheet name="STU00001" sheetId="9" r:id="a"/></sheets>
    <definedNames><definedName name="STU00002">"STU00001"</definedName></definedNames></workbook>"#
    );
    let props = r#"<coreProperties xmlns="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:d="http://purl.org/dc/elements/1.1/">
    <d:creator>STU00001</d:creator><d:title>STU00002</d:title><d:description>Allowed</d:description>
    <lastModifiedBy>STU00001</lastModifiedBy></coreProperties>"#;
    let custom = r#"<Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/custom-properties" xmlns:v="http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes">
    <property name="private-label"><v:lpwstr>STU00002</v:lpwstr></property>
    <property name="compound"><v:vector><v:lpwstr>STU00002</v:lpwstr></v:vector></property></Properties>"#;
    let bytes = zip(&[
        ("[Content_Types].xml", &types(&main_type())),
        ("_rels/.rels", &root()),
        ("custom/book.xml", &xml),
        (
            "custom/_rels/book.xml.rels",
            &rels(&link("a", "worksheet", "../a.xml")),
        ),
        ("a.xml", &page("")),
        ("doc.xml", props),
        ("extra.xml", custom),
    ]);
    let c = ScanControl::default();
    let set = source();
    let index = set.matcher(&c).unwrap();
    let mut wb = open(&bytes, &c).unwrap();
    let cat = wb.catalog().unwrap();
    let mut found = Vec::new();
    let scan = wb
        .scan_metadata(&cat, &index, |site, hits| {
            assert_eq!(hits.len(), 1);
            assert!(!format!("{site:?}").contains("STU"));
            assert!(!format!("{site:?}").contains("private-label"));
            found.push(site.source);
            Ok(())
        })
        .unwrap();
    use TextSource::*;
    assert_eq!(found.len(), 7);
    for source in [
        SheetName,
        DefinedName,
        DefinedText,
        Creator,
        Title,
        ModifiedBy,
        CustomText,
    ] {
        assert!(found.contains(&source));
    }
    assert!(scan
        .gaps
        .contains(&(wb.lookup("extra.xml").unwrap(), TextIssue::Unsupported)));
}

#[test]
fn literals_saved_results_and_links_do_not_share_text_or_diagnostics() {
    let tab = format!(
        r#"<worksheet xmlns="{MAIN}" xmlns:r="{OFFICE}"><sheetData><row>
        <c t="str"><f>"STU00001"</f><v>STU00002</v></c>
        <c t="str"><f>"STU0"&amp;"0002"</f><v>other</v></c>
        </row></sheetData><hyperlinks><hyperlink ref="D7" r:id="l" display="STU00001"/></hyperlinks></worksheet>"#
    );
    let links = rels(&format!(
        r#"<Relationship Id="l" Type="{OFFICE}/hyperlink" TargetMode="External" Target="https://example.invalid/?q=STU00002&amp;token=test-parameter"/>"#
    ));
    let data = sheets(
        r#"<sheet name="A" sheetId="1" r:id="a"/>"#,
        &link("a", "worksheet", "../a.xml"),
        &[("a.xml", &tab), ("_rels/a.xml.rels", &links)],
    );
    let c = ScanControl::default();
    let set = source();
    let index = set.matcher(&c).unwrap();
    let mut wb = open(&data, &c).unwrap();
    let cat = wb.catalog().unwrap();
    let cells = wb
        .scan_sheets(&cat, &index, |site, hits| {
            assert!(site.formula_cache);
            assert_eq!(hits[0].value_id, 2);
            Ok(())
        })
        .unwrap();
    assert_eq!(cells.positions, 1);
    let mut sites = Vec::new();
    let scan = wb
        .scan_expressions(&cat, &index, |site, hits| {
            assert!(!format!("{site:?}").contains("parameter"));
            sites.push((site.source, site.area, hits[0].value_id));
            Ok(())
        })
        .unwrap();
    assert_eq!(sites.len(), 3);
    assert!(sites.contains(&(TextSource::FormulaLiteral, CellRange::parse("A1"), 1)));
    assert!(sites.contains(&(TextSource::LinkTarget, CellRange::parse("D7"), 2)));
    assert!(sites.contains(&(TextSource::LinkDisplay, CellRange::parse("D7"), 1)));
    assert!(scan
        .gaps
        .contains(&(wb.lookup("a.xml").unwrap(), TextIssue::DynamicFormula)));
    assert!(!format!("{:?}", scan.gaps).contains("parameter"));
}

use sheetproof_core::privacy::{PartState, PrivacyReport, PrivacyRule, Unit};
fn privacy(data: &[u8]) -> PrivacyReport {
    let c = ScanControl::default();
    let set = source();
    let mut wb = open(data, &c).unwrap();
    let cat = wb.catalog().unwrap();
    wb.check_privacy(&cat, &set).unwrap()
}
#[test]
fn evidence_preserves_counts_not_sensitive_content() {
    let rows = r#"<row><c t="str"><v>STU00001</v></c></row>"#.repeat(21);
    let tab = page(&format!(
        r#"{rows}<row><c t="s"><v>0</v></c><c t="s"><v>0</v></c><c t="str"><v>STU００００２</v></c></row>"#
    ));
    let dict =
        format!(r#"<sst xmlns="{MAIN}"><si><t>STU00001</t></si><si><t>STU00002</t></si></sst>"#);
    let bytes = sheets(
        r#"<sheet name="STU00001" sheetId="1" r:id="a"/>"#,
        &(link("a", "worksheet", "../a.xml") + &link("t", "sharedStrings", "../d.xml")),
        &[("a.xml", &tab), ("d.xml", &dict)],
    );
    let report = privacy(&bytes);
    let group = report
        .groups
        .iter()
        .find(|g| g.rule == PrivacyRule::Cell)
        .unwrap();
    assert_eq!(
        (group.positions, group.distinct, group.samples.len()),
        (23, 1, 20)
    );
    assert_eq!(group.unit, Unit::Cell);
    assert!(group.truncated());
    let local = report.local();
    let page = local.findings(0, 50);
    let cells = page
        .items
        .iter()
        .flat_map(|f| &f.evidence)
        .find(|e| e.unit == Unit::Cell && e.positions == 23)
        .unwrap();
    assert!(cells.samples_truncated && !cells.lower_bound);
    assert_eq!(cells.samples.len(), 20);
    let orphan = report
        .groups
        .iter()
        .find(|g| g.rule == PrivacyRule::Strings)
        .unwrap();
    assert_eq!(orphan.positions, 1);
    let summary = report.summary();
    assert_eq!((summary.exact_groups, summary.review_groups), (3, 1));
    assert!(!format!("{summary:?}").contains("STU"));
    assert!(report
        .objects
        .parts
        .iter()
        .all(|p| p.state != PartState::Pending));
}
#[test]
fn exactly_twenty_one_and_partial_coverage() {
    let rows = r#"<row><c t="str"><v>STU00001</v></c></row>"#.repeat(21);
    let bytes = sheets(
        r#"<sheet name="A" sheetId="1" r:id="a"/>"#,
        &link("a", "worksheet", "../a.xml"),
        &[
            ("a.xml", &page(&rows)),
            ("bad.xml", &page(r#"<row r="2"/><row r="1"/>"#)),
        ],
    );
    let report = privacy(&bytes);
    assert_eq!(report.groups.len(), 1);
    let g = &report.groups[0];
    assert_eq!((g.positions, g.samples.len()), (21, 20));
    assert!(report.summary().uncovered > 0);
    assert_eq!(report.summary().exact_groups, 1);
}
#[test]
fn clear_baseline_and_object_only_do_not_claim_leaks() {
    let report = privacy(include_bytes!(
        "../../../fixtures/synthetic/m0-02-published.xlsx"
    ));
    assert!(report.groups.is_empty());
    assert_eq!(
        report.summary().uncovered,
        0,
        "{:?} {:?}",
        report.gaps,
        report
            .objects
            .parts
            .iter()
            .map(|p| (p.part, p.state))
            .collect::<Vec<_>>()
    );
    let ct = types(&format!(
        r#"{}<Default Extension="png" ContentType="image/png"/><Override PartName="/a.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>"#,
        main_type()
    ));
    let book = format!(
        r#"<workbook xmlns="{MAIN}" xmlns:r="{OFFICE}"><sheets><sheet name="A" sheetId="1" r:id="a"/></sheets></workbook>"#
    );
    let bytes = zip(&[
        ("[Content_Types].xml", &ct),
        ("_rels/.rels", &root()),
        ("custom/book.xml", &book),
        (
            "custom/_rels/book.xml.rels",
            &rels(&link("a", "worksheet", "../a.xml")),
        ),
        ("a.xml", &page("")),
        ("p.png", "fake"),
    ]);
    let report = privacy(&bytes);
    assert!(report.groups.is_empty());
    assert_eq!(report.summary().uncovered, 1);
    let image = Assessment::evaluate(&report, Ok(None));
    assert_eq!(image.privacy, Privacy::NoMatch);
    assert_eq!(image.coverage, Coverage::Unsupported);
    assert_eq!(image.decision, Decision::Review);
    assert_eq!(image.runtime_exit(), 3);
    let coverage = report.coverage_issues(0, 1);
    assert_eq!(
        (coverage.total, coverage.items[0].rule),
        (1, "COVER-OBJECT")
    );
    assert!(!coverage.items[0].advice.is_empty());
    assert!(coverage.items[0].part.unwrap().anchor.is_none());
}

#[test]
fn extra_text_or_attributes_in_known_settings_still_require_review() {
    for extra in [
        r#"<x:workbookPr chartTrackingRefBase="1">STU00001</x:workbookPr>"#,
        r#"<x:workbookPr chartTrackingRefBase="1" other="STU00001"/>"#,
    ] {
        let wb = format!(
            r#"<workbook xmlns="{MAIN}" xmlns:r="{OFFICE}"><sheets><sheet name="A" sheetId="1" r:id="a"/></sheets>
        <extLst><ext uri="{{140A7094-0E35-4892-8432-C4D2E57EDEB5}}" xmlns:x="http://schemas.microsoft.com/office/spreadsheetml/2010/11/main">{extra}</ext></extLst></workbook>"#
        );
        let bytes = zip(&[
            ("[Content_Types].xml", &types(&main_type())),
            ("_rels/.rels", &root()),
            ("custom/book.xml", &wb),
            (
                "custom/_rels/book.xml.rels",
                &rels(&link("a", "worksheet", "../a.xml")),
            ),
            ("a.xml", &page("")),
        ]);
        let report = privacy(&bytes);
        assert_eq!(
            report
                .objects
                .count(sheetproof_core::privacy::ObjectKind::Extension),
            1
        );
    }
}

use sheetproof_core::engine::{
    Assessment, Cause, Code, Coverage, Decision, Execution, Privacy, Statistics,
};
#[test]
fn exact_evidence_and_unread_cache_remain_visible_together() {
    use sheetproof_core::privacy::{CacheSummary, PrivacyGap, RecordCoverage};
    let tab = page(r#"<row><c t="str"><v>STU00001</v></c></row>"#);
    let untyped = sheets(
        r#"<sheet name="A" sheetId="1" r:id="a"/>"#,
        &link("a", "worksheet", "../a.xml"),
        &[("a.xml", &tab)],
    );
    let gap = Assessment::evaluate(&privacy(&untyped), Ok(None));
    assert!(gap.reasons.contains(&Cause::PartGap));
    assert_eq!(gap.runtime_exit(), 4);
    let ct = types(&format!(
        r#"{}<Override PartName="/a.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>"#,
        main_type()
    ));
    let book = format!(
        r#"<workbook xmlns="{MAIN}" xmlns:r="{OFFICE}"><sheets><sheet name="A" sheetId="1" r:id="a"/></sheets></workbook>"#
    );
    let data = zip(&[
        ("[Content_Types].xml", &ct),
        ("_rels/.rels", &root()),
        ("custom/book.xml", &book),
        (
            "custom/_rels/book.xml.rels",
            &rels(&link("a", "worksheet", "../a.xml")),
        ),
        ("a.xml", &tab),
    ]);
    let mut report = privacy(&data);
    let exact = Assessment::evaluate(&report, Ok(None));
    assert_eq!(exact.privacy, Privacy::Matched);
    assert_eq!(exact.runtime_exit(), 1, "{:?} {:?}", exact, report.gaps);
    report
        .objects
        .parts
        .push(sheetproof_core::privacy::PartReview {
            part: 6,
            state: PartState::Review(sheetproof_core::privacy::ObjectKind::Image),
            sheet: None,
            anchor: None,
        });
    let mixed = Assessment::evaluate(&report, Ok(None));
    assert_eq!(mixed.runtime_exit(), 1);
    assert!(mixed.reasons.contains(&Cause::Unsupported));
    assert!(mixed.message().contains("仍有内容未核验"));
    report.caches.push(CacheSummary {
        definition: 8,
        records: Some(9),
        users: vec![],
        coverage: RecordCoverage::Unreadable(Code::InvalidXml),
        matched_rows: 0,
        record_values: 0,
        dictionary_only: None,
    });
    report.gaps.push(PrivacyGap::Read(9, Code::InvalidXml));
    let mixed = Assessment::evaluate(&report, Ok(None));
    assert_eq!(mixed.decision, Decision::Fix);
    assert_eq!(mixed.coverage, Coverage::ReadFailed);
    assert_eq!(mixed.execution, Execution::Partial);
    assert!(mixed.reasons.contains(&Cause::CacheGap));
    assert!(mixed.reasons.contains(&Cause::Matched));
    assert!(mixed.message().contains("仍有内容未核验"));
    assert_eq!(mixed.runtime_exit(), 4);
}
#[test]
fn structure_and_missing_coverage_are_not_matches() {
    let report = privacy(include_bytes!(
        "../../../fixtures/synthetic/m0-05-allowed-only.xlsx"
    ));
    assert!(!report.caches.is_empty());
    let a = Assessment::evaluate(&report, Ok(None));
    assert_eq!(a.privacy, Privacy::NoMatch);
    assert_eq!(a.statistics, Statistics::NotRequested);
    assert_eq!(a.decision, Decision::PrivacyOnly);
    assert_eq!(a.runtime_exit(), 0);
    assert!(a.message().contains("统计未核对"));
    for code in [Code::Cancelled, Code::InputChanged, Code::ReadFailed] {
        let a = Assessment::failed(code);
        assert_eq!(a.decision, Decision::Retry);
        assert!(!a.message().contains("未发现"));
        assert_eq!(
            a.runtime_exit(),
            if code == Code::Cancelled { 5 } else { 4 }
        );
    }
}
