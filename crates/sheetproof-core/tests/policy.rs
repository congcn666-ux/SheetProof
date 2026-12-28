use serde_json::{json, Value};
use sheetproof_core::policy::{Policy, PolicyError};
const SAMPLE: &[u8] = include_bytes!("../../../fixtures/policies/t01.json");
fn sample() -> Value {
    serde_json::from_slice(SAMPLE).unwrap()
}
fn parse(doc: &Value) -> Result<Policy, PolicyError> {
    Policy::parse(&serde_json::to_vec(doc).unwrap())
}
#[cfg(windows)]
#[test]
fn file_recheck_ignores_formatting_but_requires_the_same_valid_rules() {
    use std::fs;
    let tmp = tempfile::tempdir_in(".").unwrap();
    let path = tmp.path().join("rules.json");
    fs::write(&path, SAMPLE).unwrap();
    let policy = Policy::open(&path).unwrap();
    let mut doc = sample();
    fs::write(&path, doc.to_string()).unwrap();
    assert_eq!(policy.recheck(&path), Ok(()));
    doc["prohibited"][0]["semantic"] = json!("text");
    assert!(parse(&doc).is_ok());
    fs::write(&path, doc.to_string()).unwrap();
    assert_eq!(policy.recheck(&path), Err(PolicyError::InputChanged));
    fs::write(&path, b"{").unwrap();
    assert_eq!(policy.recheck(&path), Err(PolicyError::InputChanged));
    fs::rename(&path, tmp.path().join("moved.json")).unwrap();
    assert_eq!(policy.recheck(&path), Err(PolicyError::InputChanged));
}

#[test]
fn strict_round_trip_and_budget() {
    let mut doc = sample();
    doc["automation"]["budget"]["timeout_seconds"] = json!(20);
    let p = parse(&doc).unwrap();
    assert_eq!(p.budget().timeout.as_secs(), 20);
    assert_eq!(
        serde_json::from_slice::<Value>(&p.to_json().unwrap()).unwrap(),
        doc
    );
    assert!(p.statistics_requested());
    doc["statistics"] = json!("off");
    assert_eq!(parse(&doc).err(), Some(PolicyError::StatisticsRequired));
    doc["automation"]["require_statistics"] = json!(false);
    assert!(!parse(&doc).unwrap().statistics_requested());
}
#[test]
fn reject_untrusted_rules_without_echo() {
    for (pointer, value) in [
        ("/policy_version", json!(2)),
        ("/normalization_version", json!(0)),
        ("/prohibited", json!([])),
        ("/prohibited/0/column", json!(4)),
        ("/prohibited/0/matching", json!("skip")),
        ("/prohibited/0/exclude", json!(["secret_marker"])),
        ("/source/data", json!("A1:C2")),
        ("/source/headers/1/column", json!(1)),
        ("/statistics/verify/count/mode", json!({"distinct":0})),
        ("/statistics/verify/total/row", json!(3)),
        ("/statistics/verify/money/source_unit", json!("guess")),
        ("/automation/budget", json!({"version":1,"entries":0})),
        (
            "/automation/budget",
            json!({"version":1,"timeout_seconds":121}),
        ),
        ("/automation/privacy", json!("skip")),
    ] {
        let mut d = sample();
        *d.pointer_mut(pointer).unwrap() = value;
        let e = parse(&d).err().unwrap_or_else(|| panic!("{pointer}"));
        assert!(!e.to_string().contains("secret_marker"));
    }
    let mut d = sample();
    d["statistics"]["verify"]["monye"] = json!("secret_marker");
    assert!(parse(&d).is_err());
    let duplicate =
        String::from_utf8(SAMPLE.to_vec())
            .unwrap()
            .replacen('{', "{\"policy_version\":1,", 1);
    assert!(Policy::parse(duplicate.as_bytes()).is_err());
    assert!(Policy::parse(&vec![b' '; (1 << 20) + 1]).is_err());
}

#[test]
fn serde_alternate_shapes_cannot_bypass_the_contract() {
    for value in [
        json!([2, "identifier", "semantic_v1", []]),
        json!({"column":2,"semantic":{"identifier":null},"matching":"semantic_v1","exclude":[]}),
    ] {
        let mut d = sample();
        d["prohibited"][0] = value;
        assert!(parse(&d).is_err());
    }
    let mut d = sample();
    d["statistics"]["verify"]["money"] = Value::Null;
    assert!(parse(&d).is_err());
}

mod common;
use sheetproof_core::{
    engine::{Code, Role, ScanControl},
    package::Package,
    spreadsheet::Binding,
};
use std::{io::Cursor, path::Path};
const SRC: &[u8] = include_bytes!("../../../fixtures/synthetic/m0-02-source.xlsx");
const DST: &[u8] = include_bytes!("../../../fixtures/synthetic/m3-05-exact.xlsx");
fn bind(p: &Policy, role: Role, data: &[u8]) -> Result<Option<Binding>, Code> {
    let ctl = ScanControl::new(p.budget());
    let mut w = Package::open(Cursor::new(data), Path::new("a.xlsx"), role, &ctl)
        .unwrap()
        .workbook()
        .unwrap();
    let cat = w.catalog().unwrap();
    p.bind(&mut w, &cat).map_err(|e| e.code)
}
#[test]
fn desktop_policy_matches_cli_and_rejects_conflicting_columns() {
    use sheetproof_core::{privacy::Semantic, stats::*};
    let cli = Policy::parse(SAMPLE).unwrap();
    let a = bind(&cli, Role::Source, SRC).unwrap().unwrap();
    let b = bind(&cli, Role::Published, DST).unwrap().unwrap();
    let fields = [(2, Semantic::Identifier)];
    let mut rules = Rules {
        source_group: 1,
        published_group: 1,
        count: Some(Count {
            mode: CountMode::Distinct(2),
            published: 2,
        }),
        money: Some(Money {
            source: 3,
            published: 3,
            source_unit: Currency::Yuan,
            published_unit: Currency::Yuan,
        }),
        total: Some(Total {
            row: 4,
            mode: TotalMode::GlobalDistinct,
        }),
        ..Default::default()
    };
    let desktop = Policy::from_bindings(&a, &fields, Some((&b, rules))).unwrap();
    assert_eq!(desktop.to_json().unwrap(), cli.to_json().unwrap());
    let off = Policy::from_bindings(&a, &fields, None).unwrap();
    assert!(!off.statistics_requested());
    assert_eq!(off.plan(&a, None).unwrap().summary(), "统计未请求");
    assert!(Policy::from_bindings(&b, &fields, None).is_err());
    assert!(Policy::from_bindings(&a, &[], None).is_err());
    rules.published_group = 2;
    assert_eq!(
        Policy::from_bindings(&a, &fields, Some((&b, rules))).err(),
        Some(PolicyError::InvalidStatistics)
    );
}

#[test]
fn both_roles_must_match_and_off_needs_no_published_range() {
    let p = parse(&sample()).unwrap();
    let s = bind(&p, Role::Source, SRC).unwrap().unwrap();
    let d = bind(&p, Role::Published, DST).unwrap();
    assert!(p
        .plan(&s, d.as_ref())
        .unwrap()
        .summary()
        .contains("全局去重"));
    assert_eq!(p.fields()[0].column, 2);
    assert!(p.plan(&s, None).is_err());
    for (key, role, data) in [
        ("/source/sheet_name", Role::Source, SRC),
        ("/source/headers/0/title", Role::Source, SRC),
        (
            "/statistics/verify/published/headers/2/title",
            Role::Published,
            DST,
        ),
    ] {
        let mut doc = sample();
        *doc.pointer_mut(key).unwrap() = json!("changed");
        assert_eq!(
            bind(&parse(&doc).unwrap(), role, data).err(),
            Some(Code::BindingChanged)
        );
    }
    let mut doc = sample();
    doc["statistics"] = json!("off");
    doc["automation"]["require_statistics"] = json!(false);
    let p = parse(&doc).unwrap();
    assert!(bind(&p, Role::Published, DST).unwrap().is_none());
    assert_eq!(p.plan(&s, None).unwrap().summary(), "统计未请求");
}

#[test]
fn row_four_duplicate_titles_detect_inserted_column() {
    let mut doc = sample();
    doc["statistics"] = json!("off");
    doc["automation"]["require_statistics"] = json!(false);
    doc["source"]["header_row"] = json!(4);
    doc["source"]["data"] = json!("A5:B5");
    doc["source"]["headers"] = json!([{"column":1,"title":"学号"},{"column":2,"title":"学号"}]);
    let p = parse(&doc).unwrap();
    let data = |extra: &str| {
        let xml = format!(
            r#"<worksheet xmlns="{}"><sheetData><row r="4"><c t="str"><v>学号</v></c>{extra}<c t="str"><v>学号</v></c></row><row r="5"><c/><c t="str"><v>S001</v></c></row></sheetData></worksheet>"#,
            common::MAIN
        );
        common::sheets(
            r#"<sheet name="获奖明细" sheetId="1" r:id="s"/>"#,
            &common::link("s", "worksheet", "../a.xml"),
            &[("a.xml", &xml)],
        )
    };
    let b = bind(&p, Role::Source, &data("")).unwrap().unwrap();
    assert_eq!(b.selected()[0].column, 2);
    assert_eq!(
        bind(&p, Role::Source, &data(r#"<c t="str"><v>学号</v></c>"#)).err(),
        Some(Code::BindingChanged)
    );
}
