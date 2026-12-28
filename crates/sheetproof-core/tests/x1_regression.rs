mod common;
use common::*;
use sheetproof_core::{
    engine::Decision,
    policy::Policy,
    privacy::{DetectorStatus, ObjectKind, PartState},
    report::read_compatible_report,
    sdk::{CancellationHandle, Client},
};
use std::{fs, path::Path, process::Command};

const CHART_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/chart";
const XDR_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing";
const DML_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const THREADED_NS: &str = "http://schemas.microsoft.com/office/spreadsheetml/2018/threadedcomments";

fn normalize(bytes: &[u8]) -> serde_json::Value {
    let mut v: serde_json::Value = serde_json::from_slice(bytes).unwrap();
    v.as_object_mut().unwrap().remove("run_id");
    v
}

fn build_combined_workbook(with_leaks: bool) -> Vec<u8> {
    let overrides = format!(
        r#"{}
        <Default Extension="png" ContentType="image/png"/>
        <Override PartName="/s1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
        <Override PartName="/d1.xml" ContentType="application/vnd.openxmlformats-officedocument.drawing+xml"/>
        <Override PartName="/c1.xml" ContentType="application/vnd.openxmlformats-officedocument.drawingml.chart+xml"/>
        <Override PartName="/tc1.xml" ContentType="application/vnd.ms-excel.threadedcomments+xml"/>
        <Override PartName="/persons.xml" ContentType="application/vnd.ms-excel.person+xml"/>
        <Override PartName="/ext1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.externalLink+xml"/>"#,
        main_type()
    );
    let ct_xml = types(&overrides);
    let wb_xml = format!(
        r#"<workbook xmlns="{MAIN}" xmlns:r="{OFFICE}"><sheets><sheet name="公示" sheetId="1" r:id="s1"/></sheets><externalReferences><externalReference r:id="e1"/></externalReferences></workbook>"#
    );
    let wb_rels = rels(&format!(
        "{}{}{}",
        link("s1", "worksheet", "../s1.xml"),
        link("p1", "person", "../persons.xml"),
        link("e1", "externalLink", "../ext1.xml"),
    ));
    let s1 = format!(
        r#"<worksheet xmlns="{MAIN}" xmlns:r="{OFFICE}"><sheetData/><drawing r:id="dr1"/></worksheet>"#
    );
    let s1_rels = rels(&format!(
        "{}{}",
        link("dr1", "drawing", "d1.xml"),
        link("tc1", "threadedComment", "tc1.xml")
    ));
    let (v_chart, v_person, v_ext, v_draw) = if with_leaks {
        ("STU202601", "STU202602", "STU202603", "STU202604")
    } else {
        ("甲院", "审阅员甲", "汇总项", "汇总说明")
    };
    let d1 = format!(
        r#"<xdr:wsDr xmlns:xdr="{XDR_NS}" xmlns:a="{DML_NS}" xmlns:c="{CHART_NS}" xmlns:r="{OFFICE}">
        <xdr:twoCellAnchor>
          <xdr:from><xdr:col>0</xdr:col><xdr:row>0</xdr:row></xdr:from>
          <xdr:sp><xdr:nvSpPr><xdr:cNvPr id="2" name="说明"/></xdr:nvSpPr>
          <xdr:txBody><a:p><a:r><a:t>{v_draw}</a:t></a:r></a:p></xdr:txBody></xdr:sp>
        </xdr:twoCellAnchor>
        <xdr:twoCellAnchor>
          <xdr:from><xdr:col>1</xdr:col><xdr:row>1</xdr:row></xdr:from>
          <xdr:graphicFrame><xdr:graphic><xdr:graphicData><c:chart r:id="ch1"/></xdr:graphicData></xdr:graphic></xdr:graphicFrame>
        </xdr:twoCellAnchor>
        <xdr:twoCellAnchor>
          <xdr:from><xdr:col>3</xdr:col><xdr:row>3</xdr:row></xdr:from>
          <xdr:pic><xdr:nvPicPr><xdr:cNvPr id="4" name="配图"/></xdr:nvPicPr><xdr:blipFill><a:blip r:embed="img1"/></xdr:blipFill></xdr:pic>
        </xdr:twoCellAnchor></xdr:wsDr>"#
    );
    let d1_rels = rels(&format!(
        "{}{}",
        link("ch1", "chart", "c1.xml"),
        link("img1", "image", "p.png")
    ));
    let c1 = format!(
        r#"<c:chartSpace xmlns:c="{CHART_NS}"><c:chart><c:plotArea><c:barChart><c:ser>
        <c:cat><c:strRef><c:strCache><c:pt idx="0"><c:v>{v_chart}</c:v></c:pt></c:strCache></c:strRef></c:cat>
        </c:ser></c:barChart></c:plotArea></c:chart></c:chartSpace>"#
    );
    let tc1 = format!(
        r#"<ThreadedComments xmlns="{THREADED_NS}"><threadedComment ref="A1" personId="{{P1}}" id="{{C1}}"><text>已核对</text></threadedComment></ThreadedComments>"#
    );
    let persons = format!(
        r#"<personList xmlns="{THREADED_NS}"><person id="{{P1}}" displayName="{v_person}"/></personList>"#
    );
    let ext1 = format!(
        r#"<externalLink xmlns="{MAIN}" xmlns:r="{OFFICE}"><externalBook r:id="rId1"><sheetNames><sheetName val="汇总"/></sheetNames><sheetDataSet><sheetData sheetId="0"><row r="2"><cell r="A2" t="str"><v>{v_ext}</v></cell></row></sheetData></sheetDataSet></externalBook></externalLink>"#
    );
    let ext1_rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/externalLinkPath" Target="file:///Z:/offline/book.xlsx" TargetMode="External"/></Relationships>"#;
    let root_xml = root();
    zip(&[
        ("[Content_Types].xml", &ct_xml),
        ("_rels/.rels", &root_xml),
        ("custom/book.xml", &wb_xml),
        ("custom/_rels/book.xml.rels", &wb_rels),
        ("s1.xml", &s1),
        ("_rels/s1.xml.rels", &s1_rels),
        ("d1.xml", &d1),
        ("_rels/d1.xml.rels", &d1_rels),
        ("c1.xml", &c1),
        ("tc1.xml", &tc1),
        ("persons.xml", &persons),
        ("ext1.xml", &ext1),
        ("_rels/ext1.xml.rels", ext1_rels),
        ("p.png", "fake-png"),
    ])
}

#[test]
fn x1_four_detectors_coverage_privacy_and_sdk_cli_parity() {
    let src_sheet = format!(
        r#"<worksheet xmlns="{MAIN}"><sheetData>
        <row r="1"><c r="A1" t="inlineStr"><is><t>学号</t></is></c></row>
        <row r="2"><c r="A2" t="inlineStr"><is><t>STU202601</t></is></c></row>
        <row r="3"><c r="A3" t="inlineStr"><is><t>STU202602</t></is></c></row>
        <row r="4"><c r="A4" t="inlineStr"><is><t>STU202603</t></is></c></row>
        <row r="5"><c r="A5" t="inlineStr"><is><t>STU202604</t></is></c></row>
        </sheetData></worksheet>"#
    );
    let src_bytes = sheets(
        r#"<sheet name="原表" sheetId="1" r:id="s1"/>"#,
        &link("s1", "worksheet", "../s1.xml"),
        &[("s1.xml", &src_sheet)],
    );
    let policy_json = serde_json::json!({
        "policy_version": 1,
        "normalization_version": 1,
        "source": {
            "sheet_order": 1, "sheet_id": 1, "sheet_name": "原表", "state": "visible",
            "header_row": 1, "headers": [{"column": 1, "title": "学号"}], "data": "A2:A5"
        },
        "prohibited": [{"column": 1, "semantic": "identifier", "matching": "semantic_v1", "exclude": []}],
        "statistics": "off",
        "automation": {"require_statistics": false, "privacy": "all_supported", "report": "safe_summary", "budget": {"version": 1}}
    });

    let dir = tempfile::tempdir_in(".").unwrap();
    let src_path = dir.path().join("src.xlsx");
    let pos_path = dir.path().join("pos.xlsx");
    let neg_path = dir.path().join("neg.xlsx");
    let pol_path = dir.path().join("policy.json");
    fs::write(&src_path, &src_bytes).unwrap();
    fs::write(&pos_path, build_combined_workbook(true)).unwrap();
    fs::write(&neg_path, build_combined_workbook(false)).unwrap();
    fs::write(&pol_path, serde_json::to_vec(&policy_json).unwrap()).unwrap();

    let client = Client::new();
    let policy = Policy::open(&pol_path).unwrap();
    let cancel = CancellationHandle::new();

    // 1) 阳性联合样本：4 个新检测器全部命中、独立覆盖状态全部 Checked、旁侧图片保持 Review(Image)、外发 0 泄露
    let pos = client
        .check(&src_path, &pos_path, &policy, &cancel, |_| {})
        .unwrap();
    assert_eq!(pos.exit_code, 1);
    assert_eq!(pos.decision, Decision::Fix);
    let det = pos.report.privacy.detectors;
    assert_eq!(det.chart_cache, DetectorStatus::Checked);
    assert_eq!(det.threaded_comments, DetectorStatus::Checked);
    assert_eq!(det.external_links, DetectorStatus::Checked);
    assert_eq!(det.drawing_text, DetectorStatus::Checked);
    assert_eq!(pos.report.privacy.groups.len(), 4);
    assert_eq!(pos.report.privacy.objects.count(ObjectKind::Image), 1);

    let pos_json = pos.summary_json().unwrap();
    let pos_text = String::from_utf8(pos_json.clone()).unwrap();
    for secret in [
        "STU202601",
        "STU202602",
        "STU202603",
        "STU202604",
        "offline/book.xlsx",
    ] {
        assert!(!pos_text.contains(secret), "safe report leaked {secret}");
    }
    assert_eq!(read_compatible_report(&pos_json).unwrap().exit_code, 1);

    // 2) 阴性联合样本：0 隐私命中，4 个扩展部件全部升级 Checked，仅因旁侧图片未做 OCR 退 3（Review）
    let neg = client
        .check(&src_path, &neg_path, &policy, &cancel, |_| {})
        .unwrap();
    assert!(neg.report.privacy.groups.is_empty());
    assert_eq!(neg.exit_code, 3);
    assert_eq!(neg.decision, Decision::Review);
    assert_eq!(neg.report.privacy.objects.count(ObjectKind::Image), 1);
    assert!(neg.report.privacy.objects.parts.iter().all(|p| !matches!(
        p.state,
        PartState::Review(
            ObjectKind::Chart
                | ObjectKind::Drawing
                | ObjectKind::ThreadedComment
                | ObjectKind::Person
                | ObjectKind::ExternalLink
        )
    )));

    // 3) SDK 与真实 CLI 输出逐字段一致
    let cli_exe = Path::new("../../target/debug/sheetproof.exe");
    if cli_exe.exists() {
        let out = Command::new(cli_exe)
            .args([
                "check",
                "--source",
                src_path.to_str().unwrap(),
                "--published",
                pos_path.to_str().unwrap(),
                "--policy",
                pol_path.to_str().unwrap(),
            ])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1));
        assert_eq!(normalize(&pos_json), normalize(&out.stdout));
    }
}
