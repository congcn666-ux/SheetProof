mod common;
use common::*;
use sheetproof_core::{
    engine::{Assessment, Decision, Role, ScanControl},
    package::Package,
    privacy::{
        FieldSpec, ObjectKind, PartState, PrivacyRule, Semantic, Site, SourceFields, TextSource,
    },
    spreadsheet::{CellRange, Selection},
};
use std::io::Cursor;

const XDR_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing";
const DML_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";

fn source_three_ids() -> SourceFields {
    let sheet = format!(
        r#"<worksheet xmlns="{MAIN}"><sheetData>
        <row r="1"><c r="A1" t="inlineStr"><is><t>学号</t></is></c></row>
        <row r="2"><c r="A2" t="inlineStr"><is><t>STU202601</t></is></c></row>
        <row r="3"><c r="A3" t="inlineStr"><is><t>STU202602</t></is></c></row>
        <row r="4"><c r="A4" t="inlineStr"><is><t>STU202603</t></is></c></row>
        </sheetData></worksheet>"#
    );
    let data = sheets(
        r#"<sheet name="原表" sheetId="1" r:id="s1"/>"#,
        &link("s1", "worksheet", "../s1.xml"),
        &[("s1.xml", &sheet)],
    );
    let ctl = ScanControl::default();
    let mut wb = Package::open(
        Cursor::new(&data),
        "source.xlsx".as_ref(),
        Role::Source,
        &ctl,
    )
    .unwrap()
    .workbook()
    .unwrap();
    let cat = wb.catalog().unwrap();
    let binding = wb
        .bind_range(
            &cat,
            Selection {
                sheet_order: 1,
                header_row: 1,
                data: CellRange {
                    first_row: 2,
                    last_row: 4,
                    first_col: 1,
                    last_col: 1,
                },
                columns: vec![1],
            },
        )
        .unwrap();
    wb.source_fields(&cat, &binding, &[FieldSpec::new(1, Semantic::Identifier)])
        .unwrap()
}

fn drawing_pkg(drawing_xml: &str, with_image: bool) -> Vec<u8> {
    let mut overrides = format!(
        r#"{}<Override PartName="/s1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/><Override PartName="/d1.xml" ContentType="application/vnd.openxmlformats-officedocument.drawing+xml"/>"#,
        main_type()
    );
    if with_image {
        overrides.push_str(r#"<Default Extension="png" ContentType="image/png"/>"#);
    }
    let ct_xml = types(&overrides);
    let wb_xml = format!(
        r#"<workbook xmlns="{MAIN}" xmlns:r="{OFFICE}"><sheets><sheet name="公示" sheetId="1" r:id="s1"/></sheets></workbook>"#
    );
    let wb_rels = rels(&link("s1", "worksheet", "../s1.xml"));
    let s1 = format!(
        r#"<worksheet xmlns="{MAIN}" xmlns:r="{OFFICE}"><sheetData/><drawing r:id="dr1"/></worksheet>"#
    );
    let s1_rels = rels(&link("dr1", "drawing", "d1.xml"));
    let d1_rels = rels(&link("img1", "image", "p.png"));
    let root_xml = root();
    let mut entries: Vec<(&str, &str)> = vec![
        ("[Content_Types].xml", &ct_xml),
        ("_rels/.rels", &root_xml),
        ("custom/book.xml", &wb_xml),
        ("custom/_rels/book.xml.rels", &wb_rels),
        ("s1.xml", &s1),
        ("_rels/s1.xml.rels", &s1_rels),
        ("d1.xml", drawing_xml),
    ];
    if with_image {
        entries.push(("_rels/d1.xml.rels", &d1_rels));
        entries.push(("p.png", "fake-png"));
    }
    zip(&entries)
}

#[test]
fn split_styled_runs_title_and_alt_text_detected_with_anchor() {
    let fields = source_three_ids();
    // 1) 跨样式段拼出 STU202601；2) 标题含 STU202602；3) 替代文字含 STU202603
    let drawing = format!(
        r#"<xdr:wsDr xmlns:xdr="{XDR_NS}" xmlns:a="{DML_NS}">
        <xdr:twoCellAnchor>
          <xdr:from><xdr:col>2</xdr:col><xdr:row>4</xdr:row></xdr:from>
          <xdr:sp>
            <xdr:nvSpPr><xdr:cNvPr id="2" name="文本框1" title="STU202602" descr="备注 STU202603"/></xdr:nvSpPr>
            <xdr:txBody>
              <a:p>
                <a:r><a:t>学生 </a:t></a:r>
                <a:r><a:t>STU20</a:t></a:r>
                <a:r><a:t>2601</a:t></a:r>
              </a:p>
            </xdr:txBody>
          </xdr:sp>
        </xdr:twoCellAnchor>
        </xdr:wsDr>"#
    );
    let bytes = drawing_pkg(&drawing, false);
    let ctl = ScanControl::default();
    let mut wb = open(&bytes, &ctl).unwrap();
    let cat = wb.catalog().unwrap();
    let report = wb.check_privacy(&cat, &fields).unwrap();

    let d_part = wb.lookup("d1.xml").unwrap();
    assert_eq!(report.objects.parts[d_part - 1].state, PartState::Checked);
    assert_eq!(report.groups.len(), 1);
    assert_eq!(report.groups[0].rule, PrivacyRule::Text);
    assert_eq!(report.groups[0].distinct, 3);
    assert_eq!(report.groups[0].positions, 3);

    let sources: Vec<TextSource> = report.groups[0]
        .samples
        .iter()
        .filter_map(|e| match e.site {
            Site::Text(t) => {
                // 0-based (row=4, col=2) -> 1-based C5 (row=5, col=3)
                assert_eq!(
                    t.area,
                    Some(CellRange {
                        first_row: 5,
                        last_row: 5,
                        first_col: 3,
                        last_col: 3
                    })
                );
                Some(t.source)
            }
            _ => None,
        })
        .collect();
    assert!(sources.contains(&TextSource::DrawingText));
    assert!(sources.contains(&TextSource::DrawingTitle));
    assert!(sources.contains(&TextSource::DrawingAltText));
    assert_eq!(Assessment::evaluate(&report, Ok(None)).runtime_exit(), 1);
}

#[test]
fn clean_drawing_has_no_fp_and_sibling_image_still_requires_ocr_review() {
    let fields = source_three_ids();
    let drawing = format!(
        r#"<xdr:wsDr xmlns:xdr="{XDR_NS}" xmlns:a="{DML_NS}" xmlns:r="{OFFICE}">
        <xdr:twoCellAnchor>
          <xdr:from><xdr:col>0</xdr:col><xdr:row>0</xdr:row></xdr:from>
          <xdr:sp>
            <xdr:nvSpPr><xdr:cNvPr id="2" name="说明框"/></xdr:nvSpPr>
            <xdr:txBody><a:p><a:r><a:t>仅含汇总说明</a:t></a:r></a:p></xdr:txBody>
          </xdr:sp>
        </xdr:twoCellAnchor>
        <xdr:twoCellAnchor>
          <xdr:from><xdr:col>2</xdr:col><xdr:row>2</xdr:row></xdr:from>
          <xdr:pic>
            <xdr:nvPicPr><xdr:cNvPr id="3" name="配图"/></xdr:nvPicPr>
            <xdr:blipFill><a:blip r:embed="img1"/></xdr:blipFill>
          </xdr:pic>
        </xdr:twoCellAnchor>
        </xdr:wsDr>"#
    );
    let bytes = drawing_pkg(&drawing, true);
    let ctl = ScanControl::default();
    let mut wb = open(&bytes, &ctl).unwrap();
    let cat = wb.catalog().unwrap();
    let report = wb.check_privacy(&cat, &fields).unwrap();

    assert!(report.groups.is_empty());
    let d_part = wb.lookup("d1.xml").unwrap();
    let img_part = wb.lookup("p.png").unwrap();
    assert_eq!(report.objects.parts[d_part - 1].state, PartState::Checked);
    // 形状旁位图必须继续保留未做 OCR 的人工复核提示
    assert_eq!(
        report.objects.parts[img_part - 1].state,
        PartState::Review(ObjectKind::Image)
    );
    let assess = Assessment::evaluate(&report, Ok(None));
    assert_eq!(assess.decision, Decision::Review);
    assert_eq!(assess.runtime_exit(), 3);
}

#[test]
fn absolute_anchor_without_cell_coordinates_never_fabricates_location() {
    let fields = source_three_ids();
    let drawing = format!(
        r#"<xdr:wsDr xmlns:xdr="{XDR_NS}" xmlns:a="{DML_NS}">
        <xdr:absoluteAnchor>
          <xdr:sp>
            <xdr:nvSpPr><xdr:cNvPr id="9" name="浮层"/></xdr:nvSpPr>
            <xdr:txBody><a:p><a:r><a:t>STU202601</a:t></a:r></a:p></xdr:txBody>
          </xdr:sp>
        </xdr:absoluteAnchor>
        </xdr:wsDr>"#
    );
    let bytes = drawing_pkg(&drawing, false);
    let ctl = ScanControl::default();
    let mut wb = open(&bytes, &ctl).unwrap();
    let cat = wb.catalog().unwrap();
    let report = wb.check_privacy(&cat, &fields).unwrap();
    assert_eq!(report.groups.len(), 1);
    match report.groups[0].samples[0].site {
        Site::Text(t) => assert_eq!(t.area, None),
        _ => panic!("expected Text site"),
    }
}
