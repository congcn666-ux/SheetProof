mod common;
use common::*;
use sheetproof_core::{
    engine::{Role, ScanControl},
    package::{Package, Workbook},
    spreadsheet::{Binding, CellRange, Selection},
    stats::*,
};
use std::{io::Cursor, path::Path};

const SOURCE: &[u8] = include_bytes!("../../../fixtures/synthetic/m0-02-source.xlsx");
const PUBLISHED: &[u8] = include_bytes!("../../../fixtures/synthetic/m0-02-published.xlsx");
fn workbook<'a>(bytes: &'a [u8], role: Role, c: &'a ScanControl) -> Workbook<'a, Cursor<&'a [u8]>> {
    Package::open(Cursor::new(bytes), Path::new("a.xlsx"), role, c)
        .unwrap()
        .workbook()
        .unwrap()
}
fn bind(data: &[u8], role: Role, last: u32) -> Binding {
    let control = ScanControl::default();
    let mut w = workbook(data, role, &control);
    let cat = w.catalog().unwrap();
    w.bind_statistics(
        &cat,
        Selection {
            sheet_order: 1,
            header_row: 1,
            data: CellRange::parse(&format!("A2:C{last}")).unwrap(),
            columns: vec![1, 2, 3],
        },
    )
    .unwrap()
}
fn config() -> Rules {
    Rules {
        source_group: 1,
        published_group: 1,
        count: Some(Count {
            mode: CountMode::Distinct(2),
            published: 2,
        }),
        money: Some(Money {
            source: 3,
            published: 3,
            source_unit: Currency::Yuan,
            published_unit: Currency::Yuan,
        }),
        total: Some(Total {
            row: 4,
            mode: TotalMode::GlobalDistinct,
        }),
        ..Rules::default()
    }
}
fn sheet(headers: &str, rows: &str, after: &str) -> Vec<u8> {
    let s = format!(
        r#"<worksheet xmlns="{MAIN}"><sheetData><row>{headers}</row>{rows}</sheetData>{after}</worksheet>"#
    );
    sheets(
        r#"<sheet name="A" sheetId="1" r:id="s"/>"#,
        &link("s", "worksheet", "../a.xml"),
        &[("a.xml", &s)],
    )
}
const HEAD: &str =
    r#"<c t="str"><v>学院</v></c><c t="str"><v>学号</v></c><c t="str"><v>金额</v></c>"#;
#[test]
fn two_roles_explicit_total_and_skip() {
    let src = bind(SOURCE, Role::Source, 5);
    let published = bind(PUBLISHED, Role::Published, 3);
    let plan = Plan::compile(&src, &published, config()).unwrap();
    let summary = plan.summary();
    for marker in [
        "2～5",
        "含隐藏行",
        "学号",
        "学院",
        "院系",
        "元",
        "第 4 行",
        "全局去重",
    ] {
        assert!(summary.contains(marker), "{marker}");
    }
    let c = ScanControl::default();
    let mut w = workbook(PUBLISHED, Role::Published, &c);
    let cat = w.catalog().unwrap();
    assert!(w.rebind(&cat, &published).is_ok());
    assert_eq!(Plan::NotRequested.summary(), "统计未请求");
    assert_eq!(
        Plan::compile(&published, &src, config()).err(),
        Some(PlanError::Role)
    );
}
#[test]
fn missing_keys_overlaps_and_units_are_rejected() {
    let src = bind(SOURCE, Role::Source, 5);
    let published = bind(PUBLISHED, Role::Published, 3);
    let check = |r| Plan::compile(&src, &published, r).err();
    let mut rules = config();
    rules.total.as_mut().unwrap().row = 3;
    assert_eq!(check(rules), Some(PlanError::TotalRow));
    let mut rules = config();
    rules.count.as_mut().unwrap().mode = CountMode::Distinct(0);
    assert_eq!(check(rules), Some(PlanError::Column));
    let mut rules = config();
    rules.count.as_mut().unwrap().mode = CountMode::Rows;
    assert_eq!(check(rules), Some(PlanError::TotalMode));
    let mut rules = config();
    rules.source_group = 4;
    assert_eq!(check(rules), Some(PlanError::Column));
    let mut rules = config();
    rules.published_group = 2;
    assert_eq!(check(rules), Some(PlanError::Column));
    let bytes = sheet(
        &HEAD.replace("金额", "金额（分）"),
        "<row><c><v>1</v></c></row>",
        "",
    );
    let fen = bind(&bytes, Role::Source, 2);
    assert_eq!(
        Plan::compile(&fen, &published, config()).err(),
        Some(PlanError::Unit)
    );
    let mut rules = config();
    rules.money.as_mut().unwrap().source_unit = Currency::Fen;
    assert!(Plan::compile(&fen, &published, rules).is_ok());
}

fn row(group: &str, key: &str, money: &str) -> String {
    format!(
        r#"<row><c t="str"><v>{group}</v></c><c t="str"><v>{key}</v></c><c><v>{money}</v></c></row>"#
    )
}
fn inspect_source(bytes: &[u8], last: u32, rules: Rules) -> RowAudit {
    let src = bind(bytes, Role::Source, last);
    let published = bind(PUBLISHED, Role::Published, 3);
    let plan = Plan::compile(&src, &published, rules).unwrap();
    let c = ScanControl::default();
    let mut wb = workbook(bytes, Role::Source, &c);
    let cat = wb.catalog().unwrap();
    plan.audit_rows(&mut wb, &cat).unwrap().unwrap()
}
#[test]
fn hidden_sparse_groups_never_fuzzy_merge() {
    let rows = row("甲院", "A", "1").replace("<row>", r#"<row hidden="1">"#)
        + &row(" 甲院 ", "B", "2")
        + &row("甲学院", "C", "3")
        + "<row/>";
    let data = sheet(HEAD, &rows, "");
    let a = inspect_source(&data, 7, config());
    assert_eq!((a.details, a.hidden, a.blank, a.excluded), (3, 1, 3, 0));
    assert_eq!(a.groups.len(), 3);
    assert_eq!(a.trim_collisions, 1);
    let mut r = config();
    r.group_mode = GroupMode::TrimConfirmed;
    let t = inspect_source(&data, 7, r);
    assert_eq!(
        (t.groups.len(), t.groups["甲院"], t.trim_collisions),
        (2, 2, 1)
    );
    r.exclude_hidden = true;
    let e = inspect_source(&data, 7, r);
    assert_eq!((e.details, e.excluded, e.groups["甲院"]), (2, 1, 1));
}
#[test]
fn missing_group_subtotal_and_designated_total_are_distinct() {
    let data = sheet(
        HEAD,
        &(row("甲", "A", "1") + &row("", "B", "1") + &row("小计", "", "2") + &row("合计", "", "2")),
        "",
    );
    let audit = inspect_source(&data, 5, config());
    assert_eq!(audit.details, 1);
    assert_eq!(audit.problems[&RowIssue::MissingGroup].rows, [3]);
    assert_eq!(audit.problems[&RowIssue::UnexpectedTotal].count, 2);
    let src = bind(SOURCE, Role::Source, 5);
    let published = bind(PUBLISHED, Role::Published, 3);
    let plan = Plan::compile(&src, &published, config()).unwrap();
    let c = ScanControl::default();
    let mut wb = workbook(PUBLISHED, Role::Published, &c);
    let cat = wb.catalog().unwrap();
    let p = plan.audit_rows(&mut wb, &cat).unwrap().unwrap();
    assert_eq!((p.details, p.total_seen), (2, true));
    assert!(p.problems.is_empty());
    assert!(Plan::NotRequested
        .audit_rows(&mut wb, &cat)
        .unwrap()
        .is_none());
}

fn expected(data: &[u8], last: u32, r: Rules) -> Expected {
    let src = bind(data, Role::Source, last);
    let published = bind(PUBLISHED, Role::Published, 3);
    let c = ScanControl::default();
    let mut wb = workbook(data, Role::Source, &c);
    let cat = wb.catalog().unwrap();
    Plan::compile(&src, &published, r)
        .unwrap()
        .expected(&mut wb, &cat)
        .unwrap()
        .unwrap()
}
#[test]
fn cross_group_distinct_is_not_sum_of_distinct_counts() {
    let e = expected(SOURCE, 5, config());
    let a = &e.groups["甲院"];
    let b = &e.groups["乙院"];
    assert_eq!(
        (a.rows, a.count, a.duplicates.count),
        (3, Reading::Value(2), 1)
    );
    assert_eq!(a.duplicates.rows, [3]);
    assert_eq!((b.rows, b.count), (1, Reading::Value(1)));
    assert_eq!(
        (e.group_sum, e.global),
        (Reading::Value(3), Reading::Value(2))
    );
    assert_eq!(e.audit.details, 4);
}
#[test]
fn missing_key_affects_distinct_but_not_row_count() {
    let rows = row("甲院", "", "1") + &row("乙院", "0001", "1") + &row("乙院", "1", "1");
    let data = sheet(HEAD, &rows, "");
    let e = expected(&data, 4, config());
    assert_eq!(e.groups["甲院"].count, Reading::Invalid(Reason::MissingKey));
    assert_eq!(e.groups["甲院"].bad_keys.rows, [2]);
    assert_eq!(e.groups["乙院"].count, Reading::Value(2));
    assert_eq!(e.global, Reading::Invalid(Reason::MissingKey));
    let mut r = config();
    r.count.as_mut().unwrap().mode = CountMode::Rows;
    r.total.as_mut().unwrap().mode = TotalMode::GroupSum;
    let e = expected(&data, 4, r);
    assert_eq!(e.groups["甲院"].count, Reading::Value(1));
    assert_eq!(e.group_sum, Reading::Value(3));
    assert_eq!(e.global, Reading::NotRequested);
}

#[test]
fn exact_decimal_cents_and_checked_overflow() {
    use Currency::*;
    assert_eq!(
        cents("0.10", Yuan).unwrap() + cents("0.20", Yuan).unwrap(),
        30
    );
    assert_eq!(cents("1", Yuan), cents("100", Fen));
    assert_eq!(cents("-0.01", Yuan), Ok(-1));
    assert_eq!(cents("1.20e-1", Yuan), Ok(12));
    assert_eq!(cents("0.005", Yuan), Err(Reason::SubCent));
    assert_eq!(cents("150.30000000000001", Yuan), Err(Reason::SubCent));
    assert_eq!(cents("", Yuan), Err(Reason::Blank));
    for v in ["1,000.00", "1.2.3", "NaN", "元100", "1e+", " 1 ", "-"] {
        assert_eq!(cents(v, Yuan), Err(Reason::Ambiguous));
    }
    assert_eq!(cents("9e999999", Yuan), Err(Reason::Overflow));
    assert_eq!(cents(&i128::MIN.to_string(), Fen), Ok(i128::MIN));
    let data = sheet(
        HEAD,
        &(row("甲", "A", &i128::MAX.to_string()) + &row("甲", "A", "1")),
        "",
    );
    let mut rules = config();
    rules.money.as_mut().unwrap().source_unit = Fen;
    let e = expected(&data, 3, rules);
    assert_eq!(e.groups["甲"].amount, Reading::Invalid(Reason::Overflow));
    assert_eq!(e.amount, Reading::Invalid(Reason::Overflow));
}
#[test]
fn repeated_student_amounts_count_each_award_and_invalid_cells_stay_local() {
    let e = expected(SOURCE, 5, config());
    assert_eq!(e.groups["甲院"].amount, Reading::Value(10030));
    assert_eq!(e.groups["乙院"].amount, Reading::Value(5000));
    assert_eq!(e.amount, Reading::Value(15030));
    for (cell, reason) in [
        ("<c/>", Reason::Blank),
        (r##"<c t="e"><v>#N/A</v></c>"##, Reason::CellError),
        (r#"<c t="str"><v>9,99</v></c>"#, Reason::Ambiguous),
        ("<c><v>0.005</v></c>", Reason::SubCent),
    ] {
        let data = sheet(
            HEAD,
            &(row("甲", "A", "2").replace("<c><v>2</v></c>", cell) + &row("乙", "B", "3")),
            "",
        );
        let e = expected(&data, 3, config());
        assert_eq!(e.groups["甲"].amount, Reading::Invalid(reason));
        assert_eq!(e.groups["甲"].count, Reading::Value(1));
        assert_eq!(e.groups["乙"].amount, Reading::Value(300));
        assert_eq!(e.amount, Reading::Invalid(reason));
    }
}

const EXACT: &[u8] = include_bytes!("../../../fixtures/synthetic/m3-05-exact.xlsx");
fn published(data: &[u8]) -> Published {
    let src = bind(SOURCE, Role::Source, 5);
    let dst = bind(data, Role::Published, 3);
    let plan = Plan::compile(&src, &dst, config()).unwrap();
    let c = ScanControl::default();
    let mut w = workbook(data, Role::Published, &c);
    let cat = w.catalog().unwrap();
    plan.published(&mut w, &cat).unwrap().unwrap()
}
#[test]
fn exact_and_subcent_totals_and_duplicate_rows() {
    assert_eq!(
        published(EXACT).total.unwrap().amount,
        Reading::Value(15030)
    );
    assert_eq!(
        published(PUBLISHED).total.unwrap().amount,
        Reading::Invalid(Reason::SubCent)
    );
    let data = sheet(
        HEAD,
        &(row("甲", "1.5", "3") + &row("甲", "-1", "") + &row("总计", "2", "3")),
        "",
    );
    let p = published(&data);
    let g = &p.groups["甲"];
    assert_eq!((g.len(), g[0].number, g[1].number), (2, 2, 3));
    assert_eq!(g[0].count, Reading::Invalid(Reason::FractionalCount));
    assert_eq!(g[1].count, Reading::Invalid(Reason::NegativeCount));
    assert_eq!(g[1].amount, Reading::Invalid(Reason::Blank));
}
#[test]
fn formula_cache_is_only_an_observation() {
    for saved in [2, 99] {
        let xml = format!(
            r#"<row><c t="str"><v>甲院</v></c><c><f>1+1</f><v>{saved}</v></c><c><f>1</f></c></row>"#
        );
        let data = sheet(
            HEAD,
            &(xml + &row("乙院", "1", "50") + &row("总计", "2", "150.30")),
            "",
        );
        let p = published(&data);
        let g = &p.groups["甲院"][0];
        assert_eq!(g.count, Reading::Observed(saved));
        assert_eq!(g.count_origin, Origin::Formula);
        assert_eq!(g.amount, Reading::Invalid(Reason::MissingCache));
        assert_eq!(
            expected(SOURCE, 5, config()).groups["甲院"].count,
            Reading::Value(2)
        );
    }
}
#[test]
fn pivot_output_is_observed_including_total() {
    let c = ScanControl::default();
    let mut w = workbook(
        include_bytes!("../../../fixtures/synthetic/m0-05-allowed-only.xlsx"),
        Role::Published,
        &c,
    );
    let cat = w.catalog().unwrap();
    let dst = w
        .bind_range(
            &cat,
            Selection {
                sheet_order: 1,
                header_row: 3,
                data: CellRange::parse("A4:B5").unwrap(),
                columns: vec![1, 2],
            },
        )
        .unwrap();
    let src = bind(SOURCE, Role::Source, 5);
    let rules = Rules {
        money: None,
        total: Some(Total {
            row: 6,
            mode: TotalMode::GroupSum,
        }),
        ..config()
    };
    let p = Plan::compile(&src, &dst, rules)
        .unwrap()
        .published(&mut w, &cat)
        .unwrap()
        .unwrap();
    assert_eq!(p.groups["甲院"][0].count_origin, Origin::Pivot);
    assert_eq!(p.groups["甲院"][0].count, Reading::Observed(2));
    assert_eq!(p.total.unwrap().count, Reading::Observed(3));
}

fn reconcile(src: &[u8], last: u32, dst: &[u8], rules: Rules) -> StatReport {
    let a = bind(src, Role::Source, last);
    let b = bind(dst, Role::Published, 3);
    let plan = Plan::compile(&a, &b, rules).unwrap();
    let c = ScanControl::default();
    let mut s = workbook(src, Role::Source, &c);
    let mut p = workbook(dst, Role::Published, &c);
    let sc = s.catalog().unwrap();
    let pc = p.catalog().unwrap();
    plan.reconcile(&mut s, &sc, &mut p, &pc).unwrap().unwrap()
}
fn offsetting() -> StatReport {
    let mut rows = String::new();
    for i in 0..84 {
        rows += &row(
            if i < 48 {
                "软件学院"
            } else {
                "教育学院"
            },
            &format!("ID{i}"),
            "2000",
        );
    }
    let src = sheet(HEAD, &rows, "");
    let dst = sheet(
        HEAD,
        &(row("软件学院", "46", "96000")
            + &row("教育学院", "38", "72000")
            + &row("总计", "84", "168000")),
        "",
    );
    reconcile(&src, 85, &dst, config())
}
#[test]
fn offsetting_groups_still_have_two_signed_differences() {
    let r = offsetting();
    let mut errors = vec![];
    for g in r.groups() {
        assert_eq!(g.status, GroupStatus::Paired);
        assert_eq!(g.amount.state, State::Equal);
        assert_eq!(g.count.code(), Some("STAT-COUNT"));
        errors.push((g.name, g.count.signed_delta().unwrap()));
    }
    errors.sort();
    assert_eq!(
        errors,
        vec![
            ("教育学院", "+2 人".to_string()),
            ("软件学院", "−2 人".to_string())
        ]
    );
}
#[test]
fn missing_extra_duplicate_and_one_cent_are_separate() {
    let dst = sheet(
        HEAD,
        &(row("甲院", "2", "100.29") + &row("丙院", "0", "0") + &row("总计", "2", "100.29")),
        "",
    );
    let r = reconcile(SOURCE, 5, &dst, config());
    assert_eq!(r.groups().count(), 3);
    for g in r.groups() {
        match g.name {
            "甲院" => {
                assert_eq!(g.amount.state, State::Different(-1));
                assert_eq!(g.amount.code(), Some("STAT-SUM"));
                assert_eq!(g.amount.signed_delta().unwrap(), "−0.01 元");
            }
            "乙院" => {
                assert_eq!(g.status, GroupStatus::Missing);
                assert_eq!(g.amount.state, State::Unknown);
                assert_eq!(g.code(), Some("STAT-GROUP"));
            }
            "丙院" => assert_eq!(g.status, GroupStatus::Extra),
            _ => panic!(),
        }
    }
    let dst = sheet(
        HEAD,
        &(row("甲院", "1", "50") + &row("甲院", "1", "50.30") + &row("总计", "2", "100.30")),
        "",
    );
    let r = reconcile(SOURCE, 5, &dst, config());
    let g = r.groups().find(|g| g.name == "甲院").unwrap();
    assert_eq!(g.status, GroupStatus::Duplicate);
    assert_eq!(g.count.state, State::Unknown);
    assert_eq!(g.published.len(), 2);
}

#[test]
fn totals_distinguish_additivity_from_global_distinct() {
    let r = offsetting();
    let t = r.totals();
    assert_eq!(t.declared.count.expected, Some(Reading::Value(84)));
    assert_eq!(t.declared.count.state, State::Equal);
    assert_eq!(r.groups().filter(|g| g.count.code().is_some()).count(), 2);
    let r = reconcile(SOURCE, 5, EXACT, config());
    let t = r.totals();
    assert_eq!(t.sums.count.expected, Some(Reading::Value(3)));
    assert_eq!(t.declared.count.expected, Some(Reading::Value(2)));
    assert_eq!(t.declared.count.state, State::Equal);
    assert_eq!(t.internal.count.state, State::NotRequested);
    assert_eq!(t.internal.amount.state, State::Equal);
    let mut rules = config();
    rules.total.as_mut().unwrap().mode = TotalMode::GroupSum;
    let t = reconcile(SOURCE, 5, EXACT, rules).totals();
    assert_eq!(t.internal.count.state, State::Different(-1));
    assert_eq!(t.declared.count.code(), Some("STAT-TOTAL"));
    rules.total = None;
    let t = reconcile(SOURCE, 5, EXACT, rules).totals();
    assert_eq!(t.internal.amount.state, State::NotRequested);
    assert_eq!(t.declared.amount.state, State::NotRequested);
    assert_eq!(t.sums.amount.state, State::Equal);
}
#[test]
fn wrong_missing_and_misidentified_totals() {
    for (label, state) in [
        ("总计", State::Different(1)),
        ("甲院", State::Unknown),
        ("", State::Unknown),
    ] {
        let mut rows = row("甲院", "2", "100.30") + &row("乙院", "1", "50");
        if !label.is_empty() {
            rows += &row(label, "2", "150.31")
        }
        let dst = sheet(HEAD, &rows, "");
        let t = reconcile(SOURCE, 5, &dst, config()).totals();
        assert_eq!(t.declared.amount.state, state);
        assert_eq!(t.internal.amount.state, state);
        assert_eq!(t.sums.amount.state, State::Equal);
        if label == "总计" {
            assert_eq!(t.declared.amount.code(), Some("STAT-TOTAL"));
        }
    }
}

#[test]
fn unknown_group_prevents_false_matches_and_false_extras() {
    let src = sheet(
        HEAD,
        &(row("甲院", "S001", "100.30") + &row("甲院", "S002", "0") + &row("", "S001", "50")),
        "",
    );
    let r = reconcile(&src, 4, EXACT, config());
    for g in r.groups() {
        assert_eq!(g.count.state, State::Unknown);
        assert_eq!(g.amount.state, State::Unknown);
        assert_eq!(g.code(), None);
    }
    assert_eq!(r.totals().declared.count.state, State::Unknown);
    let dst = sheet(
        HEAD,
        &(row("甲院", "2", "100.30") + &row("", "1", "50") + &row("总计", "2", "150.30")),
        "",
    );
    let r = reconcile(SOURCE, 5, &dst, config());
    assert!(r
        .groups()
        .all(|g| g.code().is_none() && g.amount.state == State::Unknown));
    assert_eq!(r.totals().internal.amount.state, State::Unknown);
}
#[test]
fn uncertain_amount_does_not_hide_other_discrepancies() {
    let src = sheet(
        HEAD,
        &(row("甲院", "S001", "0.005") + &row("乙院", "S002", "51")),
        "",
    );
    let r = reconcile(&src, 3, EXACT, config());
    let a = r.groups().find(|g| g.name == "甲院").unwrap();
    assert_eq!(a.count.state, State::Different(1));
    assert_eq!(a.amount.state, State::Unknown);
    let b = r.groups().find(|g| g.name == "乙院").unwrap();
    assert_eq!(b.count.state, State::Equal);
    assert_eq!(b.amount.state, State::Different(-100));
    assert_eq!(r.totals().declared.amount.state, State::Unknown);
    assert_eq!(r.totals().declared.count.state, State::Equal);
}

#[test]
fn merged_metrics_cache_and_real_difference_coexist() {
    let rows =
        r#"<row><c t="str"><v>甲院</v></c><c><f>1+1</f><v>2</v></c><c><v>100.30</v></c></row>"#
            .to_owned()
            + &row("乙院", "2", "50")
            + &row("总计", "2", "150.30");
    let dst = sheet(
        HEAD,
        &rows,
        r#"<mergeCells><mergeCell ref="C2:D2"/></mergeCells>"#,
    );
    let r = reconcile(SOURCE, 5, &dst, config());
    let a = r.groups().find(|g| g.name == "甲院").unwrap();
    assert_eq!(a.count.state, State::Observation(0));
    assert_eq!(a.amount.actual, Some(Reading::Invalid(Reason::Merged)));
    assert_eq!(a.amount.state, State::Unknown);
    let b = r.groups().find(|g| g.name == "乙院").unwrap();
    assert_eq!(b.amount.state, State::Equal);
    assert_eq!(b.count.state, State::Different(1));
    assert_eq!(r.totals().internal.amount.state, State::Unknown);
}
#[test]
fn merged_source_key_does_not_escape_strict_rebinding() {
    let rows = row("甲院", "S001", "100.30") + &row("乙院", "S002", "50");
    let src = sheet(
        HEAD,
        &rows,
        r#"<mergeCells><mergeCell ref="B2:B3"/></mergeCells>"#,
    );
    let c = ScanControl::default();
    let mut w = workbook(&src, Role::Source, &c);
    let cat = w.catalog().unwrap();
    let bound = bind(&src, Role::Source, 3);
    assert_eq!(
        w.rebind(&cat, &bound).err().unwrap().code,
        sheetproof_core::engine::Code::InvalidMerge
    );
    let r = reconcile(&src, 3, EXACT, config());
    assert!(r
        .groups()
        .all(|g| g.count.state == State::Unknown && g.amount.state == State::Equal));
    let src = sheet(
        HEAD,
        &rows,
        r#"<mergeCells><mergeCell ref="A2:A3"/></mergeCells>"#,
    );
    let r = reconcile(&src, 3, EXACT, config());
    assert_eq!(r.expected.audit.problems[&RowIssue::MergedGroup].count, 2);
    assert!(r.groups().all(|g| g.amount.state == State::Unknown));
    let src = sheet(
        HEAD,
        &rows,
        r#"<mergeCells><mergeCell ref="A1:B1"/></mergeCells>"#,
    );
    let mut w = workbook(&src, Role::Source, &c);
    let cat = w.catalog().unwrap();
    assert!(w.bind_statistics(&cat, bound.selection().clone()).is_err());
}

#[test]
fn source_pivot_cannot_supply_verified_detail() {
    let c = ScanControl::default();
    let mut w = workbook(
        include_bytes!("../../../fixtures/synthetic/m0-05-allowed-only.xlsx"),
        Role::Source,
        &c,
    );
    let cat = w.catalog().unwrap();
    let src = w
        .bind_statistics(
            &cat,
            Selection {
                sheet_order: 1,
                header_row: 3,
                data: CellRange::parse("A4:B5").unwrap(),
                columns: vec![1, 2],
            },
        )
        .unwrap();
    let dst = bind(EXACT, Role::Published, 3);
    let rules = Rules {
        money: None,
        total: None,
        count: Some(Count {
            mode: CountMode::Rows,
            published: 2,
        }),
        ..config()
    };
    let r = Plan::compile(&src, &dst, rules)
        .unwrap()
        .expected(&mut w, &cat)
        .unwrap()
        .unwrap();
    assert_eq!(r.group_sum, Reading::Invalid(Reason::UnknownGroup));
    assert_eq!(r.audit.problems[&RowIssue::PivotGroup].count, 2);
}

use std::{
    cell::Cell,
    io::{self, Read, Seek, SeekFrom},
};
struct Reader<'a>(Cursor<&'a [u8]>, &'a Cell<usize>);
impl Read for Reader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.0.read(buf)?;
        self.1.set(self.1.get() + n);
        Ok(n)
    }
}
impl Seek for Reader<'_> {
    fn seek(&mut self, p: SeekFrom) -> io::Result<u64> {
        self.0.seek(p)
    }
}
#[test]
fn shared_source_pass_counts_io_and_keeps_hidden_privacy_values() {
    use sheetproof_core::privacy::{FieldSpec, Semantic, ValueKind};
    let rows = row("甲院", "hidden", "10").replace("<row>", r#"<row hidden="1">"#)
        + &row("乙院", "visible", "50");
    let data = sheet(HEAD, &rows, "");
    let src = bind(&data, Role::Source, 3);
    let dst = bind(EXACT, Role::Published, 3);
    let plan = Plan::compile(
        &src,
        &dst,
        Rules {
            exclude_hidden: true,
            ..config()
        },
    )
    .unwrap();
    let control = ScanControl::default();
    let read = Cell::new(0);
    let open = || {
        Package::open(
            Reader(Cursor::new(&data), &read),
            Path::new("a.xlsx"),
            Role::Source,
            &control,
        )
        .unwrap()
        .workbook()
        .unwrap()
    };
    let mut one = open();
    let cat = one.catalog().unwrap();
    let a = plan.expected(&mut one, &cat).unwrap().unwrap();
    let single = read.replace(0);
    let mut both = open();
    let cat = both.catalog().unwrap();
    let (b, fields) = plan
        .expected_with_fields(&mut both, &cat, &[FieldSpec::new(2, Semantic::Identifier)])
        .unwrap();
    assert_eq!(read.get(), single);
    assert_eq!(a.amount, b.amount);
    assert_eq!(b.amount, Reading::Value(5000));
    assert_eq!(b.audit.excluded, 1);
    assert_eq!(fields.reviews()[0].distinct, 2);
    assert_eq!(
        fields.exact(ValueKind::Text, "hidden").unwrap()[0].sample_rows,
        &[2]
    );
}
#[test]
fn shared_source_pass_rejects_merged_prohibited_column() {
    use sheetproof_core::privacy::{FieldSpec, Semantic};
    let rows = row("甲院", "A", "10") + &row("乙院", "B", "50");
    let data = sheet(
        HEAD,
        &rows,
        r#"<mergeCells><mergeCell ref="B2:B3"/></mergeCells>"#,
    );
    let src = bind(&data, Role::Source, 3);
    let dst = bind(EXACT, Role::Published, 3);
    let plan = Plan::compile(&src, &dst, config()).unwrap();
    let control = ScanControl::default();
    let mut w = workbook(&data, Role::Source, &control);
    let cat = w.catalog().unwrap();
    let e = plan
        .expected_with_fields(&mut w, &cat, &[FieldSpec::new(2, Semantic::Identifier)])
        .err()
        .unwrap();
    assert_eq!(e.code, sheetproof_core::engine::Code::InvalidMerge);
}

#[test]
fn statistics_and_coverage_priorities() {
    use sheetproof_core::{
        engine::{Assessment, Cause, Decision, Statistics},
        privacy::{ObjectInventory, PrivacyReport},
    };
    let p = PrivacyReport {
        groups: vec![],
        caches: vec![],
        charts: vec![],
        detectors: Default::default(),
        objects: ObjectInventory { parts: vec![] },
        gaps: vec![],
    };
    let assess = |r: &StatReport| Assessment::evaluate(&p, Ok(Some(r)));
    let clean = assess(&reconcile(SOURCE, 5, EXACT, config()));
    assert_eq!(clean.statistics, Statistics::Equal);
    assert_eq!(clean.decision, Decision::Clear);
    assert_eq!(clean.runtime_exit(), 0);
    let diff = assess(&offsetting());
    assert_eq!(diff.statistics, Statistics::Different);
    assert_eq!(diff.runtime_exit(), 1);
    let partial = assess(&reconcile(SOURCE, 5, PUBLISHED, config()));
    assert_eq!(partial.statistics, Statistics::Incomplete);
    assert_eq!(partial.runtime_exit(), 4);
    let data = sheet(
        HEAD,
        &(row("甲院", "3", "100.30") + &row("乙院", "1", "50") + &row("总计", "2", "150.301")),
        "",
    );
    let mixed = assess(&reconcile(SOURCE, 5, &data, config()));
    assert_eq!(mixed.statistics, Statistics::Different);
    assert_eq!(mixed.decision, Decision::Fix);
    assert!(mixed.reasons.contains(&Cause::MetricGap));
    assert_eq!(mixed.runtime_exit(), 4);
}

#[test]
fn joined_publication_has_one_cell_stream_and_keeps_outside_evidence() {
    use sheetproof_core::privacy::{FieldSpec, Semantic};
    let src = bind(SOURCE, Role::Source, 5);
    let c = ScanControl::default();
    let mut s = workbook(SOURCE, Role::Source, &c);
    let sc = s.catalog().unwrap();
    let fields = s
        .source_fields(&sc, &src, &[FieldSpec::new(2, Semantic::Identifier)])
        .unwrap();
    let bytes = sheet(
        HEAD,
        &(row("甲院", "2", "100.30")
            + &row("乙院", "1", "50")
            + &row("总计", "2", "150.30")
            + &row("S001", "", "")),
        "",
    );
    let dst = bind(&bytes, Role::Published, 3);
    let plan = Plan::compile(&src, &dst, config()).unwrap();
    let read = Cell::new(0);
    let open = || {
        Package::open(
            Reader(Cursor::new(&bytes), &read),
            Path::new("a.xlsx"),
            Role::Published,
            &c,
        )
        .unwrap()
        .workbook()
        .unwrap()
    };
    let mut separate = open();
    let cat = separate.catalog().unwrap();
    let separate_privacy = separate.check_privacy(&cat, &fields).unwrap();
    let separate_stats = plan.published(&mut separate, &cat).unwrap().unwrap();
    let sheet_size = separate
        .parts()
        .iter()
        .find(|p| p.name() == "a.xml")
        .unwrap()
        .compressed_bytes();
    let before = read.replace(0);
    let mut w = open();
    let cat = w.catalog().unwrap();
    let (privacy, published) = plan.scan_published(&mut w, &cat, &fields).unwrap();
    assert!(read.get() + sheet_size as usize <= before);
    assert_eq!(privacy.groups.len(), separate_privacy.groups.len());
    assert_eq!(
        published.as_ref().unwrap().as_ref().unwrap().audit.groups,
        separate_stats.audit.groups
    );
    let p = published.unwrap().unwrap();
    assert_eq!(p.groups.len(), 2);
    assert_eq!(p.total.unwrap().amount, Reading::Value(15030));
    assert!(privacy
        .groups
        .iter()
        .any(|g| g.samples.iter().any(
            |s| matches!(s.site,sheetproof_core::privacy::Site::Cell(c) if c.position.row==5)
        )));
}

#[test]
fn local_statistics_paginate_differences_and_unknowns_separately() {
    use sheetproof_core::report::{StatEvidence, StatLocation};
    let r = offsetting();
    let first = r.issues(0, 1);
    assert_eq!((first.total, first.items.len()), (2, 1));
    let second = r.issues(1, 1);
    let mut index = 0;
    for issue in first.items.iter().chain(second.items.iter()) {
        assert_eq!(issue.rule, "STAT-COUNT");
        assert!(!issue.advice.is_empty());
        let StatLocation::Group { ordinal, name } = issue.location else {
            panic!()
        };
        assert!(ordinal > index);
        index = ordinal;
        let StatEvidence::Metric(v) = issue.evidence else {
            panic!()
        };
        assert_eq!(
            v.signed_delta().unwrap(),
            if name == "软件学院" {
                "−2 人"
            } else {
                "+2 人"
            }
        );
        assert_eq!(issue.published_rows.len(), 1);
    }
    assert_eq!(reconcile(SOURCE, 5, EXACT, config()).issues(0, 50).total, 0);
    let r = reconcile(SOURCE, 5, PUBLISHED, config());
    let issues = r.issues(0, 50);
    assert_eq!(issues.total, 2);
    assert!(issues
        .items
        .iter()
        .all(|i| i.rule == "COVER-READ" && !i.advice.is_empty()));
    let data = sheet(
        HEAD,
        &(row("", "1", "50") + &row("甲院", "2", "100.30") + &row("总计", "2", "150.30")),
        "",
    );
    let r = reconcile(SOURCE, 5, &data, config());
    assert!(r
        .issues(0, 50)
        .items
        .iter()
        .any(|i| matches!(i.evidence,StatEvidence::Rows(RowIssue::MissingGroup,p) if p.rows==[2])));
}
