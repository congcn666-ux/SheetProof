//! 仅对已审查的合成普通单元格做 Calamine 差分。缓存及金额精度以 XML 真值为准。
mod common;
use calamine::{Data, Reader, Xlsx};
use sheetproof_core::{engine::ScanControl, spreadsheet::Storage};
use std::{collections::BTreeMap, io::Cursor};

const SOURCE: &[u8] = include_bytes!("../../../fixtures/synthetic/m0-02-source.xlsx");
const EXACT: &[u8] = include_bytes!("../../../fixtures/synthetic/m3-05-exact.xlsx");
const PRECISION: &[u8] = include_bytes!("../../../fixtures/synthetic/m0-02-published.xlsx");

#[derive(Default, Debug)]
struct Comparison {
    texts: usize,
    numbers: usize,
    lexical: Vec<(u32, u16, String, String)>,
}

fn compare(data: &[u8]) -> Comparison {
    let mut other = Xlsx::new(Cursor::new(data)).unwrap();
    let ctrl = ScanControl::default();
    let mut wb = common::open(data, &ctrl).unwrap();
    let catalog = wb.catalog().unwrap();
    let map = wb.sheet_map(&catalog).unwrap();
    let table = wb.string_table(&catalog).unwrap();
    assert_eq!(map.sheets.len(), other.sheet_names().len());
    let mut result = Comparison::default();
    for sheet in map.sheets {
        let range = other.worksheet_range(&sheet.name).unwrap();
        let (r, c) = range.start().unwrap();
        let mut cells: BTreeMap<_, _> = range
            .used_cells()
            .map(|(i, j, v)| ((r + i as u32 + 1, c + j as u32 + 1), v))
            .collect();
        wb.read_cells(sheet.part.unwrap(), &table, |cell| {
            assert!(cell.issue.is_none());
            let Some(raw) = cell.value() else {
                return Ok(());
            };
            let p = cell.position;
            let value = cells
                .remove(&(p.row, u32::from(p.column)))
                .expect("missing cell");
            match (cell.storage, value) {
                (Storage::Shared | Storage::Inline | Storage::Text, Data::String(s)) => {
                    assert_eq!(raw, s);
                    result.texts += 1;
                }
                (Storage::Number, Data::Float(_) | Data::Int(_)) => {
                    let rendered = value.to_string();
                    assert_eq!(
                        raw.parse::<f64>().unwrap(),
                        rendered.parse::<f64>().unwrap()
                    );
                    result.numbers += 1;
                    if raw != rendered {
                        result.lexical.push((p.row, p.column, raw.into(), rendered));
                    }
                }
                _ => panic!("unexpected storage at {},{}", p.row, p.column),
            }
            Ok(())
        })
        .unwrap();
        assert!(cells.is_empty());
    }
    result
}

#[test]
fn four_row_truth_and_published_decimals() {
    let source = compare(SOURCE);
    assert_eq!((source.texts, source.numbers), (11, 4));
    assert!(source.lexical.is_empty());
    for (bytes, stored) in [(EXACT, "150.30"), (PRECISION, "150.30000000000001")] {
        let report = compare(bytes);
        assert_eq!((report.texts, report.numbers), (6, 6));
        // 两个 C4 都变成 150.3，后者不能由浮点对照推断为精确到分。
        assert_eq!(report.lexical, [(4, 3, stored.into(), "150.3".into())]);
    }
}

#[cfg(windows)]
mod equivalent {
    use super::*;
    use serde_json::{json, Value};
    use sheetproof_core::{engine::Session, policy::Policy, report::SafeReport};
    use std::{fs, io::Read};

    const BASE: &[u8] = include_bytes!("../../../fixtures/synthetic/m0-05-shared-cache.xlsx");
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Change {
        Reverse,
        Prefix,
        Dictionary,
        Unsynced,
    }
    fn changed(change: Change) -> Vec<u8> {
        let mut archive = zip::ZipArchive::new(Cursor::new(BASE)).unwrap();
        let mut parts = vec![];
        for i in 0..archive.len() {
            let mut f = archive.by_index(i).unwrap();
            let mut xml = String::new();
            f.read_to_string(&mut xml).unwrap();
            match change {
                Change::Prefix => {
                    xml = xml
                        .replace("xmlns:r=", "xmlns:rel=")
                        .replace(" r:id=", " rel:id=");
                    if f.name().ends_with("pivotCacheRecords1.xml") {
                        xml = xml.replace("xmlns=", "xmlns:q=");
                        for tag in ["pivotCacheRecords", "r", "x", "n"] {
                            xml = xml
                                .replace(&format!("<{tag} "), &format!("<q:{tag} "))
                                .replace(&format!("<{tag}>"), &format!("<q:{tag}>"))
                                .replace(&format!("</{tag}>"), &format!("</q:{tag}>"));
                        }
                    }
                }
                Change::Dictionary | Change::Unsynced
                    if f.name().ends_with("pivotCacheDefinition1.xml") =>
                {
                    // 用原表不存在的 S003 换到第 0 槽，若漏改引用就会少一次命中。
                    xml = xml
                        .replace("S001", "swap")
                        .replace("S003", "S001")
                        .replace("swap", "S003");
                }
                Change::Dictionary if f.name().ends_with("pivotCacheRecords1.xml") => {
                    xml = xml.replace(r#"<r><x v="1"/><x v="0"/>"#, r#"<r><x v="1"/><x v="2"/>"#);
                }
                _ => {}
            }
            parts.push((f.name().to_owned(), xml));
        }
        if change == Change::Reverse {
            parts.reverse();
        }
        common::zip(
            &parts
                .iter()
                .map(|(n, x)| (n.as_str(), x.as_str()))
                .collect::<Vec<_>>(),
        )
    }
    fn scan(data: &[u8]) -> Value {
        let dir = tempfile::tempdir_in(".").unwrap();
        let a = dir.path().join("a.xlsx");
        let b = dir.path().join("b.xlsx");
        fs::write(&a, SOURCE).unwrap();
        fs::write(&b, data).unwrap();
        let mut policy: Value =
            serde_json::from_slice(include_bytes!("../../../fixtures/policies/t01.json")).unwrap();
        policy["statistics"] = json!("off");
        policy["automation"]["require_statistics"] = json!(false);
        let policy = Policy::parse(&serde_json::to_vec(&policy).unwrap()).unwrap();
        let result = Session::new(&policy).run(&a, &b, |_| {}).unwrap();
        let summary = SafeReport::from_check(&result).unwrap();
        let mut report: Value = serde_json::from_slice(&summary.to_json().unwrap()).unwrap();
        report.as_object_mut().unwrap().remove("run_id");
        report
    }
    fn records(doc: &Value) -> Option<&Value> {
        doc["findings"]["privacy"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|g| g["evidence"].as_array().unwrap())
            .find(|e| e["unit"] == "record")
    }

    #[test]
    fn package_rewrites_preserve_results_and_bad_references_leave_gaps() {
        let base = scan(BASE);
        assert_eq!(base["exit_code"], 3);
        assert_eq!(records(&base).unwrap()["positions"], 3);
        assert_eq!(records(&base).unwrap()["distinct"], 2);
        for change in [Change::Reverse, Change::Prefix, Change::Dictionary] {
            let mut doc = scan(&changed(change));
            if change == Change::Reverse {
                // 15 个部件反序，核对新位置后还原物理序号再比较整个摘要。
                let item = &mut doc["findings"]["privacy"]["items"][0];
                assert_eq!(item["location"], 11);
                item["location"] = json!(5);
                for e in item["evidence"].as_array_mut().unwrap() {
                    e["part"] = json!(16 - e["part"].as_u64().unwrap());
                }
                item["evidence"]
                    .as_array_mut()
                    .unwrap()
                    .sort_by_key(|e| e["part"].as_u64());
            }
            assert_eq!(doc, base, "{change:?}");
        }
        let renamed = scan(include_bytes!(
            "../../../fixtures/synthetic/m0-06-renamed-parts.xlsx"
        ));
        assert_eq!(renamed, base);
        let stale = scan(&changed(Change::Unsynced));
        assert_eq!(records(&stale).unwrap()["positions"], 2);
        assert_ne!(stale, base);
        let bad = scan(include_bytes!(
            "../../../fixtures/synthetic/m0-06-index-99.xlsx"
        ));
        assert_eq!(bad["exit_code"], 4);
        assert_eq!(bad["coverage"], "partial");
        assert_eq!(records(&bad).unwrap()["lower_bound"], true);
        assert_eq!(records(&bad).unwrap()["positions"], 2);
        let broken = scan(include_bytes!(
            "../../../fixtures/synthetic/m0-06-broken-link.xlsx"
        ));
        assert_eq!(broken["exit_code"], 4);
        assert!(records(&broken).is_none());
        for d in [bad, broken] {
            assert!(d["reasons"]
                .as_array()
                .unwrap()
                .contains(&json!("cache_gap")));
            assert!(d["findings"]["coverage"]["total"].as_u64().unwrap() > 0);
        }
    }
}
