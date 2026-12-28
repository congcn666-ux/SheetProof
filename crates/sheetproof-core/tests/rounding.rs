use sheetproof_core::stats::{
    aggregate_with_rounding, compare_with_tolerance, MultiRules, Reason, RoundingMethod,
    RoundingPolicy, RoundingStage, ToleranceStatus,
};

#[test]
fn two_half_cent_entries_yield_002_per_row_and_001_after_sum() {
    let items = ["0.005", "0.005"];

    // 逐行四舍五入：每笔 0.005 -> 0.01，合计 0.02 元（2 分）
    let per_row = RoundingPolicy {
        stage: RoundingStage::PerRow,
        precision: 2,
        method: RoundingMethod::HalfUp,
        tolerance: 0,
    };
    assert_eq!(aggregate_with_rounding(&items, per_row).unwrap(), 2);

    // 汇总后四舍五入：先精确合计 0.010 -> 0.01 元（1 分）
    let after_sum = RoundingPolicy {
        stage: RoundingStage::AfterSum,
        precision: 2,
        method: RoundingMethod::HalfUp,
        tolerance: 0,
    };
    assert_eq!(aggregate_with_rounding(&items, after_sum).unwrap(), 1);

    // 银行家舍入对比：0.015 -> 0.02（偶），0.025 -> 0.02（偶）
    let half_even = RoundingPolicy {
        stage: RoundingStage::PerRow,
        precision: 2,
        method: RoundingMethod::HalfEven,
        tolerance: 0,
    };
    assert_eq!(
        aggregate_with_rounding(&["0.015", "0.025"], half_even).unwrap(),
        4
    );

    // 默认严格模式：0.005 逐行必须报 SubCent 拒绝隐式舍入
    let strict_per_row = RoundingPolicy {
        stage: RoundingStage::PerRow,
        precision: 2,
        method: RoundingMethod::Strict,
        tolerance: 0,
    };
    assert_eq!(
        aggregate_with_rounding(&items, strict_per_row).err(),
        Some(Reason::SubCent)
    );
}

#[test]
fn tolerance_boundary_distinguishes_at_limit_vs_exceeded_and_preserves_raw_difference() {
    let policy = RoundingPolicy {
        stage: RoundingStage::AfterSum,
        precision: 2,
        method: RoundingMethod::HalfUp,
        tolerance: 1, // 允许 1 分容差
    };

    // 精确相等
    let exact = compare_with_tolerance(15030, 15030, policy).unwrap();
    assert_eq!(exact.status, ToleranceStatus::ExactEqual);
    assert!(exact.within_tolerance);
    assert_eq!(exact.raw_difference, 0);

    // 恰在容差边界（+1 分 / -1 分）：标记 WithinTolerance，同时保留原始有符号差额
    let at_pos = compare_with_tolerance(15030, 15031, policy).unwrap();
    assert_eq!(at_pos.status, ToleranceStatus::WithinTolerance);
    assert!(at_pos.within_tolerance);
    assert_eq!(at_pos.raw_difference, 1);

    let at_neg = compare_with_tolerance(15030, 15029, policy).unwrap();
    assert_eq!(at_neg.status, ToleranceStatus::WithinTolerance);
    assert!(at_neg.within_tolerance);
    assert_eq!(at_neg.raw_difference, -1);

    // 超出容差（+2 分 / -2 分）：标记 ExceededTolerance，保留原始差额
    let over_pos = compare_with_tolerance(15030, 15032, policy).unwrap();
    assert_eq!(over_pos.status, ToleranceStatus::ExceededTolerance);
    assert!(!over_pos.within_tolerance);
    assert_eq!(over_pos.raw_difference, 2);

    let over_neg = compare_with_tolerance(15030, 15028, policy).unwrap();
    assert_eq!(over_neg.status, ToleranceStatus::ExceededTolerance);
    assert!(!over_neg.within_tolerance);
    assert_eq!(over_neg.raw_difference, -2);
}

#[test]
fn legacy_template_without_rounding_defaults_to_strict_zero_tolerance() {
    let legacy_json = r#"{
        "source_groups": [1],
        "published_groups": [1],
        "group_mode": "exact",
        "exclude_hidden": false,
        "filters": [],
        "count": null,
        "money": null,
        "total_mode": null
    }"#;
    let parsed: MultiRules = serde_json::from_str(legacy_json).unwrap();
    assert_eq!(parsed.rounding.method, RoundingMethod::Strict);
    assert_eq!(parsed.rounding.tolerance, 0);
    assert_eq!(parsed.rounding.precision, 2);

    // Strict 模式不允许非零容差
    let invalid = RoundingPolicy {
        method: RoundingMethod::Strict,
        tolerance: 1,
        ..RoundingPolicy::default()
    };
    assert_eq!(invalid.validate().err(), Some(Reason::Unsupported));
}
