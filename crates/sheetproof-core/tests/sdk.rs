use sheetproof_core::{
    engine::{Decision, Stage},
    sdk::{CancellationHandle, Client, SdkError},
};
use std::{path::Path, process::Command};

fn normalize(bytes: &[u8]) -> serde_json::Value {
    let mut v: serde_json::Value = serde_json::from_slice(bytes).unwrap();
    v.as_object_mut().unwrap().remove("run_id");
    v
}

#[test]
fn sdk_success_cancel_and_error_paths_match_cli() {
    let client = Client::new();
    let root = Path::new("../../fixtures/synthetic");
    let src = root.join("m0-02-source.xlsx");
    let dst = root.join("m3-05-exact.xlsx");
    let policy_path = Path::new("../../fixtures/policies/t01.json");

    // 1) 探测 + 验证 + 成功路径，与 CLI 逐字段一致
    let cancel = CancellationHandle::new();
    let inspection = client.inspect(&src, &dst, &cancel).unwrap();
    assert!(!inspection.incomplete);
    assert_eq!(inspection.source.sheets.len(), 1);
    assert_eq!(inspection.published.sheets.len(), 1);

    let policy = client.load_policy(policy_path).unwrap();
    client.validate_policy(&src, &dst, &policy).unwrap();

    let mut stages = Vec::new();
    let outcome = client
        .check_with_policy_file(&src, &dst, policy_path, &cancel, |p| stages.push(p.stage))
        .unwrap();
    assert_eq!(outcome.exit_code, 0);
    assert_eq!(outcome.decision, Decision::Clear);
    assert!(stages.contains(&Stage::Preflight));
    assert!(stages.contains(&Stage::Privacy));
    assert!(stages.contains(&Stage::Statistics));
    assert!(stages.contains(&Stage::Recheck));

    let cli_exe = Path::new("../../target/debug/sheetproof.exe");
    if cli_exe.exists() {
        let cli_out = Command::new(cli_exe)
            .args([
                "check",
                "--source",
                src.to_str().unwrap(),
                "--published",
                dst.to_str().unwrap(),
                "--policy",
                policy_path.to_str().unwrap(),
            ])
            .output()
            .unwrap();
        assert_eq!(cli_out.status.code(), Some(0));
        assert_eq!(
            normalize(&outcome.summary_json().unwrap()),
            normalize(&cli_out.stdout)
        );
    }

    // 2) 中途取消路径返回 Cancelled（退出码 5，与 CLI 一致）
    let mid_cancel = CancellationHandle::new();
    let trigger = mid_cancel.clone();
    let err = client
        .check(&src, &dst, &policy, &mid_cancel, |p| {
            if p.stage == Stage::Source {
                trigger.cancel();
            }
        })
        .err()
        .unwrap();
    assert!(matches!(err, SdkError::Cancelled));
    assert_eq!(err.exit_code(), 5);

    // 3) 错误路径（同文件拒绝，退出码 2，与 CLI 一致）
    let same_err = client
        .check(&src, &src, &policy, &CancellationHandle::new(), |_| {})
        .err()
        .unwrap();
    assert_eq!(same_err.exit_code(), 2);
}
