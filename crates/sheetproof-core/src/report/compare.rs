//! 会话内复查结果比较。按规则、原表字段与可确认的逻辑对象比较，
//! 区分仍存在、已解决、新增、范围变化（规则扩大）和无法比较。
//! 绝不把未完整检查、读取失败或覆盖收窄误判为已解决。
use super::{
    Baseline, Compatibility, CoverageBaseline, EvidenceCount, IncomparableReason, LocationKey,
    PrivacyBaselineItem, StatBaselineItem, StatMetric, StatTarget,
};
use crate::{
    engine::{Role, Statistics},
    privacy::PrivacyRule,
    stats::GroupStatus,
};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RecheckDomain {
    Privacy,
    Statistics,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RecheckStatus {
    StillPresent,
    Resolved,
    NewIssue,
    ScopeExpanded,
    Uncomparable,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RecheckItem {
    pub domain: RecheckDomain,
    pub status: RecheckStatus,
    pub rule: String,
    pub label: String,
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RecheckComparison {
    pub compatibility: Compatibility,
    pub still_present: usize,
    pub resolved: usize,
    pub new_issues: usize,
    pub scope_expanded: usize,
    pub uncomparable: usize,
    pub items: Vec<RecheckItem>,
}

impl RecheckComparison {
    fn from_items(compatibility: Compatibility, items: Vec<RecheckItem>) -> Self {
        let mut still_present = 0;
        let mut resolved = 0;
        let mut new_issues = 0;
        let mut scope_expanded = 0;
        let mut uncomparable = 0;
        for item in &items {
            match item.status {
                RecheckStatus::StillPresent => still_present += 1,
                RecheckStatus::Resolved => resolved += 1,
                RecheckStatus::NewIssue => new_issues += 1,
                RecheckStatus::ScopeExpanded => scope_expanded += 1,
                RecheckStatus::Uncomparable => uncomparable += 1,
            }
        }
        Self {
            compatibility,
            still_present,
            resolved,
            new_issues,
            scope_expanded,
            uncomparable,
            items,
        }
    }
}

fn reason_label(reason: IncomparableReason) -> &'static str {
    match reason {
        IncomparableReason::SourceChanged => "原表内容已变化",
        IncomparableReason::SourceAreaChanged => "原表工作表、表头行或数据范围已变化",
        IncomparableReason::DetectorChanged => "检测器或规则版本已变化",
        IncomparableReason::FieldsChanged => "禁发字段列表、语义或排除项已变化",
        IncomparableReason::StatisticsChanged => "统计口径已变化或已关闭",
        IncomparableReason::BudgetNarrowed => "扫描资源预算已收窄",
    }
}

fn location_label(loc: &LocationKey) -> String {
    match loc {
        LocationKey::Sheet(name) => format!("工作表「{name}」"),
        LocationKey::PivotCache(users) if users.is_empty() => "透视缓存（归属未知）".into(),
        LocationKey::PivotCache(users) => {
            let names: Vec<_> = users
                .iter()
                .map(|(sheet, pivot)| {
                    if sheet.is_empty() {
                        pivot.clone()
                    } else {
                        format!("{sheet} → {pivot}")
                    }
                })
                .collect();
            format!("透视缓存（{}）", names.join("、"))
        }
        LocationKey::SharedStrings => "共享字符串表".into(),
        LocationKey::Text(Some(sheet)) => format!("工作表「{sheet}」附加文本"),
        LocationKey::Text(None) => "工作簿附加文本".into(),
        LocationKey::Unmapped(part) => format!("部件 {part}"),
    }
}

fn privacy_label(item: &PrivacyBaselineItem, field_only: bool) -> String {
    let field = if item.field_title.is_empty() {
        format!("第 {} 列", item.source_column)
    } else {
        format!("第 {} 列「{}」", item.source_column, item.field_title)
    };
    if field_only {
        format!("{field}（字段级）")
    } else {
        format!("{field} · {}", location_label(&item.location))
    }
}

fn total_positions(evidence: &[EvidenceCount]) -> (u64, bool) {
    let mut sum = 0u64;
    let mut lower = false;
    for e in evidence {
        sum = sum.saturating_add(e.positions);
        lower |= e.lower_bound;
    }
    (sum, lower)
}

fn max_distinct(evidence: &[EvidenceCount]) -> (usize, bool) {
    let mut peak = 0usize;
    let mut lower = false;
    for e in evidence {
        peak = peak.max(e.distinct);
        lower |= e.lower_bound;
    }
    (peak, lower)
}

fn count_text(n: u64, lower: bool) -> String {
    if lower {
        format!("至少 {n}")
    } else {
        n.to_string()
    }
}

fn still_present_detail(
    old_pos: (u64, bool),
    new_pos: (u64, bool),
    new_distinct: (usize, bool),
    field_fallback: bool,
) -> String {
    let prefix = if field_fallback {
        "工作表或部件位置已变化，按字段级比较："
    } else {
        ""
    };
    let trend = if old_pos.0 > new_pos.0 {
        format!(
            "命中位置从 {} 降到 {}，仍存在（当前 {} 个不同值，无法确认人员同一性，仅比较数量）。",
            count_text(old_pos.0, old_pos.1),
            count_text(new_pos.0, new_pos.1),
            count_text(new_distinct.0 as u64, new_distinct.1)
        )
    } else if old_pos.0 < new_pos.0 {
        format!(
            "命中位置从 {} 增至 {}，仍存在（当前 {} 个不同值）。",
            count_text(old_pos.0, old_pos.1),
            count_text(new_pos.0, new_pos.1),
            count_text(new_distinct.0 as u64, new_distinct.1)
        )
    } else {
        format!(
            "命中位置仍为 {}（当前 {} 个不同值）。",
            count_text(new_pos.0, new_pos.1),
            count_text(new_distinct.0 as u64, new_distinct.1)
        )
    };
    format!("{prefix}{trend}")
}

fn locations_match(old: &LocationKey, new: &LocationKey) -> bool {
    match (old, new) {
        (LocationKey::Sheet(a), LocationKey::Sheet(b)) => a == b,
        (LocationKey::SharedStrings, LocationKey::SharedStrings) => true,
        (LocationKey::Text(Some(a)), LocationKey::Text(Some(b))) => a == b,
        (LocationKey::Text(None), LocationKey::Text(None)) => true,
        (LocationKey::PivotCache(a), LocationKey::PivotCache(b)) => {
            !a.is_empty() && !b.is_empty() && !a.is_disjoint(b)
        }
        _ => false,
    }
}

fn coverage_narrowed(old: &CoverageBaseline, new: &CoverageBaseline) -> bool {
    new.objects
        .iter()
        .any(|(kind, &count)| count > old.objects.get(kind).copied().unwrap_or(0))
}

fn can_confirm_privacy_resolved(
    old_cov: &CoverageBaseline,
    new_cov: &CoverageBaseline,
    item: &PrivacyBaselineItem,
) -> Result<&'static str, &'static str> {
    if new_cov.field_gaps.contains(&item.source_column) {
        return Err("原表对应禁发字段存在读取或精度缺口，无法确认是否已解决。");
    }
    if !new_cov.complete_privacy_parts {
        return Err("新发布文件存在读取失败、断链或未完整检查的部件，无法确认原问题已解决。");
    }
    if coverage_narrowed(old_cov, new_cov) {
        return Err("新发布文件新增了未检查的对象，检测覆盖面收窄，无法确认原问题已解决。");
    }
    if item.rule == PrivacyRule::Pivot || matches!(item.location, LocationKey::PivotCache(_)) {
        if new_cov.pivot_cache_count == 0 {
            return Ok("新包清单已确认不包含透视缓存，且已完成该字段全包检查，原问题已解决。");
        }
        return Ok("已完成新包全部透视缓存与支持部件检查，原命中已清除。");
    }
    Ok("新发布文件在可比范围内已完成全包检查，原命中已消失。")
}

fn stat_label(item: &StatBaselineItem) -> String {
    let target = match &item.target {
        StatTarget::Group(name) => format!("分组「{name}」"),
        StatTarget::GroupSums => "分组合计".into(),
        StatTarget::Declared => "总计行".into(),
        StatTarget::Internal => "发布表内部合计".into(),
        StatTarget::Rows(Role::Source) => "原表明细".into(),
        StatTarget::Rows(Role::Published) => "发布表明细".into(),
    };
    let metric = match item.metric {
        StatMetric::Group(GroupStatus::Missing) => "缺少分组",
        StatMetric::Group(GroupStatus::Extra) => "多出分组",
        StatMetric::Group(GroupStatus::Duplicate) => "重复分组",
        StatMetric::Group(_) => "分组异常",
        StatMetric::Count => "人数",
        StatMetric::Amount => "金额",
        StatMetric::Rows(_) => "明细读取",
    };
    format!("{target} · {metric}")
}

impl Baseline {
    /// 按规则、原表字段与可确认的逻辑对象比较前后两次复查基线。
    pub fn compare(&self, next: &Baseline, compatibility: Compatibility) -> RecheckComparison {
        let mut items = Vec::new();

        if let Compatibility::Incomparable { reason } = compatibility {
            let detail = format!("无法与上一版本比较：{}。", reason_label(reason));
            for old in self.privacy_items() {
                items.push(RecheckItem {
                    domain: RecheckDomain::Privacy,
                    status: RecheckStatus::Uncomparable,
                    rule: old.rule.id().into(),
                    label: privacy_label(old, false),
                    detail: detail.clone(),
                });
            }
            for old in self.stat_items() {
                items.push(RecheckItem {
                    domain: RecheckDomain::Statistics,
                    status: RecheckStatus::Uncomparable,
                    rule: old.rule.into(),
                    label: stat_label(old),
                    detail: detail.clone(),
                });
            }
            return RecheckComparison::from_items(compatibility, items);
        }

        let (added_cols, added_stats): (BTreeSet<u16>, bool) = match &compatibility {
            Compatibility::Expanded {
                added_columns,
                added_statistics,
            } => (added_columns.iter().copied().collect(), *added_statistics),
            _ => (BTreeSet::new(), false),
        };

        // 1. 隐私问题比较：先分离规则扩大新增的列，其余按 (rule, source_column) 分桶。
        let mut old_buckets: BTreeMap<(PrivacyRule, u16), Vec<&PrivacyBaselineItem>> =
            BTreeMap::new();
        for old in self.privacy_items() {
            old_buckets
                .entry((old.rule, old.source_column))
                .or_default()
                .push(old);
        }
        let mut new_buckets: BTreeMap<(PrivacyRule, u16), Vec<&PrivacyBaselineItem>> =
            BTreeMap::new();
        for cur in next.privacy_items() {
            if added_cols.contains(&cur.source_column) {
                let (pos, lower) = total_positions(&cur.evidence);
                let (dist, d_lower) = max_distinct(&cur.evidence);
                items.push(RecheckItem {
                    domain: RecheckDomain::Privacy,
                    status: RecheckStatus::ScopeExpanded,
                    rule: cur.rule.id().into(),
                    label: privacy_label(cur, false),
                    detail: format!(
                        "规则扩大新增禁发字段引入的发现（{} 个位置，{} 个不同值）。",
                        count_text(pos, lower),
                        count_text(dist as u64, d_lower)
                    ),
                });
            } else {
                new_buckets
                    .entry((cur.rule, cur.source_column))
                    .or_default()
                    .push(cur);
            }
        }

        let all_keys: BTreeSet<(PrivacyRule, u16)> = old_buckets
            .keys()
            .chain(new_buckets.keys())
            .copied()
            .collect();

        for key in all_keys {
            let olds = old_buckets.get(&key).map(Vec::as_slice).unwrap_or(&[]);
            let news = new_buckets.get(&key).map(Vec::as_slice).unwrap_or(&[]);

            if olds.is_empty() {
                for cur in news {
                    let (pos, lower) = total_positions(&cur.evidence);
                    let (dist, d_lower) = max_distinct(&cur.evidence);
                    items.push(RecheckItem {
                        domain: RecheckDomain::Privacy,
                        status: RecheckStatus::NewIssue,
                        rule: cur.rule.id().into(),
                        label: privacy_label(cur, false),
                        detail: format!(
                            "可比范围内新增命中（{} 个位置，{} 个不同值）。",
                            count_text(pos, lower),
                            count_text(dist as u64, d_lower)
                        ),
                    });
                }
                continue;
            }

            if news.is_empty() {
                for old in olds {
                    let (status, detail) =
                        match can_confirm_privacy_resolved(self.coverage(), next.coverage(), old) {
                            Ok(msg) => (RecheckStatus::Resolved, msg.into()),
                            Err(msg) => (RecheckStatus::Uncomparable, msg.into()),
                        };
                    items.push(RecheckItem {
                        domain: RecheckDomain::Privacy,
                        status,
                        rule: old.rule.id().into(),
                        label: privacy_label(old, false),
                        detail,
                    });
                }
                continue;
            }

            // 双方在该 (rule, source_column) 下都有命中：先做可靠逻辑对象配对。
            let mut matched_old = vec![false; olds.len()];
            let mut matched_new = vec![false; news.len()];

            for (oi, old) in olds.iter().enumerate() {
                if let Some(ni) = news
                    .iter()
                    .enumerate()
                    .find(|&(ni, cur)| {
                        !matched_new[ni] && locations_match(&old.location, &cur.location)
                    })
                    .map(|(ni, _)| ni)
                {
                    matched_old[oi] = true;
                    matched_new[ni] = true;
                    let cur = news[ni];
                    items.push(RecheckItem {
                        domain: RecheckDomain::Privacy,
                        status: RecheckStatus::StillPresent,
                        rule: cur.rule.id().into(),
                        label: privacy_label(cur, false),
                        detail: still_present_detail(
                            total_positions(&old.evidence),
                            total_positions(&cur.evidence),
                            max_distinct(&cur.evidence),
                            false,
                        ),
                    });
                }
            }

            let rem_old: Vec<_> = olds
                .iter()
                .enumerate()
                .filter(|&(i, _)| !matched_old[i])
                .map(|(_, item)| *item)
                .collect();
            let rem_new: Vec<_> = news
                .iter()
                .enumerate()
                .filter(|&(i, _)| !matched_new[i])
                .map(|(_, item)| *item)
                .collect();

            if !rem_old.is_empty() && !rem_new.is_empty() {
                // 位置重命名或部件编号变化且无可靠映射时，退回到字段级聚合比较，避免虚报解决+新增。
                let old_sum = rem_old.iter().fold((0u64, false), |acc, it| {
                    let (p, l) = total_positions(&it.evidence);
                    (acc.0.saturating_add(p), acc.1 || l)
                });
                let new_sum = rem_new.iter().fold((0u64, false), |acc, it| {
                    let (p, l) = total_positions(&it.evidence);
                    (acc.0.saturating_add(p), acc.1 || l)
                });
                let new_dist = rem_new.iter().fold((0usize, false), |acc, it| {
                    let (d, l) = max_distinct(&it.evidence);
                    (acc.0.max(d), acc.1 || l)
                });
                items.push(RecheckItem {
                    domain: RecheckDomain::Privacy,
                    status: RecheckStatus::StillPresent,
                    rule: rem_new[0].rule.id().into(),
                    label: privacy_label(rem_new[0], true),
                    detail: still_present_detail(old_sum, new_sum, new_dist, true),
                });
            } else {
                for old in rem_old {
                    let (status, detail) =
                        match can_confirm_privacy_resolved(self.coverage(), next.coverage(), old) {
                            Ok(msg) => (RecheckStatus::Resolved, msg.into()),
                            Err(msg) => (RecheckStatus::Uncomparable, msg.into()),
                        };
                    items.push(RecheckItem {
                        domain: RecheckDomain::Privacy,
                        status,
                        rule: old.rule.id().into(),
                        label: privacy_label(old, false),
                        detail,
                    });
                }
                for cur in rem_new {
                    let (pos, lower) = total_positions(&cur.evidence);
                    let (dist, d_lower) = max_distinct(&cur.evidence);
                    items.push(RecheckItem {
                        domain: RecheckDomain::Privacy,
                        status: RecheckStatus::NewIssue,
                        rule: cur.rule.id().into(),
                        label: privacy_label(cur, false),
                        detail: format!(
                            "可比范围内新增命中（{} 个位置，{} 个不同值）。",
                            count_text(pos, lower),
                            count_text(dist as u64, d_lower)
                        ),
                    });
                }
            }
        }

        // 2. 统计问题比较
        if added_stats {
            for cur in next.stat_items() {
                items.push(RecheckItem {
                    domain: RecheckDomain::Statistics,
                    status: RecheckStatus::ScopeExpanded,
                    rule: cur.rule.into(),
                    label: stat_label(cur),
                    detail: "本次复查新增统计核对，该问题属于范围变化。".into(),
                });
            }
        } else if self.statistics_requested() && next.statistics_requested() {
            let old_stats: BTreeMap<(StatTarget, StatMetric), &StatBaselineItem> = self
                .stat_items()
                .iter()
                .map(|s| ((s.target.clone(), s.metric), s))
                .collect();
            let new_stats: BTreeMap<(StatTarget, StatMetric), &StatBaselineItem> = next
                .stat_items()
                .iter()
                .map(|s| ((s.target.clone(), s.metric), s))
                .collect();
            let stat_complete = matches!(
                next.coverage().statistics,
                Statistics::Equal | Statistics::Different
            );

            for (key, old) in &old_stats {
                if new_stats.contains_key(key) {
                    items.push(RecheckItem {
                        domain: RecheckDomain::Statistics,
                        status: RecheckStatus::StillPresent,
                        rule: old.rule.into(),
                        label: stat_label(old),
                        detail: "该统计差异或异常在新版本中依然存在。".into(),
                    });
                } else if stat_complete {
                    items.push(RecheckItem {
                        domain: RecheckDomain::Statistics,
                        status: RecheckStatus::Resolved,
                        rule: old.rule.into(),
                        label: stat_label(old),
                        detail: "新版本统计已完成核对，该项差异已解决。".into(),
                    });
                } else {
                    items.push(RecheckItem {
                        domain: RecheckDomain::Statistics,
                        status: RecheckStatus::Uncomparable,
                        rule: old.rule.into(),
                        label: stat_label(old),
                        detail: "新版本统计未能完整核对，无法确认该差异是否已解决。".into(),
                    });
                }
            }
            for (key, cur) in &new_stats {
                if !old_stats.contains_key(key) {
                    items.push(RecheckItem {
                        domain: RecheckDomain::Statistics,
                        status: RecheckStatus::NewIssue,
                        rule: cur.rule.into(),
                        label: stat_label(cur),
                        detail: "新版本统计核对中发现的新增差异或异常。".into(),
                    });
                }
            }
        }

        RecheckComparison::from_items(compatibility, items)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        engine::{Role, ScanControl, Session},
        package::SelectedInput,
        policy::Policy,
    };
    use std::io::Write;
    use std::path::Path;

    fn skip_policy_bytes() -> Vec<u8> {
        let mut doc: serde_json::Value =
            serde_json::from_slice(include_bytes!("../../../../fixtures/policies/t01.json"))
                .unwrap();
        doc["statistics"] = serde_json::json!("off");
        doc["automation"]["require_statistics"] = serde_json::json!(false);
        serde_json::to_vec(&doc).unwrap()
    }

    fn capture(
        source: &Path,
        published: &Path,
        policy_bytes: &[u8],
    ) -> (SelectedInput, Policy, Baseline) {
        let src = SelectedInput::open(source, Role::Source, &ScanControl::default()).unwrap();
        let dst = SelectedInput::open(published, Role::Published, &ScanControl::default()).unwrap();
        let policy = Policy::parse(policy_bytes).unwrap();
        let report = Session::new(&policy)
            .run_selected(&src, &dst, |_| {})
            .unwrap();
        let base = Baseline::capture(&src, &policy, &report);
        (src, policy, base)
    }

    fn make_xlsx(path: &Path, sheet_name: &str, rows: &[&str]) {
        let file = std::fs::File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let opts = zip::write::SimpleFileOptions::default();
        let mut add = |name: &str, body: &str| {
            zip.start_file(name, opts).unwrap();
            zip.write_all(body.as_bytes()).unwrap();
        };
        add(
            "[Content_Types].xml",
            r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#,
        );
        add(
            "_rels/.rels",
            r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#,
        );
        add(
            "xl/workbook.xml",
            &format!(
                r#"<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="{sheet_name}" sheetId="1" r:id="rId1"/></sheets></workbook>"#
            ),
        );
        add(
            "xl/_rels/workbook.xml.rels",
            r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#,
        );
        let mut xml = String::from(
            r#"<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>"#,
        );
        for (idx, r) in rows.iter().enumerate() {
            xml.push_str(&format!(r#"<row r="{}">{}</row>"#, idx + 1, r));
        }
        xml.push_str("</sheetData></worksheet>");
        add("xl/worksheets/sheet1.xml", &xml);
        zip.finish().unwrap();
    }

    #[test]
    fn t14_leaked_to_broken_never_resolves_only_clean_resolves() {
        let root = Path::new("../../fixtures/synthetic");
        let src_path = root.join("m0-02-source.xlsx");
        let policy_bytes = skip_policy_bytes();
        let dir = tempfile::tempdir_in(".").unwrap();
        let corrupted_path = dir.path().join("corrupted.xlsx");
        // 合法工作簿结构 + 损坏工作表 XML：0 命中但扫描不完整，绝不能报已解决。
        {
            let file = std::fs::File::create(&corrupted_path).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            let opts = zip::write::SimpleFileOptions::default();
            for (name, body) in [
                (
                    "[Content_Types].xml",
                    r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#,
                ),
                (
                    "_rels/.rels",
                    r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#,
                ),
                (
                    "xl/workbook.xml",
                    r#"<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="公示" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
                ),
                (
                    "xl/_rels/workbook.xml.rels",
                    r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#,
                ),
                ("xl/worksheets/sheet1.xml", "<worksheet><broken"),
            ] {
                zip.start_file(name, opts).unwrap();
                zip.write_all(body.as_bytes()).unwrap();
            }
            zip.finish().unwrap();
        }

        let (src, policy, leaked) = capture(
            &src_path,
            &root.join("m0-03-pivot-hidden.xlsx"),
            &policy_bytes,
        );
        assert!(!leaked.privacy_items().is_empty());

        // 1. 泄露版 -> 修订但损坏版（0 命中且工作表 XML 损坏）：绝不能报已解决，必须报无法比较
        let (_, _, corrupted) = capture(&src_path, &corrupted_path, &policy_bytes);
        assert!(!corrupted.coverage().complete_privacy_parts);
        let compat = leaked.compatibility(&src, &policy);
        let cmp_corrupted = leaked.compare(&corrupted, compat);
        assert_eq!(cmp_corrupted.resolved, 0);
        assert_eq!(cmp_corrupted.still_present, 0);
        assert_eq!(cmp_corrupted.uncomparable, leaked.privacy_items().len());

        // 1b. 泄露版 -> 断链/坏索引样本：依然绝不能报已解决
        for sample in ["m0-06-broken-link.xlsx", "m0-06-index-99.xlsx"] {
            let (_, _, broken) = capture(&src_path, &root.join(sample), &policy_bytes);
            let compat = leaked.compatibility(&src, &policy);
            let cmp_broken = leaked.compare(&broken, compat);
            assert_eq!(cmp_broken.resolved, 0, "{sample}");
            assert!(cmp_broken
                .items
                .iter()
                .all(|i| i.status != RecheckStatus::Resolved));
        }

        // 2. 泄露版 -> 完整清理版：新包无缓存且全部支持部件检查完成 -> 确认已解决
        let (_, _, clean) = capture(&src_path, &root.join("m3-05-exact.xlsx"), &policy_bytes);
        let compat = leaked.compatibility(&src, &policy);
        let cmp_clean = leaked.compare(&clean, compat);
        assert_eq!(cmp_clean.still_present, 0);
        assert_eq!(cmp_clean.new_issues, 0);
        assert_eq!(cmp_clean.uncomparable, 0);
        assert_eq!(cmp_clean.resolved, leaked.privacy_items().len());
    }

    #[test]
    fn drop_from_326_to_5_remains_still_present_and_sheet_rename_falls_back_to_field_level() {
        let dir = tempfile::tempdir_in(".").unwrap();
        let src_path = dir.path().join("src.xlsx");
        let v1_path = dir.path().join("v1.xlsx");
        let v2_path = dir.path().join("v2.xlsx");

        make_xlsx(
            &src_path,
            "明细",
            &[
                r#"<c t="str"><v>学院</v></c><c t="str"><v>学号</v></c><c t="str"><v>姓名</v></c>"#,
                r#"<c t="str"><v>软件学院</v></c><c t="str"><v>202500001</v></c><c t="str"><v>张测试甲</v></c>"#,
            ],
        );
        let mut v1_rows = vec![r#"<c t="str"><v>汇总</v></c>"#.to_owned()];
        for _ in 0..326 {
            v1_rows.push(r#"<c t="str"><v>202500001</v></c>"#.to_owned());
        }
        let v1_refs: Vec<&str> = v1_rows.iter().map(String::as_str).collect();
        make_xlsx(&v1_path, "公示一", &v1_refs);

        let mut v2_rows = vec![r#"<c t="str"><v>汇总</v></c>"#.to_owned()];
        for _ in 0..5 {
            v2_rows.push(r#"<c t="str"><v>202500001</v></c>"#.to_owned());
        }
        let v2_refs: Vec<&str> = v2_rows.iter().map(String::as_str).collect();
        // 刻意重命名工作表，测试位置变化时降级为字段级比较而不假报解决+新增
        make_xlsx(&v2_path, "公示二", &v2_refs);

        let policy_json = serde_json::json!({
            "policy_version": 1,
            "normalization_version": 1,
            "source": {
                "sheet_order": 1, "sheet_id": 1, "sheet_name": "明细", "state": "visible",
                "header_row": 1,
                "headers": [
                    {"column": 1, "title": "学院"},
                    {"column": 2, "title": "学号"},
                    {"column": 3, "title": "姓名"}
                ],
                "data": "A2:C2"
            },
            "prohibited": [
                {"column": 2, "semantic": "identifier", "matching": "semantic_v1", "exclude": []}
            ],
            "statistics": "off",
            "automation": {
                "require_statistics": false,
                "privacy": "all_supported",
                "report": "safe_summary",
                "budget": {"version": 1}
            }
        });
        let policy_bytes = serde_json::to_vec(&policy_json).unwrap();

        let (src, policy, b1) = capture(&src_path, &v1_path, &policy_bytes);
        let (_, _, b2) = capture(&src_path, &v2_path, &policy_bytes);
        let cmp = b1.compare(&b2, b1.compatibility(&src, &policy));
        assert_eq!(cmp.still_present, 1);
        assert_eq!(cmp.resolved, 0);
        assert_eq!(cmp.new_issues, 0);
        assert!(cmp.items[0].detail.contains("326"));
        assert!(cmp.items[0].detail.contains("5"));
        assert!(cmp.items[0].label.contains("字段级"));
    }

    #[test]
    fn distinguishes_new_issue_from_expanded_rule() {
        let dir = tempfile::tempdir_in(".").unwrap();
        let src_path = dir.path().join("src.xlsx");
        let v1_path = dir.path().join("v1.xlsx");
        let v2_path = dir.path().join("v2.xlsx");

        make_xlsx(
            &src_path,
            "明细",
            &[
                r#"<c t="str"><v>学院</v></c><c t="str"><v>学号</v></c><c t="str"><v>姓名</v></c>"#,
                r#"<c t="str"><v>软件学院</v></c><c t="str"><v>202500001</v></c><c t="str"><v>王测试乙</v></c>"#,
            ],
        );
        // v1 无任何泄露
        make_xlsx(&v1_path, "公示", &[r#"<c t="str"><v>软件学院</v></c>"#]);
        // v2 同时出现了学号（原规则内 -> NewIssue）和姓名（扩大规则后 -> ScopeExpanded）
        make_xlsx(
            &v2_path,
            "公示",
            &[
                r#"<c t="str"><v>软件学院</v></c>"#,
                r#"<c t="str"><v>202500001</v></c><c t="str"><v>王测试乙</v></c>"#,
            ],
        );

        let mut base_doc = serde_json::json!({
            "policy_version": 1,
            "normalization_version": 1,
            "source": {
                "sheet_order": 1, "sheet_id": 1, "sheet_name": "明细", "state": "visible",
                "header_row": 1,
                "headers": [
                    {"column": 1, "title": "学院"},
                    {"column": 2, "title": "学号"},
                    {"column": 3, "title": "姓名"}
                ],
                "data": "A2:C2"
            },
            "prohibited": [
                {"column": 2, "semantic": "identifier", "matching": "semantic_v1", "exclude": []}
            ],
            "statistics": "off",
            "automation": {
                "require_statistics": false,
                "privacy": "all_supported",
                "report": "safe_summary",
                "budget": {"version": 1}
            }
        });
        let p1_bytes = serde_json::to_vec(&base_doc).unwrap();
        let (src, _, b1) = capture(&src_path, &v1_path, &p1_bytes);

        base_doc["prohibited"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({
                "column": 3, "semantic": "name", "matching": "semantic_v1", "exclude": []
            }));
        let p2_bytes = serde_json::to_vec(&base_doc).unwrap();
        let (_, p2, b2) = capture(&src_path, &v2_path, &p2_bytes);

        let compat = b1.compatibility(&src, &p2);
        assert_eq!(
            compat,
            Compatibility::Expanded {
                added_columns: vec![3],
                added_statistics: false
            }
        );
        let cmp = b1.compare(&b2, compat);
        assert_eq!(cmp.new_issues, 1);
        assert_eq!(cmp.scope_expanded, 1);
        assert!(cmp
            .items
            .iter()
            .any(|i| i.status == RecheckStatus::NewIssue && i.label.contains("学号")));
        assert!(cmp
            .items
            .iter()
            .any(|i| i.status == RecheckStatus::ScopeExpanded && i.label.contains("姓名")));
    }
}
