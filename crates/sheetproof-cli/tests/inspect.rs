#![cfg(windows)]
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    process::{Command, Output},
};

fn fixture(file: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/synthetic")
        .join(file)
}

fn run(file: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_sheetproof"))
        .arg("inspect")
        .arg("--source")
        .arg(fixture("m0-02-source.xlsx"))
        .arg("--published")
        .arg(fixture(file))
        .output()
        .unwrap()
}

fn output(file: &str) -> Value {
    let r = run(file);
    assert_eq!(
        r.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&r.stderr)
    );
    assert!(r.stderr.is_empty());
    let raw = String::from_utf8(r.stdout).unwrap();
    for marker in [
        "S001",
        "S002",
        "学院",
        "获奖",
        "公示",
        "明细",
        "透视",
        "学号",
        ".xlsx",
        "sheet1.xml",
        "workbook.xml",
        "pivotCache",
        "passed",
    ] {
        assert!(!raw.contains(marker));
    }
    let doc: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(doc["operation"], "inspect");
    assert_eq!(doc["privacy"], "not_checked");
    assert_eq!(doc["statistics"], "not_checked");
    doc
}

#[test]
fn clean_pair_and_renamed_cache() {
    let doc = output("m0-02-published.xlsx");
    let source = &doc["files"][0];
    assert_eq!(source["role"], "source");
    assert_eq!(source["sheets"][0]["bounds"], "A1:C5");
    assert_eq!(source["sheets"][0]["candidates"][0]["row"], 1);
    let published = &doc["files"][1];
    assert_eq!(published["role"], "published");
    assert_eq!(published["sheets"][0]["bounds"], "A1:C4");
    assert_eq!(published["part_count"], 10);
    let doc = output("m0-06-renamed-parts.xlsx");
    let published = &doc["files"][1];
    assert_eq!(published["sheets"].as_array().unwrap().len(), 2);
    assert_eq!(published["cache_definitions"], 1);
    assert_eq!(published["cache_records_parts"], 1);
    assert_eq!(published["part_count"], 15);
}

#[test]
fn hidden_sheet_and_same_file() {
    let doc = output("m0-03-pivot-hidden.xlsx");
    let sheets = &doc["files"][1]["sheets"];
    assert_eq!(sheets[0]["state"], "hidden");
    assert_eq!(sheets[1]["order"], 2);
    let r = run("m0-02-source.xlsx");
    assert_eq!(r.status.code(), Some(2));
    assert!(r.stdout.is_empty());
    assert!(String::from_utf8(r.stderr).unwrap().contains("SameFile"));
}

#[test]
fn never_echo_bad_path_or_flag() {
    for (name, code) in [
        ("m0-06-dup-entry.xlsx", "DuplicatePart"),
        ("MARKER-missing.xlsx", "ReadFailed"),
    ] {
        let r = run(name);
        assert!(!r.status.success() && r.stdout.is_empty());
        let msg = String::from_utf8(r.stderr).unwrap();
        assert!(msg.contains(code) && !msg.contains("MARKER") && !msg.contains(".xlsx"));
    }
    let r = Command::new(env!("CARGO_BIN_EXE_sheetproof"))
        .args(["inspect", "--MARKER"])
        .output()
        .unwrap();
    assert_eq!(r.status.code(), Some(2));
    assert!(!String::from_utf8(r.stderr).unwrap().contains("MARKER"));
}

#[test]
fn help_is_available_without_paths() {
    for args in [
        vec!["--help"],
        vec!["inspect", "--help"],
        vec!["inspect", "-h"],
        vec!["validate-policy", "--help"],
        vec!["check", "--help"],
    ] {
        let r = Command::new(env!("CARGO_BIN_EXE_sheetproof"))
            .args(args)
            .output()
            .unwrap();
        assert_eq!(r.status.code(), Some(0));
        assert!(r.stderr.is_empty());
        assert!(String::from_utf8(r.stdout).unwrap().contains("只读探测"));
    }
}

#[test]
fn unresolvable_index_returns_partial_preview_without_private_text() {
    use std::{
        fs::File,
        io::{Read, Write},
    };
    use zip::{write::SimpleFileOptions, ZipArchive, ZipWriter};
    let dir = tempfile::tempdir_in(".").unwrap();
    let path = dir.path().join("MARKER.xlsx");
    let mut original =
        ZipArchive::new(File::open(fixture("m0-02-published.xlsx")).unwrap()).unwrap();
    let mut edited = ZipWriter::new(File::create(&path).unwrap());
    for i in 0..original.len() {
        let mut f = original.by_index(i).unwrap();
        edited
            .start_file(f.name(), SimpleFileOptions::default())
            .unwrap();
        let mut bytes = vec![];
        f.read_to_end(&mut bytes).unwrap();
        if f.name() == "xl/worksheets/sheet1.xml" {
            bytes = String::from_utf8(bytes)
                .unwrap()
                .replacen("<v>0</v>", "<v>99999</v>", 1)
                .into_bytes();
        } else if f.name() == "xl/workbook.xml" {
            bytes = String::from_utf8(bytes)
                .unwrap()
                .replace("公示", "MARKER")
                .into_bytes();
        }
        edited.write_all(&bytes).unwrap();
    }
    drop(edited.finish().unwrap());
    let r = Command::new(env!("CARGO_BIN_EXE_sheetproof"))
        .arg("inspect")
        .arg("--source")
        .arg(fixture("m0-02-source.xlsx"))
        .arg("--published")
        .arg(&path)
        .output()
        .unwrap();
    assert_eq!(r.status.code(), Some(4));
    let text = String::from_utf8(r.stdout).unwrap();
    let doc: Value = serde_json::from_str(&text).unwrap();
    assert!(doc["files"][1]["incomplete"].as_bool().unwrap());
    assert_eq!(doc["files"][1]["sheets"][0]["cell_issues"], 1);
    assert!(!text.contains("MARKER") && !text.contains("99999"));
    assert_eq!(
        String::from_utf8(r.stderr).unwrap().trim(),
        "InspectionIncomplete"
    );
}
