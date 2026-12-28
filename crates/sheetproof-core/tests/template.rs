use sheetproof_core::{
    engine::{Decision, Role, ScanControl, Session},
    package::SelectedInput,
    policy::{ConflictKind, Policy, PolicyError, ShiftKind, TemplateEvaluation},
    report::{ExportPreview, SafeReport},
};
use std::{
    fs,
    io::{Cursor, Write},
    path::Path,
};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

fn build_xlsx(sheet_xml: &str, sheet_name: &str) -> Vec<u8> {
    let mut buf = Cursor::new(Vec::new());
    let mut zip = ZipWriter::new(&mut buf);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    zip.start_file("[Content_Types].xml", opts).unwrap();
    zip.write_all(
        br#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
  <Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
</Types>"#,
    )
    .unwrap();
    zip.start_file("_rels/.rels", opts).unwrap();
    zip.write_all(
        br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
</Relationships>"#,
    )
    .unwrap();
    zip.start_file("xl/workbook.xml", opts).unwrap();
    zip.write_all(
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets><sheet name="{sheet_name}" sheetId="1" r:id="rId1"/></sheets>
</workbook>"#
        )
        .as_bytes(),
    )
    .unwrap();
    zip.start_file("xl/_rels/workbook.xml.rels", opts).unwrap();
    zip.write_all(
        br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
</Relationships>"#,
    )
    .unwrap();
    zip.start_file("xl/worksheets/sheet1.xml", opts).unwrap();
    zip.write_all(sheet_xml.as_bytes()).unwrap();
    zip.finish().unwrap();
    buf.into_inner()
}

fn normalized_summary(report: &SafeReport) -> serde_json::Value {
    let mut v: serde_json::Value = serde_json::from_slice(&report.to_json().unwrap()).unwrap();
    v.as_object_mut().unwrap().remove("run_id");
    v
}

#[test]
fn roundtrip_template_matches_behavior_and_forbids_values_or_paths() {
    let raw = include_bytes!("../../../fixtures/policies/t01.json");
    let policy = Policy::parse(raw).unwrap();
    let preview = policy.template_preview().unwrap();
    assert_eq!(preview.policy_version, 1);
    assert_eq!(preview.source.sheet_name, "获奖明细");
    assert_eq!(preview.fields.len(), 1);
    assert_eq!(preview.fields[0].title, "学号");
    assert_eq!(preview.fields[0].letter, "B");
    assert!(preview.statistics_requested);
    // 禁止包含任何原表值或本机路径
    for forbidden in ["S001", "S002", "甲院", "乙院", "fixtures", "C:\\", "F:\\"] {
        assert!(
            !preview.json.contains(forbidden),
            "template leaked forbidden text: {forbidden}"
        );
    }

    let dir = tempfile::tempdir_in(".").unwrap();
    let saved = dir.path().join("template.json");
    let export = ExportPreview::policy(&policy).unwrap();
    let root = Path::new("../../fixtures/synthetic");
    let src_path = root.join("m0-02-source.xlsx");
    let dst_path = root.join("m3-05-exact.xlsx");
    let src = SelectedInput::open(&src_path, Role::Source, &ScanControl::default()).unwrap();
    let dst = SelectedInput::open(&dst_path, Role::Published, &ScanControl::default()).unwrap();
    export.write_selected(&saved, &src, &dst).unwrap();

    let reloaded = Policy::open(&saved).unwrap();
    let matched = match reloaded.evaluate_selected(&src, &dst).unwrap() {
        TemplateEvaluation::Exact(p) => p,
        _ => panic!("expected exact roundtrip match"),
    };
    assert_eq!(policy.to_json().unwrap(), matched.to_json().unwrap());

    let r1 = SafeReport::from_check(
        &Session::new(&policy)
            .run_selected(&src, &dst, |_| {})
            .unwrap(),
    )
    .unwrap();
    let r2 = SafeReport::from_check(
        &Session::new(&matched)
            .run_selected(&src, &dst, |_| {})
            .unwrap(),
    )
    .unwrap();
    assert_eq!(normalized_summary(&r1), normalized_summary(&r2));

    // 夹带文件路径或原表样例值的伪造模板必须被拒绝
    for extra in [
        r#","source_path":"C:\\secret\\a.xlsx""#,
        r#","published_path":"C:\\secret\\b.xlsx""#,
        r#","sample_values":["S001"]"#,
        r#","values":["S001"]"#,
    ] {
        let mut s = preview.json.clone();
        s.pop();
        s.push_str(extra);
        s.push('}');
        assert_eq!(
            Policy::parse(s.as_bytes()).err(),
            Some(PolicyError::Malformed)
        );
    }
}

#[test]
fn column_move_requires_explicit_confirmation_and_rebinds_cleanly() {
    let policy = Policy::parse(include_bytes!("../../../fixtures/policies/t01.json")).unwrap();
    let shifted_source_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <sheetData>
    <row r="1">
      <c r="A1" t="inlineStr"><is><t>备注</t></is></c>
      <c r="B1" t="inlineStr"><is><t>学院</t></is></c>
      <c r="C1" t="inlineStr"><is><t>学号</t></is></c>
      <c r="D1" t="inlineStr"><is><t>金额</t></is></c>
    </row>
    <row r="2">
      <c r="A2" t="inlineStr"><is><t>批次1</t></is></c>
      <c r="B2" t="inlineStr"><is><t>甲院</t></is></c>
      <c r="C2" t="inlineStr"><is><t>S001</t></is></c>
      <c r="D2"><v>50.1</v></c>
    </row>
    <row r="3">
      <c r="A3" t="inlineStr"><is><t>批次1</t></is></c>
      <c r="B3" t="inlineStr"><is><t>甲院</t></is></c>
      <c r="C3" t="inlineStr"><is><t>S001</t></is></c>
      <c r="D3"><v>20.2</v></c>
    </row>
    <row r="4">
      <c r="A4" t="inlineStr"><is><t>批次1</t></is></c>
      <c r="B4" t="inlineStr"><is><t>甲院</t></is></c>
      <c r="C4" t="inlineStr"><is><t>S002</t></is></c>
      <c r="D4"><v>30</v></c>
    </row>
    <row r="5">
      <c r="A5" t="inlineStr"><is><t>批次1</t></is></c>
      <c r="B5" t="inlineStr"><is><t>乙院</t></is></c>
      <c r="C5" t="inlineStr"><is><t>S001</t></is></c>
      <c r="D5"><v>50</v></c>
    </row>
  </sheetData>
</worksheet>"#;
    let dir = tempfile::tempdir_in(".").unwrap();
    let src_path = dir.path().join("shifted-source.xlsx");
    fs::write(&src_path, build_xlsx(shifted_source_xml, "获奖明细")).unwrap();
    let dst_path = Path::new("../../fixtures/synthetic/m3-05-exact.xlsx");
    let src = SelectedInput::open(&src_path, Role::Source, &ScanControl::default()).unwrap();
    let dst = SelectedInput::open(dst_path, Role::Published, &ScanControl::default()).unwrap();

    let rebind = match policy.evaluate_selected(&src, &dst).unwrap() {
        TemplateEvaluation::NeedsConfirmation(r) => r,
        _ => panic!("expected NeedsConfirmation when source columns shifted"),
    };
    let moved: Vec<_> = rebind
        .shifts()
        .iter()
        .filter(|s| s.kind == ShiftKind::ColumnMoved)
        .collect();
    assert_eq!(moved.len(), 3);
    assert!(moved.iter().any(|s| s.title.as_deref() == Some("学号")
        && s.from_column == Some(2)
        && s.to_column == Some(3)));
    assert_eq!(rebind.preview().fields[0].letter, "C");
    assert_eq!(rebind.preview().source.data, "A2:D5");

    let confirmed = rebind.confirm().unwrap();
    let report = Session::new(&confirmed)
        .run_selected(&src, &dst, |_| {})
        .unwrap();
    assert_eq!(report.assessment().decision, Decision::Clear);
    assert_eq!(report.assessment().runtime_exit(), 0);
}

#[test]
fn duplicate_header_on_moved_column_returns_conflict() {
    let policy = Policy::parse(include_bytes!("../../../fixtures/policies/t01.json")).unwrap();
    let dup_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <sheetData>
    <row r="1">
      <c r="A1" t="inlineStr"><is><t>学院</t></is></c>
      <c r="B1" t="inlineStr"><is><t>学号</t></is></c>
      <c r="C1" t="inlineStr"><is><t>金额</t></is></c>
      <c r="D1" t="inlineStr"><is><t>学号</t></is></c>
    </row>
    <row r="2">
      <c r="A2" t="inlineStr"><is><t>甲院</t></is></c>
      <c r="B2" t="inlineStr"><is><t>S001</t></is></c>
      <c r="C2"><v>50</v></c>
      <c r="D2" t="inlineStr"><is><t>S999</t></is></c>
    </row>
  </sheetData>
</worksheet>"#;
    let dir = tempfile::tempdir_in(".").unwrap();
    let src_path = dir.path().join("dup-source.xlsx");
    fs::write(&src_path, build_xlsx(dup_xml, "获奖明细")).unwrap();
    let dst_path = Path::new("../../fixtures/synthetic/m3-05-exact.xlsx");
    let src = SelectedInput::open(&src_path, Role::Source, &ScanControl::default()).unwrap();
    let dst = SelectedInput::open(dst_path, Role::Published, &ScanControl::default()).unwrap();

    match policy.evaluate_selected(&src, &dst).unwrap() {
        TemplateEvaluation::Conflict(conflicts) => {
            assert!(conflicts.iter().any(|c| {
                c.role == Role::Source
                    && c.code == ConflictKind::HeaderAmbiguous
                    && c.title.as_deref() == Some("学号")
            }));
        }
        _ => panic!("duplicate header must return Conflict, never silently guess"),
    }
}

#[test]
fn invalid_template_rejected_without_touching_active_policy() {
    let active = Policy::parse(include_bytes!("../../../fixtures/policies/t01.json")).unwrap();
    let dir = tempfile::tempdir_in(".").unwrap();
    let bad = dir.path().join("bad.json");
    fs::write(&bad, b"{not json").unwrap();
    assert_eq!(Policy::open(&bad).err(), Some(PolicyError::Malformed));

    let bad_ver = dir.path().join("bad-ver.json");
    let mut doc: serde_json::Value = serde_json::from_slice(&active.to_json().unwrap()).unwrap();
    doc["policy_version"] = serde_json::json!(99);
    fs::write(&bad_ver, serde_json::to_vec(&doc).unwrap()).unwrap();
    assert_eq!(Policy::open(&bad_ver).err(), Some(PolicyError::Version));

    let oversized = dir.path().join("big.json");
    fs::write(&oversized, vec![b' '; (1 << 20) + 1]).unwrap();
    assert_eq!(Policy::open(&oversized).err(), Some(PolicyError::TooLarge));

    // 原有效规则不受任何影响
    let root = Path::new("../../fixtures/synthetic");
    let report = Session::new(&active)
        .run(
            &root.join("m0-02-source.xlsx"),
            &root.join("m3-05-exact.xlsx"),
            |_| {},
        )
        .unwrap();
    assert_eq!(report.assessment().decision, Decision::Clear);
}
