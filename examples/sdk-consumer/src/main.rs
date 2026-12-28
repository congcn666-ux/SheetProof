//! 脱离 GUI/Tauri 的独立外部 SDK 调用示例（X1-03）。
use sheetproof_core::{
    engine::{Decision, Stage},
    sdk::{CancellationHandle, Client, SdkError},
};
use std::path::Path;

fn main() {
    let client = Client::new();
    let root = Path::new("../../fixtures/synthetic");
    let src = root.join("m0-02-source.xlsx");
    let dst = root.join("m3-05-exact.xlsx");
    let policy_path = Path::new("../../fixtures/policies/t01.json");

    // 1. 探测与规则验证 + 完整核验（成功路径 -> exit 0）
    let cancel = CancellationHandle::new();
    let inspection = client.inspect(&src, &dst, &cancel).expect("inspect failed");
    assert!(!inspection.incomplete);

    let policy = client.load_policy(policy_path).expect("load policy failed");
    client
        .validate_policy(&src, &dst, &policy)
        .expect("validate policy failed");

    let mut seen_stages = Vec::new();
    let outcome = client
        .check_with_policy_file(&src, &dst, policy_path, &cancel, |p| {
            seen_stages.push(p.stage)
        })
        .expect("check failed");
    assert_eq!(outcome.exit_code, 0);
    assert_eq!(outcome.decision, Decision::Clear);
    assert!(seen_stages.contains(&Stage::Recheck));
    let summary_json = outcome.summary_json().expect("summary json failed");
    let parsed: serde_json::Value = serde_json::from_slice(&summary_json).expect("valid json");
    assert_eq!(parsed["exit_code"], 0);

    // 2. 取消路径（-> exit 5）
    let cancel_token = CancellationHandle::new();
    let handle = cancel_token.clone();
    let cancelled = client
        .check(&src, &dst, &policy, &cancel_token, |p| {
            if p.stage == Stage::Source {
                handle.cancel();
            }
        })
        .err()
        .expect("expected cancellation");
    assert!(matches!(cancelled, SdkError::Cancelled));
    assert_eq!(cancelled.exit_code(), 5);

    // 3. 错误路径（同文件拒绝 -> exit 2）
    let rejected = client
        .check(&src, &src, &policy, &CancellationHandle::new(), |_| {})
        .err()
        .expect("expected same-file rejection");
    assert_eq!(rejected.exit_code(), 2);

    println!(
        "SDK_CONSUMER_OK: success_exit={} cancel_exit={} error_exit={} stages={}",
        outcome.exit_code,
        cancelled.exit_code(),
        rejected.exit_code(),
        seen_stages.len()
    );
}
