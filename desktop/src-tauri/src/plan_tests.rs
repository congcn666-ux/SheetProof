use super::*;
use serde_json::{json, Value};
use std::path::Path;

fn draft() -> Value {
    json!({
        "source": {"sheet":1, "header":1, "data":"A2:C5"},
        "fields": [{"column":2, "semantic":"identifier"}],
        "statistics": {
            "mode":"verify", "published":{"sheet":1, "header":1, "data":"A2:C3"},
            "rules": {
                "source_group":1,"published_group":1,"group_mode":"exact","exclude_hidden":false,
                "count":{"mode":{"distinct":2},"published":2},
                "money":{"source":3,"published":3,"source_unit":"yuan","published_unit":"yuan"},
                "total":{"row":4,"mode":"global_distinct"}
            }
        }
    })
}
fn run(value: Value) -> Result<(Policy, Summary), Code> {
    let ctl = ScanControl::default();
    let source = SelectedInput::open(
        Path::new("../../fixtures/synthetic/m0-02-source.xlsx"),
        Role::Source,
        &ctl,
    )
    .unwrap();
    let published = SelectedInput::open(
        Path::new("../../fixtures/synthetic/m3-05-exact.xlsx"),
        Role::Published,
        &ctl,
    )
    .unwrap();
    compile(&source, &published, serde_json::from_value(value).unwrap())
}

#[test]
fn four_rows_check_both_count_modes_and_units_without_exporting_keys() {
    let (policy, summary) = run(draft()).unwrap();
    let expected = Policy::parse(include_bytes!("../../../fixtures/policies/t01.json")).unwrap();
    assert_eq!(policy.to_json().unwrap(), expected.to_json().unwrap());
    assert!(summary.description.contains("组内去重"));
    assert!(summary.description.contains("人数全局去重"));
    assert!(!serde_json::to_string(&summary).unwrap().contains("S001"));
    assert_eq!(
        summary.example.as_deref(),
        Some("原表 4 行，2 组，各组人数相加 3 人，全局去重 2 人，金额合计 150.30 元。")
    );
    let mut off = draft();
    off["statistics"] = json!({"mode":"skip"});
    let (policy, summary) = run(off).unwrap();
    assert_eq!(summary.description, "统计未请求");
    assert!(summary.example.is_none());
    assert!(!policy.statistics_requested());
}

#[test]
fn counting_rows_does_not_label_them_as_people() {
    let mut value = draft();
    value["statistics"]["rules"]["count"]["mode"] = json!("rows");
    value["statistics"]["rules"]["total"]["mode"] = json!("group_sum");
    let summary = run(value).unwrap().1.example.unwrap();
    assert!(summary.contains("各组行数相加 4 行"));
    assert!(!summary.contains("人"));
}

#[test]
fn require_explicit_skip_and_consistent_mapping() {
    let mut value = draft();
    value["statistics"] = json!({"mode":"skip","rules":{}});
    assert!(serde_json::from_value::<Draft>(value).is_err());
    for (key, bad) in [
        ("/statistics/rules/total/row", json!(3)),
        ("/statistics/rules/count/mode", json!("rows")),
        ("/statistics/rules/source_group", json!(2)),
        ("/statistics/rules/money/published", json!(2)),
        ("/statistics/rules/count/published", json!(17)),
        ("/fields", json!([])),
    ] {
        let mut value = draft();
        *value.pointer_mut(key).unwrap() = bad;
        assert!(run(value).is_err(), "{key}");
    }
}
