#![cfg(windows)]
mod common;
use common::*;
use serde_json::{json, Value};
use sheetproof_core::{
    engine::{Code, Diagnostic, Role, Session},
    policy::{Policy, PolicyError},
    report::SafeReport,
};
use std::fs;

fn marked(name: &str, rows: &str) -> Vec<u8> {
    let ct = types(&format!(
        r#"{}<Override PartName="/PART_SECRET.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>"#,
        main_type()
    ));
    let book = format!(
        r#"<workbook xmlns="{MAIN}" xmlns:r="{OFFICE}"><sheets><sheet name="{name}" sheetId="1" r:id="a"/></sheets></workbook>"#
    );
    let sheet = format!(
        r#"<worksheet xmlns="{MAIN}"><sheetData><row><c t="str"><v>GROUP_HEADER_SECRET</v></c><c t="str"><v>FIELD_SECRET</v></c><c t="str"><v>AMOUNT_HEADER_SECRET</v></c></row>{rows}</sheetData></worksheet>"#
    );
    zip(&[
        ("[Content_Types].xml", &ct),
        ("_rels/.rels", &root()),
        ("custom/book.xml", &book),
        (
            "custom/_rels/book.xml.rels",
            &rels(&link("a", "worksheet", "../PART_SECRET.xml")),
        ),
        ("PART_SECRET.xml", &sheet),
    ])
}

fn verify(summary: &SafeReport) -> Value {
    let raw = summary.to_json().unwrap();
    let doc: Value = serde_json::from_slice(&raw).unwrap();
    let mut content = doc.clone();
    content.as_object_mut().unwrap().remove("run_id");
    let text = content.to_string();
    for marker in [
        "SECRET",
        "887766",
        "998877",
        "FILE_MARK",
        "value_id",
        "fingerprint",
        "sha256",
        ".xlsx",
        "<f>",
    ] {
        assert!(!text.contains(marker));
    }
    assert_eq!(doc["report_version"], 1);
    assert_eq!(doc["run_id"].as_str().unwrap().len(), 32);
    assert_eq!(doc["exit_code"], summary.exit_code());
    if let Some(dir) = std::env::var_os("SHEETPROOF_SCHEMA_CASES") {
        use std::io::Write;
        let name = format!("{}.json", doc["run_id"].as_str().unwrap());
        fs::File::create_new(std::path::Path::new(&dir).join(name))
            .unwrap()
            .write_all(&raw)
            .unwrap();
    }
    doc
}

#[test]
fn allowlist_rejects_names_values_amounts_formula_and_errors() {
    let tmp = tempfile::tempdir_in(".").unwrap();
    let a = tmp.path().join("FILE_MARK_A.xlsx");
    let b = tmp.path().join("FILE_MARK_B.xlsx");
    fs::write(&a,marked("SRC_SECRET",r#"<row><c t="str"><v>GROUP_SECRET</v></c><c t="str"><v>VALUE_SECRET</v></c><c><v>887766.10</v></c></row>"#)).unwrap();
    let rows=r#"<row><c t="str"><v>GROUP_SECRET</v></c><c><v>1</v></c><c><v>998877.11</v></c></row><row><c t="str"><f>"FORMULA_SECRET"</f><v>VALUE_SECRET</v></c><c t="e"><v>ERROR_SECRET</v></c></row>"#.to_owned()+&r#"<row><c t="str"><v>VALUE_SECRET</v></c></row>"#.repeat(24);
    fs::write(&b, marked("DST_SECRET", &rows)).unwrap();
    let mut doc: Value =
        serde_json::from_slice(include_bytes!("../../../fixtures/policies/t01.json")).unwrap();
    for (key, name) in [
        ("/source", "SRC_SECRET"),
        ("/statistics/verify/published", "DST_SECRET"),
    ] {
        let area = doc.pointer_mut(key).unwrap();
        area["sheet_name"] = json!(name);
        area["data"] = json!("A2:C2");
        for (i, v) in [
            "GROUP_HEADER_SECRET",
            "FIELD_SECRET",
            "AMOUNT_HEADER_SECRET",
        ]
        .into_iter()
        .enumerate()
        {
            area["headers"][i]["title"] = json!(v);
        }
    }
    doc["statistics"]["verify"]
        .as_object_mut()
        .unwrap()
        .remove("total");
    let policy = Policy::parse(&serde_json::to_vec(&doc).unwrap()).unwrap();
    let result = Session::new(&policy).run(&a, &b, |_| {}).unwrap();
    assert_eq!(result.labels.field(1), Some("FIELD_SECRET"));
    let summary = SafeReport::from_check(&result).unwrap();
    let safe = verify(&summary);
    assert_eq!(safe["privacy"], "matched");
    assert_eq!(safe["statistics"], "different");
    assert_eq!(safe["scope"]["source"]["last_row"], 2);
    let cell = &safe["findings"]["privacy"]["items"][0]["evidence"][0];
    assert_eq!(cell["unit"], "cell");
    assert_eq!(cell["positions"], 25);
    assert_eq!(cell["truncated"], true);
    assert_eq!(
        safe["findings"]["statistics"]["items"][0]["rule"],
        "STAT-SUM"
    );
    let again = verify(&SafeReport::from_check(&result).unwrap());
    assert_ne!(safe["run_id"], again["run_id"]);
    fs::write(&b, b"ERROR_SECRET").unwrap();
    let err = Session::new(&policy).run(&a, &b, |_| {}).err().unwrap();
    let failure = verify(&SafeReport::failed(err).unwrap());
    assert_eq!(failure["execution"], "failed");
    assert_eq!(failure["decision"], "retry");
    assert_eq!(failure["scope"], Value::Null);
}

#[test]
fn cancellation_is_never_a_success() {
    let doc = verify(
        &SafeReport::failed(Diagnostic {
            role: Role::Source,
            code: Code::Cancelled,
        })
        .unwrap(),
    );
    assert_eq!(doc["exit_code"], 5);
    assert_eq!(doc["execution"], "cancelled");
    assert_eq!(doc["diagnostics"][0]["code"], "cancelled");
}

#[test]
fn complete_partial_and_policy_reports() {
    let dir = tempfile::tempdir_in(".").unwrap();
    let a = dir.path().join("FILE_MARK_A.xlsx");
    let b = dir.path().join("FILE_MARK_B.xlsx");
    fs::write(
        &a,
        include_bytes!("../../../fixtures/synthetic/m0-02-source.xlsx"),
    )
    .unwrap();
    let mut doc: Value =
        serde_json::from_slice(include_bytes!("../../../fixtures/policies/t01.json")).unwrap();
    for (sample, exit) in [
        ("m3-05-exact", 0),
        ("m0-03-pivot-hidden", 3),
        ("m0-06-index-99", 4),
    ] {
        fs::copy(format!("../../fixtures/synthetic/{sample}.xlsx"), &b).unwrap();
        let policy = Policy::parse(&serde_json::to_vec(&doc).unwrap()).unwrap();
        let result = Session::new(&policy).run(&a, &b, |_| {}).unwrap();
        let safe = verify(&SafeReport::from_check(&result).unwrap());
        assert_eq!(safe["exit_code"], exit, "{sample}");
        doc["statistics"] = json!("off");
        doc["automation"]["require_statistics"] = json!(false);
    }
    let err = Policy::parse(br#"{"ERROR_SECRET":1}"#).err().unwrap();
    let changed = verify(&SafeReport::policy_error(PolicyError::InputChanged).unwrap());
    assert_eq!(changed["exit_code"], 4);
    assert_eq!(changed["scope"], Value::Null);
    assert_eq!(changed["decision"], "retry");
    assert_eq!(
        verify(&SafeReport::policy_error(err).unwrap())["exit_code"],
        2
    );
}

#[test]
fn exports_only_create_fresh_local_files() {
    let dir = tempfile::tempdir_in(".").unwrap();
    let a = dir.path().join("FILE_MARK_A.xlsx");
    let b = dir.path().join("FILE_MARK_B.xlsx");
    let old = dir.path().join("previous.json");
    let link = dir.path().join("link.json");
    let out = dir.path().join("结果.json");
    fs::write(
        &a,
        include_bytes!("../../../fixtures/synthetic/m0-02-source.xlsx"),
    )
    .unwrap();
    fs::write(
        &b,
        include_bytes!("../../../fixtures/synthetic/m3-05-exact.xlsx"),
    )
    .unwrap();
    fs::write(&old, b"SECRET").unwrap();
    fs::hard_link(&a, &link).unwrap();
    let policy = Policy::parse(include_bytes!("../../../fixtures/policies/t01.json")).unwrap();
    let result = Session::new(&policy).run(&a, &b, |_| {}).unwrap();
    let safe = SafeReport::from_check(&result).unwrap();
    let inputs = [a.as_path(), b.as_path()];
    for target in [&a, &b, &link, &old, &dir.path().join("file_mark_b.XLSX")] {
        let before = fs::read(target).unwrap();
        let err = safe.write_new(target, &inputs).unwrap_err();
        assert!(!err.to_string().contains("FILE_MARK"));
        assert_eq!(before, fs::read(target).unwrap());
    }
    for name in [
        "FILE_MARK_A.xlsx:stream",
        "NUL.json",
        "file. ",
        "missing/out.json",
    ] {
        assert!(safe.write_new(&dir.path().join(name), &inputs).is_err());
    }
    assert!(safe
        .write_new(std::path::Path::new(r"\\invalid\share\dest.json"), &inputs)
        .is_err());
    assert!(safe.write_new(&out, &[&out]).is_err());
    assert!(!out.exists());
    let write = || safe.write_new(&out, &inputs);
    std::thread::scope(|scope| {
        let first = scope.spawn(write);
        let second = scope.spawn(write);
        assert_ne!(
            first.join().unwrap().is_ok(),
            second.join().unwrap().is_ok()
        );
    });
    assert_eq!(fs::read(&out).unwrap(), safe.to_json().unwrap());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 5);
}
