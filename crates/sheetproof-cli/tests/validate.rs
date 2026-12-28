#![cfg(windows)]
use serde_json::{json, Value};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

const SAMPLE: &[u8] = include_bytes!("../../../fixtures/policies/t01.json");
fn run(policy: &Path) -> Output {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/synthetic");
    let out = Command::new(env!("CARGO_BIN_EXE_sheetproof"))
        .arg("validate-policy")
        .arg("--source")
        .arg(root.join("m0-02-source.xlsx"))
        .arg("--published")
        .arg(root.join("m3-05-exact.xlsx"))
        .arg("--policy")
        .arg(policy)
        .output()
        .unwrap();
    for part in [&out.stdout, &out.stderr] {
        let msg = String::from_utf8_lossy(part);
        for marker in ["S001", "学号", "MARKER", "公示", "获奖明细", "fixtures"] {
            assert!(!msg.contains(marker))
        }
    }
    out
}
#[test]
fn actual_files_validate_without_claiming_a_scan() {
    let tmp = tempfile::tempdir_in(".").unwrap();
    let p = tmp.path().join("MARKER.json");
    fs::write(&p, SAMPLE).unwrap();
    let out = run(&p);
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stderr.is_empty());
    assert_eq!(
        serde_json::from_slice::<Value>(&out.stdout).unwrap(),
        json!({
            "operation":"validate-policy","policy_version":1,"bindings":"valid","privacy":"not_checked","statistics":"not_checked"
        })
    );
    assert_eq!(fs::read(&p).unwrap(), SAMPLE);
}
#[test]
fn stale_title_invalid_policy_and_unreadable_file_are_distinct() {
    let tmp = tempfile::tempdir_in(".").unwrap();
    let p = tmp.path().join("MARKER.json");
    assert_eq!(run(&p).status.code(), Some(4));
    for (bytes, why) in [
        (
            String::from_utf8(SAMPLE.to_vec())
                .unwrap()
                .replace("学号", "MARKER")
                .into_bytes(),
            "BindingChanged",
        ),
        (br#"{"MARKER":5}"#.to_vec(), "Malformed"),
        (vec![b' '; (1 << 20) + 1], "TooLarge"),
    ] {
        fs::write(&p, &bytes).unwrap();
        let out = run(&p);
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty());
        assert!(String::from_utf8_lossy(&out.stderr).contains(why));
        assert_eq!(fs::read(&p).unwrap(), bytes);
    }
}
