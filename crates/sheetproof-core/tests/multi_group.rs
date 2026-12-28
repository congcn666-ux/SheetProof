mod common;
use common::*;
use sheetproof_core::{
    engine::{Role, ScanControl},
    package::Package,
    privacy::{FieldSpec, PrivacyRule, Semantic},
    spreadsheet::{CellRange, Selection},
    stats::{
        Count, CountMode, Currency, FilterOp, FilterRule, FilterValue, GroupKey, GroupMode,
        GroupStatus, KeyPart, Money, MultiGroupPlan, MultiRules, Reading, RoundingPolicy,
    },
};
use std::io::Cursor;

fn open_role<'a>(
    bytes: &'a [u8],
    role: Role,
    ctl: &'a ScanControl,
) -> (Package<'a, Cursor<&'a [u8]>>, ()) {
    (
        Package::open(Cursor::new(bytes), "book.xlsx".as_ref(), role, ctl).unwrap(),
        (),
    )
}

#[test]
fn typed_tuple_keys_never_merge_when_concatenated_text_matches() {
    // 刻意构造拼接文本完全相同但元组切分或类型不同的键：
    // ("A", "BC") vs ("AB", "C"), ("甲|一", "等") vs ("甲", "一|等"), (Text("1"), "一等") vs (Number("1"), "一等")
    let src_sheet = format!(
        r#"<worksheet xmlns="{MAIN}"><sheetData>
        <row r="1">
          <c r="A1" t="inlineStr"><is><t>维度1</t></is></c>
          <c r="B1" t="inlineStr"><is><t>维度2</t></is></c>
          <c r="C1" t="inlineStr"><is><t>学号</t></is></c>
          <c r="D1" t="inlineStr"><is><t>金额</t></is></c>
        </row>
        <row r="2"><c r="A2" t="inlineStr"><is><t>A</t></is></c><c r="B2" t="inlineStr"><is><t>BC</t></is></c><c r="C2" t="inlineStr"><is><t>STU202601</t></is></c><c r="D2"><v>10</v></c></row>
        <row r="3"><c r="A3" t="inlineStr"><is><t>AB</t></is></c><c r="B3" t="inlineStr"><is><t>C</t></is></c><c r="C3" t="inlineStr"><is><t>STU202602</t></is></c><c r="D3"><v>20</v></c></row>
        <row r="4"><c r="A4" t="inlineStr"><is><t>甲|一</t></is></c><c r="B4" t="inlineStr"><is><t>等</t></is></c><c r="C4" t="inlineStr"><is><t>STU202603</t></is></c><c r="D4"><v>30</v></c></row>
        <row r="5"><c r="A5" t="inlineStr"><is><t>甲</t></is></c><c r="B5" t="inlineStr"><is><t>一|等</t></is></c><c r="C5" t="inlineStr"><is><t>STU202604</t></is></c><c r="D5"><v>40</v></c></row>
        <row r="6"><c r="A6" t="inlineStr"><is><t>1</t></is></c><c r="B6" t="inlineStr"><is><t>一等</t></is></c><c r="C6" t="inlineStr"><is><t>STU202605</t></is></c><c r="D6"><v>50</v></c></row>
        <row r="7"><c r="A7"><v>1</v></c><c r="B7" t="inlineStr"><is><t>一等</t></is></c><c r="C7" t="inlineStr"><is><t>STU202606</t></is></c><c r="D7"><v>60</v></c></row>
        </sheetData></worksheet>"#
    );
    let pub_sheet = format!(
        r#"<worksheet xmlns="{MAIN}"><sheetData>
        <row r="1">
          <c r="A1" t="inlineStr"><is><t>维度1</t></is></c>
          <c r="B1" t="inlineStr"><is><t>维度2</t></is></c>
          <c r="C1" t="inlineStr"><is><t>人数</t></is></c>
          <c r="D1" t="inlineStr"><is><t>金额</t></is></c>
        </row>
        <row r="2"><c r="A2" t="inlineStr"><is><t>A</t></is></c><c r="B2" t="inlineStr"><is><t>BC</t></is></c><c r="C2"><v>1</v></c><c r="D2"><v>10</v></c></row>
        <row r="3"><c r="A3" t="inlineStr"><is><t>AB</t></is></c><c r="B3" t="inlineStr"><is><t>C</t></is></c><c r="C3"><v>1</v></c><c r="D3"><v>20</v></c></row>
        <row r="4"><c r="A4" t="inlineStr"><is><t>甲|一</t></is></c><c r="B4" t="inlineStr"><is><t>等</t></is></c><c r="C4"><v>1</v></c><c r="D4"><v>30</v></c></row>
        <row r="5"><c r="A5" t="inlineStr"><is><t>甲</t></is></c><c r="B5" t="inlineStr"><is><t>一|等</t></is></c><c r="C5"><v>1</v></c><c r="D5"><v>40</v></c></row>
        <row r="6"><c r="A6" t="inlineStr"><is><t>1</t></is></c><c r="B6" t="inlineStr"><is><t>一等</t></is></c><c r="C6"><v>1</v></c><c r="D6"><v>50</v></c></row>
        <row r="7"><c r="A7"><v>1</v></c><c r="B7" t="inlineStr"><is><t>一等</t></is></c><c r="C7"><v>1</v></c><c r="D7"><v>60</v></c></row>
        </sheetData></worksheet>"#
    );
    let src_bytes = sheets(
        r#"<sheet name="原表" sheetId="1" r:id="s1"/>"#,
        &link("s1", "worksheet", "../s1.xml"),
        &[("s1.xml", &src_sheet)],
    );
    let dst_bytes = sheets(
        r#"<sheet name="公示" sheetId="1" r:id="s1"/>"#,
        &link("s1", "worksheet", "../s1.xml"),
        &[("s1.xml", &pub_sheet)],
    );
    let ctl = ScanControl::default();
    let mut src_wb = open_role(&src_bytes, Role::Source, &ctl)
        .0
        .workbook()
        .unwrap();
    let mut dst_wb = open_role(&dst_bytes, Role::Published, &ctl)
        .0
        .workbook()
        .unwrap();
    let src_cat = src_wb.catalog().unwrap();
    let dst_cat = dst_wb.catalog().unwrap();

    let src_b = src_wb
        .bind_range(
            &src_cat,
            Selection {
                sheet_order: 1,
                header_row: 1,
                data: CellRange {
                    first_row: 2,
                    last_row: 7,
                    first_col: 1,
                    last_col: 4,
                },
                columns: vec![1, 2, 3, 4],
            },
        )
        .unwrap();
    let dst_b = dst_wb
        .bind_statistics(
            &dst_cat,
            Selection {
                sheet_order: 1,
                header_row: 1,
                data: CellRange {
                    first_row: 2,
                    last_row: 7,
                    first_col: 1,
                    last_col: 4,
                },
                columns: vec![1, 2, 3, 4],
            },
        )
        .unwrap();

    let plan = MultiGroupPlan::compile(
        &src_b,
        &dst_b,
        MultiRules {
            source_groups: vec![1, 2],
            published_groups: vec![1, 2],
            group_mode: GroupMode::Exact,
            exclude_hidden: false,
            filters: vec![],
            count: Some(Count {
                mode: CountMode::Distinct(3),
                published: 3,
            }),
            money: Some(Money {
                source: 4,
                published: 4,
                source_unit: Currency::Yuan,
                published_unit: Currency::Yuan,
            }),
            total_mode: None,
            rounding: RoundingPolicy::default(),
        },
    )
    .unwrap();

    let (expected, _fields) = plan
        .expected_with_fields(
            &mut src_wb,
            &src_cat,
            &[FieldSpec::new(3, Semantic::Identifier)],
        )
        .unwrap();
    // 6 个复合键必须全部保持独立，绝不因拼接相同而合并
    assert_eq!(expected.groups.len(), 6);
    assert!(expected.groups.contains_key(&GroupKey(vec![
        KeyPart::Text("A".into()),
        KeyPart::Text("BC".into())
    ])));
    assert!(expected.groups.contains_key(&GroupKey(vec![
        KeyPart::Text("AB".into()),
        KeyPart::Text("C".into())
    ])));
    assert!(expected.groups.contains_key(&GroupKey(vec![
        KeyPart::Text("1".into()),
        KeyPart::Text("一等".into())
    ])));
    assert!(expected.groups.contains_key(&GroupKey(vec![
        KeyPart::Number("1".into()),
        KeyPart::Text("一等".into())
    ])));

    let report = plan
        .reconcile_published(&mut dst_wb, &dst_cat, &expected)
        .unwrap();
    assert_eq!(report.groups.len(), 6);
    assert!(!report.has_differences());
    assert!(report
        .groups
        .iter()
        .all(|g| g.status == GroupStatus::Paired));
}

#[test]
fn restricted_filters_match_hand_calculation_and_never_shrink_privacy_index() {
    // 5 行明细：
    // row2: 甲院, 一等, 通过, STU202601, 100.00  -> 纳入（边界 >= 100.00）
    // row3: 甲院, 一等, 通过, STU202602, 499.99  -> 纳入（边界 < 500.00）
    // row4: 甲院, 一等, 通过, STU202603, 500.00  -> 被 < 500.00 排除
    // row5: 甲院, 一等, 取消, STU_EXCLUDED, 200.00 -> 被 status == "通过" 排除，但隐私索引仍必须包含 STU_EXCLUDED！
    // row6: 乙院, 三等, 通过, STU202604, 200.00  -> 被 level in ["一等","二等"] 排除
    let src_sheet = format!(
        r#"<worksheet xmlns="{MAIN}"><sheetData>
        <row r="1">
          <c r="A1" t="inlineStr"><is><t>学院</t></is></c>
          <c r="B1" t="inlineStr"><is><t>等级</t></is></c>
          <c r="C1" t="inlineStr"><is><t>状态</t></is></c>
          <c r="D1" t="inlineStr"><is><t>学号</t></is></c>
          <c r="E1" t="inlineStr"><is><t>金额</t></is></c>
        </row>
        <row r="2"><c r="A2" t="inlineStr"><is><t>甲院</t></is></c><c r="B2" t="inlineStr"><is><t>一等</t></is></c><c r="C2" t="inlineStr"><is><t>通过</t></is></c><c r="D2" t="inlineStr"><is><t>STU202601</t></is></c><c r="E2"><v>100.00</v></c></row>
        <row r="3"><c r="A3" t="inlineStr"><is><t>甲院</t></is></c><c r="B3" t="inlineStr"><is><t>一等</t></is></c><c r="C3" t="inlineStr"><is><t>通过</t></is></c><c r="D3" t="inlineStr"><is><t>STU202602</t></is></c><c r="E3"><v>499.99</v></c></row>
        <row r="4"><c r="A4" t="inlineStr"><is><t>甲院</t></is></c><c r="B4" t="inlineStr"><is><t>一等</t></is></c><c r="C4" t="inlineStr"><is><t>通过</t></is></c><c r="D4" t="inlineStr"><is><t>STU202603</t></is></c><c r="E4"><v>500.00</v></c></row>
        <row r="5"><c r="A5" t="inlineStr"><is><t>甲院</t></is></c><c r="B5" t="inlineStr"><is><t>一等</t></is></c><c r="C5" t="inlineStr"><is><t>取消</t></is></c><c r="D5" t="inlineStr"><is><t>STU_EXCLUDED</t></is></c><c r="E5"><v>200.00</v></c></row>
        <row r="6"><c r="A6" t="inlineStr"><is><t>乙院</t></is></c><c r="B6" t="inlineStr"><is><t>三等</t></is></c><c r="C6" t="inlineStr"><is><t>通过</t></is></c><c r="D6" t="inlineStr"><is><t>STU202604</t></is></c><c r="E6"><v>200.00</v></c></row>
        </sheetData></worksheet>"#
    );
    // 发布表汇总正确，但隐藏表中泄露了被统计筛选排除掉的 STU_EXCLUDED！
    let pub_sheet = format!(
        r#"<worksheet xmlns="{MAIN}"><sheetData>
        <row r="1">
          <c r="A1" t="inlineStr"><is><t>学院</t></is></c>
          <c r="B1" t="inlineStr"><is><t>等级</t></is></c>
          <c r="C1" t="inlineStr"><is><t>人数</t></is></c>
          <c r="D1" t="inlineStr"><is><t>金额</t></is></c>
        </row>
        <row r="2"><c r="A2" t="inlineStr"><is><t>甲院</t></is></c><c r="B2" t="inlineStr"><is><t>一等</t></is></c><c r="C2"><v>2</v></c><c r="D2"><v>599.99</v></c></row>
        </sheetData></worksheet>"#
    );
    let leaked_hidden = format!(
        r#"<worksheet xmlns="{MAIN}"><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>STU_EXCLUDED</t></is></c></row></sheetData></worksheet>"#
    );
    let src_bytes = sheets(
        r#"<sheet name="原表" sheetId="1" r:id="s1"/>"#,
        &link("s1", "worksheet", "../s1.xml"),
        &[("s1.xml", &src_sheet)],
    );
    let dst_bytes = sheets(
        r#"<sheet name="公示" sheetId="1" r:id="s1"/><sheet name="草稿" sheetId="2" state="hidden" r:id="s2"/>"#,
        &format!(
            "{}{}",
            link("s1", "worksheet", "../s1.xml"),
            link("s2", "worksheet", "../s2.xml")
        ),
        &[("s1.xml", &pub_sheet), ("s2.xml", &leaked_hidden)],
    );

    let ctl = ScanControl::default();
    let mut src_wb = open_role(&src_bytes, Role::Source, &ctl)
        .0
        .workbook()
        .unwrap();
    let mut dst_wb = open_role(&dst_bytes, Role::Published, &ctl)
        .0
        .workbook()
        .unwrap();
    let src_cat = src_wb.catalog().unwrap();
    let dst_cat = dst_wb.catalog().unwrap();
    let src_b = src_wb
        .bind_range(
            &src_cat,
            Selection {
                sheet_order: 1,
                header_row: 1,
                data: CellRange {
                    first_row: 2,
                    last_row: 6,
                    first_col: 1,
                    last_col: 5,
                },
                columns: vec![1, 2, 3, 4, 5],
            },
        )
        .unwrap();
    let dst_b = dst_wb
        .bind_statistics(
            &dst_cat,
            Selection {
                sheet_order: 1,
                header_row: 1,
                data: CellRange {
                    first_row: 2,
                    last_row: 2,
                    first_col: 1,
                    last_col: 4,
                },
                columns: vec![1, 2, 3, 4],
            },
        )
        .unwrap();

    let plan = MultiGroupPlan::compile(
        &src_b,
        &dst_b,
        MultiRules {
            source_groups: vec![1, 2],
            published_groups: vec![1, 2],
            group_mode: GroupMode::Exact,
            exclude_hidden: false,
            filters: vec![
                FilterRule {
                    column: 3,
                    op: FilterOp::Eq(FilterValue::Text("通过".into())),
                },
                FilterRule {
                    column: 2,
                    op: FilterOp::In(vec![
                        FilterValue::Text("一等".into()),
                        FilterValue::Text("二等".into()),
                    ]),
                },
                FilterRule {
                    column: 5,
                    op: FilterOp::GreaterEqCents(10_000),
                },
                FilterRule {
                    column: 5,
                    op: FilterOp::LessThanCents(50_000),
                },
            ],
            count: Some(Count {
                mode: CountMode::Distinct(4),
                published: 3,
            }),
            money: Some(Money {
                source: 5,
                published: 4,
                source_unit: Currency::Yuan,
                published_unit: Currency::Yuan,
            }),
            total_mode: None,
            rounding: RoundingPolicy::default(),
        },
    )
    .unwrap();

    let (expected, fields) = plan
        .expected_with_fields(
            &mut src_wb,
            &src_cat,
            &[FieldSpec::new(4, Semantic::Identifier)],
        )
        .unwrap();
    // 筛选计数与手算完全一致
    assert_eq!(expected.filter_audit.total_rows, 5);
    assert_eq!(expected.filter_audit.included_rows, 2);
    assert_eq!(expected.filter_audit.excluded_rows, 3);
    assert_eq!(expected.filter_audit.per_rule_excluded, vec![1, 1, 0, 1]);
    assert_eq!(expected.amount, Reading::Value(59_999));

    let stat_report = plan
        .reconcile_published(&mut dst_wb, &dst_cat, &expected)
        .unwrap();
    assert!(!stat_report.has_differences());

    // 关键隐私不变量：虽然 STU_EXCLUDED 被统计筛选排除，隐私索引仍覆盖原表全范围并成功检出隐藏表泄露！
    assert_eq!(fields.reviews()[0].distinct, 5);
    let privacy = dst_wb.check_privacy(&dst_cat, &fields).unwrap();
    assert!(privacy
        .groups
        .iter()
        .any(|g| g.rule == PrivacyRule::Cell && g.distinct == 1));

    // 拒绝脚本/表达式注入
    assert!(serde_json::from_str::<FilterRule>(r#"{"column":1,"op":{"eval":"1==1"}}"#).is_err());
}
