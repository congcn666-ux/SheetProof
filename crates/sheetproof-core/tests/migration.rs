use sheetproof_core::{
    engine::{Decision, Session},
    policy::{
        migrate_policy_bytes, migrate_policy_file, MigrationAction, MigrationError, Policy,
        CURRENT_POLICY_VERSION,
    },
    report::{
        read_compatible_report, read_compatible_report_file, ReportReadError, SafeReport,
        CURRENT_REPORT_VERSION,
    },
};
use std::{fs, path::Path};

fn legacy_v0_policy_json() -> Vec<u8> {
    let v1: serde_json::Value =
        serde_json::from_slice(include_bytes!("../../../fixtures/policies/t01.json")).unwrap();
    let v0 = serde_json::json!({
        "policy_version": 0,
        "source": v1["source"],
        "prohibited_fields": [
            { "column": 2, "semantic": "identifier" }
        ],
        "statistics": v1["statistics"]
    });
    serde_json::to_vec_pretty(&v0).unwrap()
}

fn normalized_summary(report: &SafeReport) -> serde_json::Value {
    let mut v: serde_json::Value = serde_json::from_slice(&report.to_json().unwrap()).unwrap();
    v.as_object_mut().unwrap().remove("run_id");
    v
}

#[test]
fn migrate_v0_policy_preserves_semantics_and_leaves_input_file_untouched() {
    let dir = tempfile::tempdir_in(".").unwrap();
    let legacy_path = dir.path().join("legacy-v0.policy.json");
    let raw = legacy_v0_policy_json();
    fs::write(&legacy_path, &raw).unwrap();

    let migrated = migrate_policy_file(&legacy_path).unwrap();
    assert_eq!(migrated.from_version, 0);
    assert_eq!(migrated.to_version, CURRENT_POLICY_VERSION);
    assert!(migrated
        .changes
        .iter()
        .any(|c| c.path == "policy_version" && c.action == MigrationAction::UpgradedVersion));
    assert!(migrated
        .changes
        .iter()
        .any(|c| c.path == "prohibited" && c.action == MigrationAction::Renamed));
    assert!(migrated
        .changes
        .iter()
        .any(|c| c.path == "automation" && c.action == MigrationAction::AddedDefault));

    // 原输入模板文件逐字节未改写
    assert_eq!(fs::read(&legacy_path).unwrap(), raw);

    // 迁移后规则与原生 v1 t01.json 执行结果语义完全一致
    let native_v1 = Policy::parse(include_bytes!("../../../fixtures/policies/t01.json")).unwrap();
    let root = Path::new("../../fixtures/synthetic");
    let src = root.join("m0-02-source.xlsx");
    let dst = root.join("m3-05-exact.xlsx");
    let r_migrated = SafeReport::from_check(
        &Session::new(&migrated.policy)
            .run(&src, &dst, |_| {})
            .unwrap(),
    )
    .unwrap();
    let r_native =
        SafeReport::from_check(&Session::new(&native_v1).run(&src, &dst, |_| {}).unwrap()).unwrap();
    assert_eq!(r_migrated.exit_code(), 0);
    assert_eq!(
        normalized_summary(&r_migrated),
        normalized_summary(&r_native)
    );
}

#[test]
fn v1_policy_passthrough_and_unknown_major_versions_rejected() {
    let v1_bytes = include_bytes!("../../../fixtures/policies/t01.json");
    let pass = migrate_policy_bytes(v1_bytes).unwrap();
    assert_eq!(pass.from_version, 1);
    assert_eq!(pass.to_version, 1);
    assert!(pass.changes.is_empty());

    // 未知主版本必须受控拒绝
    let mut future: serde_json::Value = serde_json::from_slice(v1_bytes).unwrap();
    future["policy_version"] = serde_json::json!(2);
    assert_eq!(
        migrate_policy_bytes(&serde_json::to_vec(&future).unwrap()).err(),
        Some(MigrationError::UnsupportedVersion(2))
    );

    future["policy_version"] = serde_json::json!(99);
    assert_eq!(
        migrate_policy_bytes(&serde_json::to_vec(&future).unwrap()).err(),
        Some(MigrationError::UnsupportedVersion(99))
    );

    // 缺少版本号必须拒绝
    future.as_object_mut().unwrap().remove("policy_version");
    assert_eq!(
        migrate_policy_bytes(&serde_json::to_vec(&future).unwrap()).err(),
        Some(MigrationError::MissingVersion)
    );

    // 旧版中夹带禁止字段（本机路径/原值）必须拒绝
    let mut poisoned: serde_json::Value = serde_json::from_slice(&legacy_v0_policy_json()).unwrap();
    poisoned["source_path"] = serde_json::json!("C:\\secret\\raw.xlsx");
    assert_eq!(
        migrate_policy_bytes(&serde_json::to_vec(&poisoned).unwrap()).err(),
        Some(MigrationError::Malformed)
    );
}

#[test]
fn compatible_report_reads_v1_and_v0_and_rejects_unknown_or_contradictory_reports() {
    let policy = Policy::parse(include_bytes!("../../../fixtures/policies/t01.json")).unwrap();
    let root = Path::new("../../fixtures/synthetic");
    let safe = SafeReport::from_check(
        &Session::new(&policy)
            .run(
                &root.join("m0-02-source.xlsx"),
                &root.join("m3-05-exact.xlsx"),
                |_| {},
            )
            .unwrap(),
    )
    .unwrap();
    let v1_json = safe.to_json().unwrap();
    let read_v1 = read_compatible_report(&v1_json).unwrap();
    assert_eq!(read_v1.original_version, CURRENT_REPORT_VERSION);
    assert!(!read_v1.migrated);
    assert_eq!(read_v1.exit_code, 0);
    assert_eq!(read_v1.decision, Decision::Clear);

    // 旧版 v0 报告兼容读取且不改写磁盘原文件
    let dir = tempfile::tempdir_in(".").unwrap();
    let legacy_report = dir.path().join("legacy-v0.report.json");
    let v0_bytes = serde_json::to_vec_pretty(&serde_json::json!({
        "report_version": 0,
        "engine_version": "0.0.9",
        "run_id": "legacy-run-001",
        "exit_code": 1,
        "execution": "complete",
        "privacy": "matched",
        "statistics": "not_requested",
        "coverage": "checked",
        "verdict": "fix",
        "reasons": ["matched"]
    }))
    .unwrap();
    fs::write(&legacy_report, &v0_bytes).unwrap();
    let read_v0 = read_compatible_report_file(&legacy_report).unwrap();
    assert_eq!(read_v0.original_version, 0);
    assert!(read_v0.migrated);
    assert_eq!(read_v0.decision, Decision::Fix);
    assert_eq!(fs::read(&legacy_report).unwrap(), v0_bytes);

    // 未知报告主版本受控拒绝
    let mut future: serde_json::Value = serde_json::from_slice(&v1_json).unwrap();
    future["report_version"] = serde_json::json!(2);
    assert_eq!(
        read_compatible_report(&serde_json::to_vec(&future).unwrap()).err(),
        Some(ReportReadError::UnsupportedVersion(2))
    );

    // 矛盾契约（exit_code=0 却 decision=fix）受控拒绝
    let mut forged: serde_json::Value = serde_json::from_slice(&v1_json).unwrap();
    forged["decision"] = serde_json::json!("fix");
    assert_eq!(
        read_compatible_report(&serde_json::to_vec(&forged).unwrap()).err(),
        Some(ReportReadError::InvalidContract)
    );
}
