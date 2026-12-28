#![cfg(windows)]
//! M6-03：对照设计 11.2 逐项验证全部资源上限、取消、只读字节不变、
//! 已有文件/输入别名保护以及任务结束后无句柄占用。
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sheetproof_core::{
    engine::{Code, Decision, Execution, Session},
    policy::Policy,
    report::SafeReport,
};
use std::{
    fs::{self, File},
    os::windows::fs::OpenOptionsExt,
    path::Path,
};

fn sha256(path: &Path) -> [u8; 32] {
    Sha256::digest(fs::read(path).unwrap()).into()
}

fn assert_unlocked(path: &Path) {
    // share_mode(0) 仅在当前没有任何未释放句柄时才能成功打开。
    File::options().read(true).share_mode(0).open(path).unwrap();
}

#[test]
fn every_design_11_2_budget_limit_fails_closed_without_mutating_or_locking_inputs() {
    let dir = tempfile::tempdir_in(".").unwrap();
    let src = dir.path().join("source.xlsx");
    let dst = dir.path().join("published.xlsx");
    fs::write(
        &src,
        include_bytes!("../../../fixtures/synthetic/m0-02-source.xlsx"),
    )
    .unwrap();
    fs::write(
        &dst,
        include_bytes!("../../../fixtures/synthetic/m3-05-exact.xlsx"),
    )
    .unwrap();

    let src_hash = sha256(&src);
    let dst_hash = sha256(&dst);
    let base: Value =
        serde_json::from_slice(include_bytes!("../../../fixtures/policies/t01.json")).unwrap();

    // 逐项收紧设计 11.2 中的每一项预算：全部必须受控停止、退出码 4、绝不输出通过/clear，且不留句柄占用。
    let cases: &[(&str, u64, Code)] = &[
        ("input_bytes", 128, Code::InputTooLarge),
        ("entries", 2, Code::TooManyEntries),
        ("part_bytes", 64, Code::PartLimit),
        ("expanded_bytes", 512, Code::ExpandedLimit),
        ("work_bytes", 512, Code::WorkLimit),
        ("xml_depth", 2, Code::XmlDepth),
        ("text_bytes", 2, Code::TextLimit),
        ("event_bytes", 16, Code::EventLimit),
        ("xml_events", 5, Code::EventLimit),
        ("index_bytes", 64, Code::IndexBudget),
    ];

    for &(field, limit, expected_code) in cases {
        let mut doc = base.clone();
        doc["automation"]["budget"][field] = json!(limit);
        let policy = Policy::parse(&serde_json::to_vec(&doc).unwrap()).unwrap();
        let err = Session::new(&policy)
            .run(&src, &dst, |_| {})
            .err()
            .unwrap_or_else(|| panic!("budget {field}={limit} must fail closed"));
        assert_eq!(err.code, expected_code, "budget {field}={limit}");

        let safe = SafeReport::failed(err).unwrap();
        assert_eq!(safe.exit_code(), 4, "budget {field}={limit}");
        let report_json: Value = serde_json::from_slice(&safe.to_json().unwrap()).unwrap();
        assert_eq!(report_json["execution"], json!(Execution::Failed));
        assert_ne!(report_json["decision"], json!(Decision::Clear));
        assert_eq!(sha256(&src), src_hash, "source modified on {field}");
        assert_eq!(sha256(&dst), dst_hash, "published modified on {field}");
        assert_unlocked(&src);
        assert_unlocked(&dst);
    }

    // 预设取消：受控中止（exit 5），绝不输出通过且释放全部句柄。
    let policy = Policy::parse(&serde_json::to_vec(&base).unwrap()).unwrap();
    let session = Session::new(&policy);
    session.cancellation().cancel();
    let cancelled = session.run(&src, &dst, |_| {}).err().unwrap();
    assert_eq!(cancelled.code, Code::Cancelled);
    let safe_cancel = SafeReport::failed(cancelled).unwrap();
    assert_eq!(safe_cancel.exit_code(), 5);
    assert_eq!(sha256(&src), src_hash);
    assert_eq!(sha256(&dst), dst_hash);
    assert_unlocked(&src);
    assert_unlocked(&dst);
}

#[test]
fn alias_hardlink_existing_target_and_invalid_export_paths_never_overwrite() {
    let dir = tempfile::tempdir_in(".").unwrap();
    let src = dir.path().join("source.xlsx");
    let dst = dir.path().join("published.xlsx");
    let hardlink = dir.path().join("alias-report.json");
    let existing = dir.path().join("already-here.json");
    fs::write(
        &src,
        include_bytes!("../../../fixtures/synthetic/m0-02-source.xlsx"),
    )
    .unwrap();
    fs::write(
        &dst,
        include_bytes!("../../../fixtures/synthetic/m3-05-exact.xlsx"),
    )
    .unwrap();
    fs::hard_link(&dst, &hardlink).unwrap();
    fs::write(&existing, b"{\"preserve\":true}\n").unwrap();

    let policy = Policy::parse(include_bytes!("../../../fixtures/policies/t01.json")).unwrap();
    let report = Session::new(&policy).run(&src, &dst, |_| {}).unwrap();
    let safe = SafeReport::from_check(&report).unwrap();
    let inputs = [src.as_path(), dst.as_path()];

    for protected in [
        &src,
        &dst,
        &hardlink,
        &existing,
        &dir.path().join("PUBLISHED.XLSX"),
    ] {
        let before = sha256(protected);
        assert!(safe.write_new(protected, &inputs).is_err());
        assert_eq!(sha256(protected), before);
    }
    for bad_name in ["CON.json", "NUL.json", "sub/missing/out.json", "a:b.json"] {
        assert!(safe.write_new(&dir.path().join(bad_name), &inputs).is_err());
    }
    assert_unlocked(&src);
    assert_unlocked(&dst);
    // 确认没有残留临时文件
    assert_eq!(
        fs::read_dir(dir.path())
            .unwrap()
            .filter(|e| e
                .as_ref()
                .ok()
                .is_some_and(|x| x.file_name().to_string_lossy().ends_with(".tmp")))
            .count(),
        0
    );
}
