#![cfg(windows)]
// 固定期望只由手算真值及已审查的包清单推导。禁止从实际运行结果重录。
use serde_json::{json, Value};
use sheetproof_core::{engine::Session, policy::Policy, report::SafeReport};
use std::{fs, path::Path, process::Command};

fn page(items: Vec<Value>) -> Value {
    json!({"items":items,"total":items.len(),"truncated":false})
}
fn area(end: u32) -> Value {
    json!({"sheet":1,"header_row":1,"columns":[1,2,3],"first_column":1,"last_column":3,"first_row":2,"last_row":end})
}
fn metric(location: &str, known: bool) -> Value {
    json!({"location":location,"group":null,"count":1,
        "metric":if known{"people"}else{"amount"},
        "rule":if known{"STAT-TOTAL"}else{"COVER-READ"},
        "kind":if known{"different"}else{"unknown"}})
}

#[derive(Clone, Copy, Debug)]
enum Case {
    Exact,
    GroupSum,
    Hidden,
    Precision,
    Invalid,
}
fn expected(case: Case) -> Value {
    // T12-FOURROWS。甲乙两组分别为 2、1 人，全局去重 2 人。S-M3-05-exact 修正 C4。
    let mut doc = json!({
        "engine_version":"0.1.0","report_version":1,"budget_version":1,"policy_version":1,
        "exit_code":0,"execution":"complete","privacy":"no_match","statistics":"equal",
        "coverage":"checked","decision":"clear","reasons":[],"diagnostics":[],
        "scope":{"source":area(5),"published":area(3),"privacy_scope":"all_supported",
            "fields":[{"id":1,"column":2,"semantic":"identifier"}]},
        "findings":{"privacy":page(vec![]),"statistics":page(vec![]),"coverage":page(vec![])}
    });
    match case {
        Case::Exact => {}
        Case::GroupSum => {
            // 若总计改为组内人数相加，原表与公示分组合计均为 3，总计行仍为 2。
            doc["exit_code"] = json!(1);
            doc["statistics"] = json!("different");
            doc["decision"] = json!("fix");
            doc["reasons"] = json!(["difference"]);
            doc["findings"]["statistics"] =
                page(vec![metric("declared", true), metric("internal", true)]);
        }
        Case::Hidden => {
            // S-M0-03-hidden，ZIP 顺序 5 为隐藏表、13 为缓存定义、14 为直接值记录。
            // B2:B5 和记录各有四个位置、两个不同的短值，只需复核。
            doc["exit_code"] = json!(3);
            doc["privacy"] = json!("suspected");
            doc["statistics"] = json!("not_requested");
            doc["decision"] = json!("review");
            // 两个透视部件的 extLst 含布局及缓存版本扩展，超出设置白名单。
            doc["execution"] = json!("partial");
            doc["coverage"] = json!("unsupported");
            doc["reasons"] = json!(["suspected", "unsupported"]);
            doc["findings"]["coverage"] = page(
                [10, 13]
                    .into_iter()
                    .map(|part| {
                        json!({
                            "rule":"COVER-OBJECT","object":"extension","part":part,"field":null
                        })
                    })
                    .collect(),
            );
            doc["scope"]["published"] = Value::Null;
            // 关闭统计后仍限定同一数据范围，原表只选禁发列 B。
            doc["scope"]["source"]["columns"] = json!([2]);
            let cells: Vec<_> = (2..=5)
                .map(|r| json!({"sheet":1,"row":r,"column":2}))
                .collect();
            let finding = |location: u32, part: u32, unit: &str, examples: Vec<Value>| {
                json!({
                    "rule":"REVIEW-VALUE","field":1,"location":location,
                    "evidence":[{"part":part,"unit":unit,"positions":4,"distinct":2,
                        "lower_bound":false,"truncated":false,"cells":examples}]
                })
            };
            doc["findings"]["privacy"] = page(vec![
                finding(5, 5, "cell", cells),
                finding(13, 14, "record", vec![]),
            ]);
        }
        Case::Precision => {
            // S-M0-02-published 的 C4 超出分精度。两次涉及总计行的金额比较均不可判定。
            doc["exit_code"] = json!(4);
            doc["execution"] = json!("partial");
            doc["statistics"] = json!("incomplete");
            doc["decision"] = json!("review");
            doc["reasons"] = json!(["metric_gap"]);
            doc["findings"]["statistics"] =
                page(vec![metric("declared", false), metric("internal", false)]);
        }
        Case::Invalid => {
            return json!({"engine_version":"0.1.0","report_version":1,"budget_version":null,"policy_version":null,
                "exit_code":2,"execution":"failed","privacy":"unknown","statistics":"incomplete",
                "coverage":"not_applicable","decision":"retry","reasons":["failure"],
                "diagnostics":[{"role":"policy","code":"version"}],"scope":null,"findings":null});
        }
    }
    doc
}

// 独立核对本次 stdout、退出状态和磁盘报告，先验身份再忽略随机编号比较语义。
fn matches_expected(case: Case, code: Option<i32>, stdout: &[u8], file: Option<&[u8]>) -> bool {
    if file != Some(stdout) {
        return false;
    }
    let Ok(mut doc) = serde_json::from_slice::<Value>(stdout) else {
        return false;
    };
    let Some(Value::String(id)) = doc.as_object_mut().and_then(|o| o.remove("run_id")) else {
        return false;
    };
    id.len() == 32
        && id
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        && code == doc["exit_code"].as_i64().map(|v| v as i32)
        && doc == expected(case)
}

#[test]
fn core_and_cli_match_independent_expectations_twice() {
    let dir = tempfile::tempdir_in(".").unwrap();
    let root = Path::new("../../fixtures/synthetic");
    let source = root.join("m0-02-source.xlsx");
    let path = dir.path().join("policy.json");
    for case in [
        Case::Exact,
        Case::GroupSum,
        Case::Invalid,
        Case::Hidden,
        Case::Precision,
    ] {
        let mut p: Value =
            serde_json::from_slice(include_bytes!("../../../fixtures/policies/t01.json")).unwrap();
        let published = root.join(match case {
            Case::GroupSum => {
                p["statistics"]["verify"]["total"]["mode"] = json!("group_sum");
                "m3-05-exact.xlsx"
            }
            Case::Invalid => {
                p["policy_version"] = json!(99);
                "m3-05-exact.xlsx"
            }
            Case::Hidden => {
                p["statistics"] = json!("off");
                p["automation"]["require_statistics"] = json!(false);
                "m0-03-pivot-hidden.xlsx"
            }
            Case::Precision => "m0-02-published.xlsx",
            Case::Exact => "m3-05-exact.xlsx",
        });
        fs::write(&path, p.to_string()).unwrap();
        let mut previous = None;
        for i in 0..2 {
            let result = match Policy::open(&path) {
                Ok(policy) => SafeReport::from_check(
                    &Session::new(&policy)
                        .run(&source, &published, |_| {})
                        .unwrap(),
                )
                .unwrap(),
                Err(e) => SafeReport::policy_error(e).unwrap(),
            };
            let mut core: Value = serde_json::from_slice(&result.to_json().unwrap()).unwrap();
            core.as_object_mut().unwrap().remove("run_id").unwrap();
            assert_eq!(core, expected(case), "{case:?}");
            let target = dir.path().join(format!("{case:?}-{i}.json"));
            let output = Command::new(env!("CARGO_BIN_EXE_sheetproof"))
                .arg("check")
                .arg("--source")
                .arg(&source)
                .arg("--published")
                .arg(&published)
                .arg("--policy")
                .arg(&path)
                .arg("--report")
                .arg(&target)
                .output()
                .unwrap();
            let code = output.status.code();
            let bytes = fs::read(&target).unwrap();
            assert!(
                matches_expected(case, code, &output.stdout, Some(&bytes)),
                "{case:?}"
            );
            // 第二轮使用上一轮同语义报告也必须拒绝。
            assert!(!matches_expected(
                case,
                code,
                &output.stdout,
                previous.as_deref()
            ));
            previous = Some(bytes);
        }
    }
}

#[test]
fn changed_counts_coverage_severity_and_versions_are_blocked() {
    for (at, change) in [
        ("/findings/privacy/items/0/evidence/0/positions", json!(3)),
        ("/coverage", json!("partial")),
        ("/decision", json!("clear")),
        ("/findings/privacy/items/0/rule", json!("PRIV-CELL")),
        ("/report_version", json!(2)),
        ("/run_id", Value::Null),
    ] {
        let mut doc = expected(Case::Hidden);
        doc["run_id"] = json!("1234567890abcdef1234567890abcdef");
        let valid = serde_json::to_vec(&doc).unwrap();
        assert!(matches_expected(
            Case::Hidden,
            Some(3),
            &valid,
            Some(&valid)
        ));
        assert!(!matches_expected(
            Case::Hidden,
            Some(0),
            &valid,
            Some(&valid)
        ));
        *doc.pointer_mut(at).unwrap() = change;
        let bad = serde_json::to_vec(&doc).unwrap();
        assert!(!matches_expected(Case::Hidden, Some(3), &bad, Some(&bad)));
    }
}
