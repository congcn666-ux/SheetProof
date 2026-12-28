mod common;
use common::*;
use sheetproof_core::{engine::ScanControl, privacy::PivotMap};
use std::path::Path;

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/synthetic")
            .join(format!("{name}.xlsx")),
    )
    .unwrap()
}
fn links(data: &[u8]) -> PivotMap {
    let c = ScanControl::default();
    let mut w = open(data, &c).unwrap();
    let catalog = w.catalog().unwrap();
    w.pivot_map(&catalog).unwrap()
}

#[test]
fn two_local_relationship_ids_one_physical_cache_even_after_rename() {
    for file in ["m0-05-shared-cache", "m0-06-renamed-parts"] {
        let map = links(&fixture(file));
        assert!(map.gaps.is_empty());
        assert_eq!(map.caches.len(), 1);
        let cache = &map.caches[0];
        assert_eq!(cache.cache_id, Some(1));
        assert!(cache.records.is_some());
        assert_eq!(cache.users.len(), 2);
        assert_ne!(cache.users[0].sheet, cache.users[1].sheet);
        assert_ne!(cache.users[0].part, cache.users[1].part);
        assert!(cache
            .users
            .iter()
            .all(|p| p.location.is_some() && !p.name.is_empty()));
    }
}
#[test]
fn broken_record_edge_cannot_claim_orphan_part() {
    let map = links(&fixture("m0-06-broken-link"));
    assert_eq!(map.unbound_records.len(), 1);
    assert!(map.gaps.contains(&map.caches[0].definition));
    assert!(map.caches[0].records.is_none());
    assert_eq!(map.caches[0].users.len(), 2);
}
#[test]
fn real_excel_sources_and_a_workbook_without_pivots() {
    for file in [
        "m0-03-pivot-deleted",
        "m0-03-pivot-hidden",
        "m0-03-pivot-idfield",
        "m0-03-pivot-nosave",
    ] {
        let map = links(&fixture(file));
        assert!(map.gaps.is_empty(), "{file}");
        assert_eq!(map.caches.len(), 1);
        assert_eq!(map.caches[0].users.len(), 1);
        assert_eq!(map.caches[0].records.is_none(), file.ends_with("nosave"));
    }
    let map = links(&fixture("m0-02-published"));
    assert!(map.caches.is_empty() && map.gaps.is_empty());
}

#[test]
fn conflicting_cache_id_or_duplicate_declaration_never_guesses_a_user() {
    let types = types(&main_type());
    let root = root();
    let book_rels = rels(&link("d", "pivotCacheDefinition", "d.xml"));
    let sheet_rels = rels(&link("d", "pivotTable", "p.xml"));
    let pivot_rels = rels(&link("d", "pivotCacheDefinition", "d.xml"));
    let tab = format!(r#"<worksheet xmlns="{MAIN}"/>"#);
    let def = format!(r#"<pivotCacheDefinition xmlns="{MAIN}" saveData="0"/>"#);
    let pivot = format!(
        r#"<pivotTableDefinition xmlns="{MAIN}" cacheId="1" name="Test"><location ref="A1:B3"/></pivotTableDefinition>"#
    );
    for ids in [vec![2], vec![1, 1], vec![1, 2]] {
        let nodes = ids
            .iter()
            .map(|id| format!(r#"<pivotCache cacheId="{id}" r:id="d"/>"#))
            .collect::<String>();
        let book = format!(
            r#"<workbook xmlns="{MAIN}" xmlns:r="{OFFICE}"><pivotCaches>{nodes}</pivotCaches></workbook>"#
        );
        let data = zip(&[
            ("[Content_Types].xml", &types),
            ("_rels/.rels", &root),
            ("custom/book.xml", &book),
            ("custom/_rels/book.xml.rels", &book_rels),
            ("custom/a.xml", &tab),
            ("custom/_rels/a.xml.rels", &sheet_rels),
            ("custom/p.xml", &pivot),
            ("custom/_rels/p.xml.rels", &pivot_rels),
            ("custom/d.xml", &def),
        ]);
        let map = links(&data);
        assert!(map.caches[0].users.is_empty());
        assert!(!map.gaps.is_empty());
    }
}

use sheetproof_core::{
    engine::Role,
    package::Package,
    privacy::{CacheDictionary, CacheIssue, CacheKind, FieldSpec, Semantic, SourceFields},
    spreadsheet::{CellRange, Selection},
};
use std::io::Cursor;

fn source() -> SourceFields {
    source_with("S001")
}
fn source_with(first: &str) -> SourceFields {
    let c = ScanControl::default();
    let tab = format!(
        r#"<worksheet xmlns="{MAIN}"><sheetData><row><c t="str"><v>编号</v></c></row>
        <row><c t="str"><v>{first}</v></c></row><row><c t="str"><v>S002</v></c></row>
        <row><c t="str"><v>S003</v></c></row></sheetData></worksheet>"#
    );
    let data = sheets(
        r#"<sheet name="A" sheetId="1" r:id="a"/>"#,
        &link("a", "worksheet", "../a.xml"),
        &[("a.xml", &tab)],
    );
    let mut wb = Package::open(Cursor::new(data), Path::new("a.xlsx"), Role::Source, &c)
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
                data: CellRange::parse("A2:A4").unwrap(),
                columns: vec![1],
            },
        )
        .unwrap();
    wb.source_fields(&cat, &b, &[FieldSpec::new(1, Semantic::Identifier)])
        .unwrap()
}
fn dictionary(data: &[u8]) -> CacheDictionary {
    let c = ScanControl::default();
    let set = source();
    let index = set.matcher(&c).unwrap();
    let mut wb = open(data, &c).unwrap();
    let cat = wb.catalog().unwrap();
    let map = wb.pivot_map(&cat).unwrap();
    wb.cache_dictionary(map.caches[0].definition, &index)
        .unwrap()
}
#[test]
fn dictionary_slots_local_to_fields_even_without_record_link() {
    for file in [
        "m0-05-shared-cache",
        "m0-05-mixed-cache",
        "m0-06-broken-link",
        "m0-06-renamed-parts",
    ] {
        let dict = dictionary(&fixture(file));
        assert!(dict.issues.is_empty());
        assert_eq!(dict.fields[0].items.len(), 2);
        assert!(dict.fields[0].items[0].hits.is_empty());
        let ids = &dict.fields[1].items;
        assert_eq!(ids.len(), 3);
        assert!(ids
            .iter()
            .all(|i| i.kind == CacheKind::Text && i.hits.len() == 1));
        assert_ne!(ids[0].hits[0].value_id, ids[1].hits[0].value_id);
    }
    assert_eq!(
        dictionary(&fixture("m0-03-pivot-idfield")).fields[1]
            .items
            .len(),
        2
    );
}
fn standalone(def: &str) -> Vec<u8> {
    let xml = format!(
        r#"<pivotCacheDefinition xmlns="{MAIN}" saveData="0"><cacheSource type="worksheet"/>{def}</pivotCacheDefinition>"#
    );
    sheets("", "", &[("dict.xml", &xml)])
}
#[test]
fn empty_slot_and_types_survive_false_counts_and_save_flag() {
    let dict = dictionary(&standalone(
        r#"<cacheFields count="2"><cacheField name="a"><sharedItems count="900">
        <m/><b v="1"/><n v="1"/><d v="2024-01-01"/><e v="&#35;N/A"/><s v="S003"/>
        </sharedItems></cacheField></cacheFields>"#,
    ));
    assert!(dict.issues.contains(&CacheIssue::FieldCount));
    assert!(dict.issues.contains(&CacheIssue::ItemCount));
    use CacheKind::*;
    let items = &dict.fields[0].items;
    assert_eq!(
        items.iter().map(|i| i.kind).collect::<Vec<_>>(),
        [Missing, Boolean, Number, Date, Error, Text]
    );
    assert_eq!(items[5].hits.len(), 1);
}

use sheetproof_core::privacy::CacheReport;
fn scan(data: &[u8]) -> CacheReport {
    let c = ScanControl::default();
    let set = source();
    let index = set.matcher(&c).unwrap();
    let mut wb = open(data, &c).unwrap();
    let cat = wb.catalog().unwrap();
    let map = wb.pivot_map(&cat).unwrap();
    wb.scan_cache(&map.caches[0], &index, |_, _| Ok(()))
        .unwrap()
}
#[test]
fn record_counts_separate_dictionary_only_and_direct_paths() {
    for file in [
        "m0-05-shared-cache",
        "m0-06-renamed-parts",
        "m0-05-mixed-cache",
    ] {
        let report = scan(&fixture(file));
        assert_eq!(
            (
                report.rows,
                report.matched_rows,
                report.distinct_record_values,
                report.dictionary_only
            ),
            (3, 3, 2, Some(1))
        );
        let items = &report.dictionary.fields[1].items;
        assert_eq!(
            items.iter().map(|i| i.references).collect::<Vec<_>>(),
            [1, 2, 0]
        );
        let mixed = u64::from(file.contains("mixed"));
        assert_eq!((report.direct_hits, report.missing), (mixed, mixed));
        assert!(report.dictionary.issues.is_empty());
    }
}
#[test]
fn real_direct_and_indexed_cache_records_give_same_identifiers() {
    for file in ["m0-03-pivot-idfield", "m0-03-pivot-deleted"] {
        let report = scan(&fixture(file));
        assert_eq!(
            (
                report.rows,
                report.matched_rows,
                report.distinct_record_values
            ),
            (4, 4, 2)
        );
        assert_eq!(
            report.direct_hits,
            if file.ends_with("deleted") { 4 } else { 0 }
        );
    }
}
#[test]
fn mixed_row_locations_preserve_missing_column_and_duplicate_row_hits() {
    let data = fixture("m0-05-mixed-cache");
    let c = ScanControl::default();
    let set = source();
    let index = set.matcher(&c).unwrap();
    let mut wb = open(&data, &c).unwrap();
    let cat = wb.catalog().unwrap();
    let map = wb.pivot_map(&cat).unwrap();
    let mut sites = Vec::new();
    wb.scan_cache(&map.caches[0], &index, |site, hits| {
        assert_eq!(hits.len(), 1);
        sites.push((site.row, site.field, site.slot));
        Ok(())
    })
    .unwrap();
    assert_eq!(
        sites,
        [
            (1, 1, Some(1)),
            (1, 2, None),
            (2, 1, Some(1)),
            (3, 1, Some(0))
        ]
    );
}

use sheetproof_core::privacy::RecordCoverage;
fn modified(file: &str, part: &str, old: &str, new: &str) -> Vec<u8> {
    use std::io::Read;
    let mut input = ::zip::ZipArchive::new(Cursor::new(fixture(file))).unwrap();
    let mut entries = Vec::new();
    let mut changed = false;
    for i in 0..input.len() {
        let mut item = input.by_index(i).unwrap();
        let mut xml = String::new();
        item.read_to_string(&mut xml).unwrap();
        if item.name().ends_with(part) {
            assert!(xml.contains(old));
            xml = xml.replacen(old, new, 1);
            changed = true;
        }
        entries.push((item.name().to_owned(), xml));
    }
    assert!(changed);
    zip(&entries
        .iter()
        .map(|(n, v)| (n.as_str(), v.as_str()))
        .collect::<Vec<_>>())
}
const RECORDS: &str = "pivotCacheRecords1.xml";
#[test]
fn append_and_replace_bad_index_are_distinct_lower_bounds() {
    let original = scan(&fixture("m0-06-index-99"));
    assert_eq!(original.matched_rows, 2);
    assert_eq!(original.coverage, RecordCoverage::Partial);
    assert_eq!(original.dictionary_only, None);
    let data = modified(
        "m0-05-shared-cache",
        RECORDS,
        "</pivotCacheRecords>",
        r#"<r><x v="0"/><x v="99"/><n v="4"/></r></pivotCacheRecords>"#,
    );
    let report = scan(&data);
    assert_eq!(
        (report.rows, report.matched_rows, report.coverage),
        (4, 3, RecordCoverage::Partial)
    );
    assert!(report.dictionary.issues.contains(&CacheIssue::InvalidIndex));
    assert!(report.dictionary.issues.contains(&CacheIssue::RecordCount));
    assert_eq!(report.count_label().as_deref(), Some("至少 3 条"));
}
#[test]
fn nosave_broken_damaged_and_allowed_are_separate() {
    assert_eq!(
        scan(&fixture("m0-03-pivot-nosave")).coverage,
        RecordCoverage::NotSaved
    );
    let missing = scan(&fixture("m0-06-broken-link"));
    assert_eq!(missing.coverage, RecordCoverage::Missing);
    assert_eq!(missing.count_label(), None);
    let damaged = scan(&modified(
        "m0-05-shared-cache",
        RECORDS,
        "</pivotCacheRecords>",
        "</invalid>",
    ));
    assert!(matches!(damaged.coverage, RecordCoverage::Unreadable(_)));
    assert_eq!(damaged.dictionary.fields[1].items.len(), 3);
    assert_eq!(damaged.matched_rows, 3);
    let ok = scan(&fixture("m0-05-allowed-only"));
    assert_eq!(
        (ok.coverage, ok.matched_rows, ok.dictionary_only),
        (RecordCoverage::Complete, 0, Some(0))
    );
}
#[test]
fn width_and_unsupported_layout_preserve_direct_matches() {
    let width = scan(&modified("m0-05-mixed-cache", RECORDS, r#"<n v="1"/>"#, ""));
    assert_eq!((width.matched_rows, width.direct_hits), (3, 1));
    assert!(width.dictionary.issues.contains(&CacheIssue::RecordWidth));
    let external = scan(&modified(
        "m0-05-mixed-cache",
        "pivotCacheDefinition1.xml",
        r#"type="worksheet""#,
        r#"type="external""#,
    ));
    assert_eq!(
        (
            external.coverage,
            external.matched_rows,
            external.direct_hits
        ),
        (RecordCoverage::Partial, 1, 1)
    );
    assert!(external.dictionary.issues.contains(&CacheIssue::Layout));
}

#[test]
fn orphan_records_only_report_self_contained_literals() {
    let bytes = modified(
        "m0-05-mixed-cache",
        "pivotCacheDefinition1.xml",
        r#"r:id="rId1""#,
        r#"r:id="missing""#,
    );
    let c = ScanControl::default();
    let set = source();
    let index = set.matcher(&c).unwrap();
    let mut wb = open(&bytes, &c).unwrap();
    let cat = wb.catalog().unwrap();
    let map = wb.pivot_map(&cat).unwrap();
    let mut found = Vec::new();
    for &id in &map.unbound_records {
        wb.scan_unbound_records(id, &index, |site, hits| {
            found.push((site.row, site.field, site.slot, hits.len()));
            Ok(())
        })
        .unwrap();
    }
    assert_eq!(found, [(1, 2, None, 1)]);
    use sheetproof_core::privacy::Unit;
    let report = wb.check_privacy(&cat, &set).unwrap();
    let v = report.local();
    let groups = v.findings(0, 50);
    let orphan = groups
        .items
        .iter()
        .flat_map(|g| &g.evidence)
        .find(|e| e.unit == Unit::Record)
        .unwrap();
    assert!(orphan.definition.is_none() && orphan.lower_bound);
    assert_eq!(v.consumers(orphan.part, 0, 1).total, 0);
}

#[test]
fn shared_cache_aggregation_keeps_units_separate() {
    use sheetproof_core::privacy::{PrivacyRule, Unit};
    let c = ScanControl::default();
    let set = source();
    for file in [
        "m0-05-shared-cache",
        "m0-05-mixed-cache",
        "m0-05-allowed-only",
        "m0-06-index-99",
    ] {
        let data = fixture(file);
        let mut wb = open(&data, &c).unwrap();
        let cat = wb.catalog().unwrap();
        let report = wb.check_privacy(&cat, &set).unwrap();
        assert_eq!(report.caches.len(), 1);
        if file.ends_with("only") {
            assert!(report.groups.is_empty());
            continue;
        }
        let dict = report
            .groups
            .iter()
            .find(|g| g.unit == Unit::DictionaryItem)
            .unwrap();
        let records = report
            .groups
            .iter()
            .find(|g| g.unit == Unit::Record)
            .unwrap();
        assert_eq!(dict.positions, 3);
        assert_eq!(records.positions, if file.ends_with("99") { 2 } else { 3 });
        assert_eq!(records.distinct, 2);
        assert_eq!(records.rule, PrivacyRule::Review);
        assert_eq!(report.summary().review_groups, 1);
        let local = report.local();
        let page = local.findings(0, 1);
        assert_eq!(page.total, 1);
        assert_eq!(page.items[0].evidence.len(), 2);
        assert_eq!(
            page.items[0]
                .evidence
                .iter()
                .find(|e| e.unit == Unit::Record)
                .unwrap()
                .lower_bound,
            file.ends_with("99")
        );
        assert_eq!(
            local.consumers(page.items[0].location, 0, 1).total,
            report.caches[0].users.len()
        );
        if file.ends_with("99") {
            assert!(report.summary().uncovered > 0);
        }
    }
}

#[test]
fn long_identifier_high_risk_group_counts_shared_cache_once() {
    use sheetproof_core::privacy::PrivacyRule;
    let data = modified(
        "m0-05-shared-cache",
        "pivotCacheDefinition1.xml",
        "S001",
        "STU00001",
    );
    let set = source_with("STU00001");
    let c = ScanControl::default();
    let mut wb = open(&data, &c).unwrap();
    let cat = wb.catalog().unwrap();
    let report = wb.check_privacy(&cat, &set).unwrap();
    assert_eq!(report.caches[0].users.len(), 2);
    assert_eq!(
        report
            .groups
            .iter()
            .filter(|g| g.rule == PrivacyRule::Pivot)
            .count(),
        2
    );
    let summary = report.summary();
    assert_eq!(
        (
            summary.exact_groups,
            summary.review_groups,
            summary.uncovered
        ),
        (1, 1, 0)
    );
}
