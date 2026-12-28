#![cfg(windows)]
//! 三端一致性校验（Core ↔ CLI ↔ 真实桌面导出）。
//! 常规测试验证核心对基准规则的稳定性；当设置 `SHEETPROOF_PARITY_DIR` 时，
//! 对照真实桌面隔离测试导出的规则与摘要 JSON，验证三端除独立 `run_id` 外完全一致。
use serde_json::Value;
use sheetproof_core::{engine::Session, policy::Policy, report::SafeReport};
use std::{fs, path::Path};

fn strip_run_id(mut doc: Value) -> Value {
    let run_id = doc
        .as_object_mut()
        .and_then(|m| m.remove("run_id"))
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default();
    assert_eq!(run_id.len(), 32);
    assert!(run_id
        .bytes()
        .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
    doc
}

fn core_summary(source: &Path, published: &Path, policy_path: &Path) -> (u8, Value) {
    let policy = Policy::open(policy_path).unwrap();
    let report = Session::new(&policy)
        .run(source, published, |_| {})
        .unwrap();
    let safe = SafeReport::from_check(&report).unwrap();
    let doc: Value = serde_json::from_slice(&safe.to_json().unwrap()).unwrap();
    (safe.exit_code(), strip_run_id(doc))
}

#[test]
fn core_matches_desktop_and_cli_exports_across_cases() {
    let fixtures = Path::new("../../fixtures/synthetic");
    if let Some(dir) = std::env::var_os("SHEETPROOF_PARITY_DIR") {
        let dir = Path::new(&dir);
        let manifest: Value =
            serde_json::from_slice(&fs::read(dir.join("parity-manifest.json")).unwrap()).unwrap();
        let cases = manifest.as_array().unwrap();
        assert!(cases.len() >= 3);
        for case in cases {
            let label = case["label"].as_str().unwrap();
            let source = fixtures.join(case["source"].as_str().unwrap());
            let published = fixtures.join(case["published"].as_str().unwrap());
            let policy_path = dir.join(case["policy"].as_str().unwrap());
            let desktop_path = dir.join(case["desktop_summary"].as_str().unwrap());
            let cli_path = dir.join(case["cli_summary"].as_str().unwrap());

            let desktop: Value =
                strip_run_id(serde_json::from_slice(&fs::read(&desktop_path).unwrap()).unwrap());
            let cli: Value =
                strip_run_id(serde_json::from_slice(&fs::read(&cli_path).unwrap()).unwrap());
            let (core_exit, core) = core_summary(&source, &published, &policy_path);

            assert_eq!(
                core_exit,
                desktop["exit_code"].as_u64().unwrap() as u8,
                "{label}"
            );
            assert_eq!(core, desktop, "core vs desktop mismatch on {label}");
            assert_eq!(core, cli, "core vs cli mismatch on {label}");
        }
        return;
    }

    // 默认独立回归：验证核心对基准策略产出的退出码与外发摘要结构稳定。
    let policy_path = Path::new("../../fixtures/policies/t01.json");
    let (exit, doc) = core_summary(
        &fixtures.join("m0-02-source.xlsx"),
        &fixtures.join("m3-05-exact.xlsx"),
        policy_path,
    );
    assert_eq!(exit, 0);
    assert_eq!(doc["privacy"], "no_match");
    assert_eq!(doc["statistics"], "equal");
    assert_eq!(doc["decision"], "clear");
}
