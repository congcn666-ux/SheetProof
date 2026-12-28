//! 会话内复查基线。仅在内存中保留原表一致性、规则和检测器版本、所需问题组与覆盖状态。
//! 不保存原表禁发值、路径、句柄或持久化历史，不导出内容指纹。
use super::{StatEvidence, StatLocation};
use crate::{
    engine::{Budget, CheckReport, Coverage, Decision, Execution, Privacy, Role, Statistics},
    package::SelectedInput,
    policy::{Policy, PolicyProfile},
    privacy::{ObjectKind, PartState, PrivacyGap, PrivacyRule, Unit},
    stats::{GroupStatus, RowIssue, State, Unit as StatUnit},
};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

/// 复查检测器规则集版本。检测面或判定逻辑变更时递增，避免跨版本误判为已解决。
pub const DETECTOR_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum IncomparableReason {
    SourceChanged,
    SourceAreaChanged,
    DetectorChanged,
    FieldsChanged,
    StatisticsChanged,
    BudgetNarrowed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Compatibility {
    Comparable,
    Expanded {
        added_columns: Vec<u16>,
        added_statistics: bool,
    },
    Incomparable {
        reason: IncomparableReason,
    },
}

impl Compatibility {
    pub fn is_comparable(&self) -> bool {
        !matches!(self, Self::Incomparable { .. })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LocationKey {
    Sheet(String),
    PivotCache(BTreeSet<(String, String)>),
    SharedStrings,
    Text(Option<String>),
    Unmapped(usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EvidenceCount {
    pub unit: Unit,
    pub positions: u64,
    pub distinct: usize,
    pub lower_bound: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrivacyBaselineItem {
    pub rule: PrivacyRule,
    pub source_column: u16,
    pub field_title: String,
    pub location: LocationKey,
    pub evidence: Vec<EvidenceCount>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum StatTarget {
    Group(String),
    GroupSums,
    Declared,
    Internal,
    Rows(Role),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum StatMetric {
    Group(GroupStatus),
    Count,
    Amount,
    Rows(RowIssue),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatBaselineItem {
    pub rule: &'static str,
    pub target: StatTarget,
    pub metric: StatMetric,
    pub observation_only: bool,
    pub unknown: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CoverageBaseline {
    pub execution: Execution,
    pub privacy: Privacy,
    pub statistics: Statistics,
    pub coverage: Coverage,
    pub decision: Decision,
    pub complete_privacy_parts: bool,
    pub pivot_cache_count: usize,
    pub field_gaps: BTreeSet<u16>,
    pub uncovered_count: usize,
    pub objects: BTreeMap<ObjectKind, usize>,
}

/// 内存复查基线。刻意不实现 Serialize，防止被误写入导出文件或前端存储。
#[derive(Clone)]
pub struct Baseline {
    source_mark: [u8; 32],
    engine_version: &'static str,
    detector_version: u32,
    profile: PolicyProfile,
    privacy_items: Vec<PrivacyBaselineItem>,
    stat_items: Vec<StatBaselineItem>,
    coverage: CoverageBaseline,
}

fn budget_narrowed(old: Budget, new: Budget) -> bool {
    new.input_bytes < old.input_bytes
        || new.entries < old.entries
        || new.part_bytes < old.part_bytes
        || new.expanded_bytes < old.expanded_bytes
        || new.work_bytes < old.work_bytes
        || new.xml_depth < old.xml_depth
        || new.text_bytes < old.text_bytes
        || new.match_candidates < old.match_candidates
        || new.event_bytes < old.event_bytes
        || new.xml_events < old.xml_events
        || new.index_bytes < old.index_bytes
        || new.timeout < old.timeout
}

fn location_for(report: &CheckReport, finding: &super::Finding<'_>) -> LocationKey {
    let local = report.privacy.local();
    match finding.rule {
        PrivacyRule::Pivot => {
            let users = local
                .consumers(finding.location, 0, 50)
                .items
                .into_iter()
                .map(|u| {
                    let sheet = report
                        .labels
                        .sheet(u.sheet)
                        .map(|s| s.name.clone())
                        .unwrap_or_default();
                    (sheet, u.name.clone())
                })
                .collect();
            LocationKey::PivotCache(users)
        }
        PrivacyRule::Strings => LocationKey::SharedStrings,
        PrivacyRule::Cell => {
            if let Some(sheet) = report.labels.sheet(finding.location) {
                LocationKey::Sheet(sheet.name.clone())
            } else {
                LocationKey::Unmapped(finding.location)
            }
        }
        PrivacyRule::Text => {
            let sheet = finding
                .evidence
                .first()
                .and_then(|e| {
                    report
                        .privacy
                        .objects
                        .parts
                        .get(e.part.saturating_sub(1))
                        .and_then(|p| p.sheet)
                        .and_then(|s| report.labels.sheet(s))
                })
                .map(|s| s.name.clone());
            LocationKey::Text(sheet)
        }
        PrivacyRule::Review => {
            if let Some(first) = finding.evidence.first() {
                match first.unit {
                    Unit::UnknownString | Unit::UnusedString => LocationKey::SharedStrings,
                    Unit::DictionaryItem | Unit::Record => {
                        let users = local
                            .consumers(finding.location, 0, 50)
                            .items
                            .into_iter()
                            .map(|u| {
                                let sheet = report
                                    .labels
                                    .sheet(u.sheet)
                                    .map(|s| s.name.clone())
                                    .unwrap_or_default();
                                (sheet, u.name.clone())
                            })
                            .collect();
                        LocationKey::PivotCache(users)
                    }
                    Unit::Cell => {
                        let sheet = report
                            .labels
                            .sheet(first.part)
                            .or_else(|| report.labels.sheet(finding.location));
                        match sheet {
                            Some(s) => LocationKey::Sheet(s.name.clone()),
                            None => LocationKey::Unmapped(finding.location),
                        }
                    }
                    Unit::Text => {
                        let sheet = report
                            .privacy
                            .objects
                            .parts
                            .get(first.part.saturating_sub(1))
                            .and_then(|p| p.sheet)
                            .and_then(|s| report.labels.sheet(s))
                            .map(|s| s.name.clone());
                        LocationKey::Text(sheet)
                    }
                }
            } else {
                LocationKey::Unmapped(finding.location)
            }
        }
    }
}

impl Baseline {
    pub fn capture(source: &SelectedInput, policy: &Policy, report: &CheckReport) -> Self {
        let profile = policy.recheck_profile();
        let id_to_col: BTreeMap<u16, (u16, &str)> = profile
            .fields
            .iter()
            .map(|(&col, f)| (f.id, (col, f.title.as_str())))
            .collect();

        let local = report.privacy.local();
        let mut privacy_items = Vec::new();
        let mut offset = 0;
        loop {
            let page = local.findings(offset, 50);
            if page.items.is_empty() {
                break;
            }
            for f in &page.items {
                let (source_column, field_title) = id_to_col
                    .get(&f.field)
                    .map(|&(col, t)| (col, t.to_owned()))
                    .unwrap_or((f.field, String::new()));
                let evidence = f
                    .evidence
                    .iter()
                    .map(|e| EvidenceCount {
                        unit: e.unit,
                        positions: e.positions,
                        distinct: e.distinct,
                        lower_bound: e.lower_bound,
                    })
                    .collect();
                privacy_items.push(PrivacyBaselineItem {
                    rule: f.rule,
                    source_column,
                    field_title,
                    location: location_for(report, f),
                    evidence,
                });
            }
            offset += page.items.len();
            if offset >= page.total {
                break;
            }
        }

        let mut stat_items = Vec::new();
        if let Ok(Some(stats)) = &report.statistics {
            for issue in stats.issue_iter() {
                let target = match issue.location {
                    StatLocation::Group { name, .. } => StatTarget::Group(name.to_owned()),
                    StatLocation::GroupSums => StatTarget::GroupSums,
                    StatLocation::Declared => StatTarget::Declared,
                    StatLocation::Internal => StatTarget::Internal,
                    StatLocation::Rows(role) => StatTarget::Rows(role),
                };
                let (metric, observation_only, unknown) = match issue.evidence {
                    StatEvidence::Group(status) => (
                        StatMetric::Group(status),
                        false,
                        status == GroupStatus::Unresolved,
                    ),
                    StatEvidence::Rows(kind, _) => (StatMetric::Rows(kind), false, true),
                    StatEvidence::Metric(m) => {
                        let metric = match m.unit {
                            StatUnit::Fen => StatMetric::Amount,
                            StatUnit::People | StatUnit::Rows => StatMetric::Count,
                        };
                        (
                            metric,
                            matches!(m.state, State::Observation(_)),
                            !matches!(m.state, State::Different(_) | State::Observation(_)),
                        )
                    }
                };
                stat_items.push(StatBaselineItem {
                    rule: issue.rule,
                    target,
                    metric,
                    observation_only,
                    unknown,
                });
            }
        }

        let assessment = report.assessment();
        let mut field_gaps = BTreeSet::new();
        let mut has_part_gap = false;
        for gap in &report.privacy.gaps {
            match *gap {
                PrivacyGap::SourceField(id) => {
                    if let Some(&(col, _)) = id_to_col.get(&id) {
                        field_gaps.insert(col);
                    }
                }
                PrivacyGap::Package(_)
                | PrivacyGap::Read(_, _)
                | PrivacyGap::Text(_, _)
                | PrivacyGap::Cache(_, _) => has_part_gap = true,
            }
        }
        let mut objects = BTreeMap::new();
        for part in &report.privacy.objects.parts {
            match part.state {
                PartState::Review(kind) => *objects.entry(kind).or_insert(0) += 1,
                PartState::Pending | PartState::Partial | PartState::Failed(_) => {
                    has_part_gap = true
                }
                _ => {}
            }
        }
        let coverage = CoverageBaseline {
            execution: assessment.execution,
            privacy: assessment.privacy,
            statistics: assessment.statistics,
            coverage: assessment.coverage,
            decision: assessment.decision,
            complete_privacy_parts: !has_part_gap && field_gaps.is_empty(),
            pivot_cache_count: report.privacy.caches.len(),
            field_gaps,
            uncovered_count: report.privacy.summary().uncovered,
            objects,
        };

        Self {
            source_mark: source.source_mark(),
            engine_version: env!("CARGO_PKG_VERSION"),
            detector_version: DETECTOR_VERSION,
            profile,
            privacy_items,
            stat_items,
            coverage,
        }
    }

    pub fn compatibility(&self, source: &SelectedInput, policy: &Policy) -> Compatibility {
        if self.source_mark != source.source_mark() {
            return Compatibility::Incomparable {
                reason: IncomparableReason::SourceChanged,
            };
        }
        let next = policy.recheck_profile();
        if self.engine_version != env!("CARGO_PKG_VERSION")
            || self.detector_version != DETECTOR_VERSION
            || self.profile.policy_version != next.policy_version
            || self.profile.normalization_version != next.normalization_version
        {
            return Compatibility::Incomparable {
                reason: IncomparableReason::DetectorChanged,
            };
        }
        if self.profile.source != next.source {
            return Compatibility::Incomparable {
                reason: IncomparableReason::SourceAreaChanged,
            };
        }
        if budget_narrowed(self.profile.budget, next.budget) {
            return Compatibility::Incomparable {
                reason: IncomparableReason::BudgetNarrowed,
            };
        }
        for (col, old_field) in &self.profile.fields {
            let Some(new_field) = next.fields.get(col) else {
                return Compatibility::Incomparable {
                    reason: IncomparableReason::FieldsChanged,
                };
            };
            if old_field.semantic != new_field.semantic
                || old_field.exclude != new_field.exclude
                || old_field.title != new_field.title
            {
                return Compatibility::Incomparable {
                    reason: IncomparableReason::FieldsChanged,
                };
            }
        }
        let added_columns: Vec<u16> = next
            .fields
            .keys()
            .copied()
            .filter(|col| !self.profile.fields.contains_key(col))
            .collect();

        let added_statistics = match (&self.profile.statistics, &next.statistics) {
            (None, None) => false,
            (None, Some(_)) => true,
            (Some(_), None) => {
                return Compatibility::Incomparable {
                    reason: IncomparableReason::StatisticsChanged,
                };
            }
            (Some(old), Some(new)) if old == new => false,
            (Some(_), Some(_)) => {
                return Compatibility::Incomparable {
                    reason: IncomparableReason::StatisticsChanged,
                };
            }
        };

        if added_columns.is_empty() && !added_statistics {
            Compatibility::Comparable
        } else {
            Compatibility::Expanded {
                added_columns,
                added_statistics,
            }
        }
    }

    pub fn detector_version(&self) -> u32 {
        self.detector_version
    }

    pub fn engine_version(&self) -> &'static str {
        self.engine_version
    }

    pub fn statistics_requested(&self) -> bool {
        self.profile.statistics.is_some()
    }

    pub fn privacy_items(&self) -> &[PrivacyBaselineItem] {
        &self.privacy_items
    }

    pub fn stat_items(&self) -> &[StatBaselineItem] {
        &self.stat_items
    }

    pub fn coverage(&self) -> &CoverageBaseline {
        &self.coverage
    }

    #[cfg(test)]
    pub fn with_detector_version(mut self, version: u32) -> Self {
        self.detector_version = version;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{Role, ScanControl, Session};
    use std::path::Path;

    fn run(
        source_name: &str,
        published_name: &str,
        policy_bytes: &[u8],
    ) -> (SelectedInput, Policy, CheckReport) {
        let root = Path::new("../../fixtures/synthetic");
        let source = SelectedInput::open(
            &root.join(source_name),
            Role::Source,
            &ScanControl::default(),
        )
        .unwrap();
        let published = SelectedInput::open(
            &root.join(published_name),
            Role::Published,
            &ScanControl::default(),
        )
        .unwrap();
        let policy = Policy::parse(policy_bytes).unwrap();
        let report = Session::new(&policy)
            .run_selected(&source, &published, |_| {})
            .unwrap();
        (source, policy, report)
    }

    #[test]
    fn baseline_tracks_compatibility_incomparability_and_scope_expansion() {
        let t01 = include_bytes!("../../../../fixtures/policies/t01.json");
        let (source, policy, report) = run("m0-02-source.xlsx", "m3-05-exact.xlsx", t01);
        let baseline = Baseline::capture(&source, &policy, &report);

        assert_eq!(baseline.detector_version(), DETECTOR_VERSION);
        assert!(baseline.statistics_requested());
        assert!(baseline.coverage().complete_privacy_parts);
        assert_eq!(
            baseline.compatibility(&source, &policy),
            Compatibility::Comparable
        );

        // 原表内容变化 -> 不可比
        let other_source = SelectedInput::open(
            Path::new("../../fixtures/synthetic/m3-05-exact.xlsx"),
            Role::Source,
            &ScanControl::default(),
        )
        .unwrap();
        assert_eq!(
            baseline.compatibility(&other_source, &policy),
            Compatibility::Incomparable {
                reason: IncomparableReason::SourceChanged
            }
        );

        // 删改禁发字段语义 -> 不可比
        let mut field_doc: serde_json::Value = serde_json::from_slice(t01).unwrap();
        field_doc["prohibited"][0]["semantic"] = serde_json::json!("text");
        let text_policy = Policy::parse(&serde_json::to_vec(&field_doc).unwrap()).unwrap();
        assert_eq!(
            baseline.compatibility(&source, &text_policy),
            Compatibility::Incomparable {
                reason: IncomparableReason::FieldsChanged
            }
        );

        // 检测器版本变化 -> 不可比
        let old_detector = baseline.clone().with_detector_version(DETECTOR_VERSION + 1);
        assert_eq!(
            old_detector.compatibility(&source, &policy),
            Compatibility::Incomparable {
                reason: IncomparableReason::DetectorChanged
            }
        );

        // 统计口径变更（改为按行统计）-> 不可比
        let mut doc: serde_json::Value = serde_json::from_slice(t01).unwrap();
        doc["statistics"]["verify"]["count"]["mode"] = serde_json::json!("rows");
        doc["statistics"]["verify"]["total"]["mode"] = serde_json::json!("group_sum");
        let rows_policy = Policy::parse(&serde_json::to_vec(&doc).unwrap()).unwrap();
        assert_eq!(
            baseline.compatibility(&source, &rows_policy),
            Compatibility::Incomparable {
                reason: IncomparableReason::StatisticsChanged
            }
        );

        // 关闭统计核对 -> 不可比
        let mut skip_doc: serde_json::Value = serde_json::from_slice(t01).unwrap();
        skip_doc["statistics"] = serde_json::json!("off");
        skip_doc["automation"]["require_statistics"] = serde_json::json!(false);
        let skip_policy = Policy::parse(&serde_json::to_vec(&skip_doc).unwrap()).unwrap();
        assert_eq!(
            baseline.compatibility(&source, &skip_policy),
            Compatibility::Incomparable {
                reason: IncomparableReason::StatisticsChanged
            }
        );

        // 规则扩大（从跳过统计 -> 开启统计，且新增禁发字段）-> Expanded
        let (_, _, skip_report) = run(
            "m0-02-source.xlsx",
            "m3-05-exact.xlsx",
            &serde_json::to_vec(&skip_doc).unwrap(),
        );
        let skip_base = Baseline::capture(&source, &skip_policy, &skip_report);
        let mut expanded_doc: serde_json::Value = serde_json::from_slice(t01).unwrap();
        expanded_doc["prohibited"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({
                "column": 1,
                "semantic": "text",
                "matching": "semantic_v1",
                "exclude": []
            }));
        let expanded_policy = Policy::parse(&serde_json::to_vec(&expanded_doc).unwrap()).unwrap();
        assert_eq!(
            skip_base.compatibility(&source, &expanded_policy),
            Compatibility::Expanded {
                added_columns: vec![1],
                added_statistics: true,
            }
        );

        // 预算收窄 -> 不可比
        let mut tight_doc: serde_json::Value = serde_json::from_slice(t01).unwrap();
        tight_doc["automation"]["budget"]["expanded_bytes"] = serde_json::json!(1048576);
        let tight_policy = Policy::parse(&serde_json::to_vec(&tight_doc).unwrap()).unwrap();
        assert_eq!(
            baseline.compatibility(&source, &tight_policy),
            Compatibility::Incomparable {
                reason: IncomparableReason::BudgetNarrowed
            }
        );

        // 原表选区变更 -> 不可比
        let mut area_doc: serde_json::Value = serde_json::from_slice(t01).unwrap();
        area_doc["source"]["data"] = serde_json::json!("A2:C4");
        let area_policy = Policy::parse(&serde_json::to_vec(&area_doc).unwrap()).unwrap();
        assert_eq!(
            baseline.compatibility(&source, &area_policy),
            Compatibility::Incomparable {
                reason: IncomparableReason::SourceAreaChanged
            }
        );

        // 发布表数据范围变化但语义口径未变 -> 依然可比（允许修正发布表行数后复查）
        let mut pub_doc: serde_json::Value = serde_json::from_slice(t01).unwrap();
        pub_doc["statistics"]["verify"]["published"]["data"] = serde_json::json!("A2:C2");
        let pub_policy = Policy::parse(&serde_json::to_vec(&pub_doc).unwrap()).unwrap();
        assert_eq!(
            baseline.compatibility(&source, &pub_policy),
            Compatibility::Comparable
        );
    }

    #[test]
    fn baseline_captures_privacy_groups_and_coverage_gaps() {
        let mut skip_doc: serde_json::Value =
            serde_json::from_slice(include_bytes!("../../../../fixtures/policies/t01.json"))
                .unwrap();
        skip_doc["statistics"] = serde_json::json!("off");
        skip_doc["automation"]["require_statistics"] = serde_json::json!(false);
        let skip_bytes = serde_json::to_vec(&skip_doc).unwrap();

        let (source, policy, leaked) =
            run("m0-02-source.xlsx", "m0-03-pivot-hidden.xlsx", &skip_bytes);
        let leak_base = Baseline::capture(&source, &policy, &leaked);
        assert!(!leak_base.privacy_items().is_empty());
        assert!(leak_base.privacy_items().iter().any(|i| {
            i.source_column == 2
                && i.field_title == "学号"
                && matches!(i.location, LocationKey::PivotCache(_))
        }));
        assert!(leak_base.coverage().pivot_cache_count >= 1);

        let (_, _, broken) = run("m0-02-source.xlsx", "m0-06-broken-link.xlsx", &skip_bytes);
        let broken_base = Baseline::capture(&source, &policy, &broken);
        assert!(!broken_base.coverage().complete_privacy_parts);
        assert!(broken_base.coverage().uncovered_count >= 1);
    }
}
