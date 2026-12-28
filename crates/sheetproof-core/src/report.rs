//! 本地详情只借用当前会话的数据，不能直接序列化。编号不跨会话复用。
use crate::privacy::{
    CacheSummary, Example, Group, PartState, PivotUser, PrivacyGap, PrivacyReport, PrivacyRule,
    RecordCoverage, Unit,
};
use std::collections::{BTreeMap, BTreeSet};

pub struct Page<T> {
    pub total: usize,
    pub items: Vec<T>,
}
fn page<T>(iter: impl Iterator<Item = T>, offset: usize, limit: usize) -> Page<T> {
    let mut items = Vec::new();
    let mut total = 0;
    for item in iter {
        if total >= offset && items.len() < limit.min(50) {
            items.push(item)
        }
        total += 1;
    }
    Page { total, items }
}

pub struct Finding<'a> {
    pub rule: PrivacyRule,
    pub field: u16,
    /// 共享缓存按定义部件聚合。断开的记录保留其物理序号。
    pub location: usize,
    pub advice: &'static str,
    pub evidence: Vec<Evidence<'a>>,
}
pub struct Evidence<'a> {
    pub part: usize,
    pub definition: Option<usize>,
    pub unit: Unit,
    pub positions: u64,
    pub distinct: usize,
    pub samples: &'a [Example],
    pub samples_truncated: bool,
    pub lower_bound: bool,
}
pub struct Link<'a> {
    pub rule: PrivacyRule,
    pub part: usize,
    pub definition: Option<usize>,
    pub unit: Unit,
    /// 位置超出示例预算时只保留关联，不借用同组其他值的坐标。
    pub example: Option<&'a Example>,
}

type Key = (PrivacyRule, u16, usize);
pub struct LocalPrivacy<'a> {
    logical: BTreeMap<Key, Vec<&'a Group>>,
    caches: BTreeMap<usize, &'a CacheSummary>,
    incomplete: BTreeSet<usize>,
}

impl PrivacyReport {
    pub fn local(&self) -> LocalPrivacy<'_> {
        let mut caches = BTreeMap::new();
        let mut incomplete = BTreeSet::new();
        for c in &self.caches {
            caches.insert(c.definition, c);
            if let Some(n) = c.records {
                caches.insert(n, c);
                if c.coverage != RecordCoverage::Complete {
                    incomplete.insert(n);
                }
            }
        }
        for gap in &self.gaps {
            if let PrivacyGap::Read(n, _) | PrivacyGap::Cache(n, _) = gap {
                incomplete.insert(*n);
            }
        }
        for p in &self.objects.parts {
            if matches!(p.state, PartState::Pending | PartState::Failed(_)) {
                incomplete.insert(p.part);
            }
        }
        let mut logical = BTreeMap::<Key, Vec<&Group>>::new();
        for g in &self.groups {
            let location = caches.get(&g.part).map_or(g.part, |c| c.definition);
            logical
                .entry((g.rule, g.field, location))
                .or_default()
                .push(g);
        }
        LocalPrivacy {
            logical,
            caches,
            incomplete,
        }
    }
}

impl PrivacyRule {
    pub fn advice(self) -> &'static str {
        match self {
            Self::Cell => "检查对应工作表和隐藏行列，仅保留获准公开的内容，另存后复查。",
            Self::Strings => "在空白工作簿重建需要的内容，复查未引用的共享字符串。",
            Self::Pivot => "在空白工作簿仅粘贴汇总值，避免复制透视对象和数据源。",
            Self::Text => "核对标注的文本位置，在副本中清理后复查。",
            Self::Review => "对照可信业务记录核实匹配原因，不能仅凭同值认定人员身份。",
        }
    }
}
impl Unit {
    pub fn label(self) -> &'static str {
        match self {
            Self::Cell => "单元格",
            Self::UnusedString => "未引用字符串",
            Self::UnknownString => "引用状态未知的字符串",
            Self::DictionaryItem => "字典项",
            Self::Record => "缓存记录",
            Self::Text => "文本位置",
        }
    }
}
impl<'a> LocalPrivacy<'a> {
    pub fn distinct(&self, field: u16) -> usize {
        self.logical
            .values()
            .flatten()
            .filter(|g| g.field == field)
            .flat_map(|g| &g.values)
            .collect::<BTreeSet<_>>()
            .len()
    }
    fn definition(&self, part: usize) -> Option<usize> {
        self.caches.get(&part).map(|c| c.definition)
    }
    pub fn findings(&self, offset: usize, limit: usize) -> Page<Finding<'a>> {
        let items = self
            .logical
            .iter()
            .skip(offset)
            .take(limit.min(50))
            .map(|(&(rule, field, location), groups)| {
                let mut remaining = 20;
                let evidence = groups
                    .iter()
                    .enumerate()
                    .map(|(i, g)| {
                        let cap = (remaining / (groups.len() - i)).min(g.samples.len());
                        remaining -= cap;
                        let definition = self.definition(g.part);
                        Evidence {
                            part: g.part,
                            definition,
                            unit: g.unit,
                            positions: g.positions,
                            distinct: g.distinct,
                            samples: &g.samples[..cap],
                            samples_truncated: g.positions > cap as u64,
                            lower_bound: self.incomplete.contains(&g.part)
                                || (g.unit == Unit::Record && definition.is_none()),
                        }
                    })
                    .collect();
                Finding {
                    rule,
                    field,
                    location,
                    advice: rule.advice(),
                    evidence,
                }
            })
            .collect();
        Page {
            total: self.logical.len(),
            items,
        }
    }
    pub fn linked(&self, field: u16, value_id: u32, offset: usize, limit: usize) -> Page<Link<'a>> {
        page(
            self.logical
                .values()
                .flatten()
                .filter(|g| g.field == field && g.values.contains(&value_id))
                .map(|g| Link {
                    rule: g.rule,
                    part: g.part,
                    definition: self.definition(g.part),
                    unit: g.unit,
                    example: g.samples.iter().find(|e| e.hit.value_id == value_id),
                }),
            offset,
            limit,
        )
    }
    pub fn consumers(&self, definition: usize, offset: usize, limit: usize) -> Page<&'a PivotUser> {
        let users = self
            .caches
            .get(&definition)
            .filter(|c| c.definition == definition)
            .map(|c| c.users.as_slice())
            .unwrap_or_default();
        page(users.iter(), offset, limit)
    }
}

use crate::{
    engine::Role,
    privacy::PartReview,
    stats::{Comparison, GroupStatus, Problem, PublishedRow, RowIssue, StatReport, State},
};

#[derive(Clone, Copy)]
pub enum StatLocation<'a> {
    Group { ordinal: usize, name: &'a str },
    GroupSums,
    Declared,
    Internal,
    Rows(Role),
}
#[derive(Clone, Copy)]
pub enum StatEvidence<'a> {
    Group(GroupStatus),
    Metric(Comparison),
    Rows(RowIssue, &'a Problem),
}
pub struct StatIssue<'a> {
    pub location: StatLocation<'a>,
    pub evidence: StatEvidence<'a>,
    pub rule: &'static str,
    pub advice: &'static str,
    pub published_rows: &'a [PublishedRow],
    pub published_row_count: usize,
}
impl<'a> StatIssue<'a> {
    fn new(
        location: StatLocation<'a>,
        evidence: StatEvidence<'a>,
        rows: &'a [PublishedRow],
    ) -> Self {
        let (rule, advice) = match evidence {
            StatEvidence::Group(GroupStatus::Unresolved) | StatEvidence::Rows(..) => (
                "COVER-READ",
                "核对明细范围、分组键和总计行位置，拆分合并的关键单元格。",
            ),
            StatEvidence::Group(_) => ("STAT-GROUP", "核对分组键和范围，确认公示区每组恰好一行。"),
            StatEvidence::Metric(v) => match v.code() {
                Some("STAT-COUNT") => ("STAT-COUNT", "复核人数口径、去重列和隐藏行的纳入规则。"),
                Some("STAT-SUM") => ("STAT-SUM", "复核金额单位和每条获奖记录，按分重新累加。"),
                Some(_) => ("STAT-TOTAL", "分别核对原表重算值、公示分组合计和总计行。"),
                None if matches!(v.state, State::Observation(_)) => (
                    "COVER-READ",
                    "保存值仅供观察。请在可信环境核实公式重算和透视刷新状态。",
                ),
                None => ("COVER-READ", "核对空值、合并区域、金额精度及缓存是否缺失。"),
            },
        };
        Self {
            location,
            evidence,
            rule,
            advice,
            published_rows: &rows[..rows.len().min(20)],
            published_row_count: rows.len(),
        }
    }
    fn metric(location: StatLocation<'a>, v: Comparison, rows: &'a [PublishedRow]) -> Option<Self> {
        (!matches!(v.state, State::Equal | State::NotRequested))
            .then(|| Self::new(location, StatEvidence::Metric(v), rows))
    }
}
impl StatReport {
    pub fn issue_iter(&self) -> impl Iterator<Item = StatIssue<'_>> {
        let groups = self
            .groups()
            .enumerate()
            .flat_map(|(i, g)| {
                let at = StatLocation::Group {
                    ordinal: i + 1,
                    name: g.name,
                };
                let rows = g.published;
                if g.status != GroupStatus::Paired {
                    [
                        Some(StatIssue::new(at, StatEvidence::Group(g.status), rows)),
                        None,
                    ]
                } else {
                    [
                        StatIssue::metric(at, g.count, rows),
                        StatIssue::metric(at, g.amount, rows),
                    ]
                }
            })
            .flatten();
        let t = self.totals();
        let total = self.published.total.as_slice();
        let totals = [
            (StatLocation::GroupSums, t.sums, &[][..]),
            (StatLocation::Declared, t.declared, total),
            (StatLocation::Internal, t.internal, total),
        ]
        .into_iter()
        .flat_map(|(at, pair, rows)| {
            [
                StatIssue::metric(at, pair.count, rows),
                StatIssue::metric(at, pair.amount, rows),
            ]
        })
        .flatten();
        let rows = [
            (Role::Source, &self.expected.audit),
            (Role::Published, &self.published.audit),
        ]
        .into_iter()
        .flat_map(|(role, audit)| {
            audit.problems.iter().map(move |(&issue, problem)| {
                StatIssue::new(
                    StatLocation::Rows(role),
                    StatEvidence::Rows(issue, problem),
                    &[],
                )
            })
        });
        groups.chain(totals).chain(rows)
    }
    pub fn issues(&self, offset: usize, limit: usize) -> Page<StatIssue<'_>> {
        page(self.issue_iter(), offset, limit)
    }
}

pub struct CoverageIssue<'a> {
    pub rule: &'static str,
    pub part: Option<&'a PartReview>,
    pub field: Option<u16>,
    pub causes: Vec<PrivacyGap>,
    pub advice: &'static str,
}
impl PrivacyReport {
    /// 按原表字段或发布物理部件聚合。一个部件出现多个问题只占一项。
    pub fn coverage_issues(&self, offset: usize, limit: usize) -> Page<CoverageIssue<'_>> {
        let mut causes = BTreeMap::<(Option<usize>, Option<u16>), Vec<PrivacyGap>>::new();
        for &gap in &self.gaps {
            let field = if let PrivacyGap::SourceField(f) = gap {
                Some(f)
            } else {
                None
            };
            causes.entry((gap.part(), field)).or_default().push(gap);
        }
        for part in &self.objects.parts {
            if matches!(
                part.state,
                PartState::Review(_)
                    | PartState::Partial
                    | PartState::Pending
                    | PartState::Failed(_)
            ) {
                causes.entry((Some(part.part), None)).or_default();
            }
        }
        let total = causes.len();
        let items = causes
            .into_iter()
            .skip(offset)
            .take(limit.min(50))
            .map(|((part, field), causes)| {
                let part = part
                    .and_then(|n| n.checked_sub(1))
                    .and_then(|n| self.objects.parts.get(n));
                let (rule, advice) = if field.is_some() {
                    ("COVER-READ", "检查原表字段质量、数值精度与公式保存值。")
                } else if part.is_some_and(|p| matches!(p.state, PartState::Review(_))) {
                    ("COVER-OBJECT", "请在可信环境人工检查对象及其关联内容。")
                } else {
                    (
                        "COVER-READ",
                        "核对部件读取和引用关系，重建可读取的副本后复查。",
                    )
                };
                CoverageIssue {
                    rule,
                    part,
                    field,
                    causes,
                    advice,
                }
            })
            .collect();
        Page { total, items }
    }
}

#[cfg(windows)]
pub struct SheetLabel {
    pub order: u32,
    pub state: crate::spreadsheet::SheetState,
    pub name: String,
}

/// 自由文本仅供本机按需查找，不能直接作为 JSON、日志或前端模板。
#[cfg(windows)]
pub struct LocalLabels {
    sheets: BTreeMap<usize, SheetLabel>,
    fields: Vec<String>,
    pub statistics: String,
}
#[cfg(windows)]
impl LocalLabels {
    pub(crate) fn build(
        map: crate::spreadsheet::SheetMap,
        policy: &crate::policy::Policy,
        statistics: String,
    ) -> Self {
        let sheets = map
            .sheets
            .into_iter()
            .filter_map(|s| {
                Some((
                    s.part?,
                    SheetLabel {
                        order: s.order,
                        state: s.state,
                        name: s.name,
                    },
                ))
            })
            .collect();
        Self {
            sheets,
            fields: policy.field_titles(),
            statistics,
        }
    }
    pub fn sheet(&self, part: usize) -> Option<&SheetLabel> {
        self.sheets.get(&part)
    }
    pub fn field(&self, id: u16) -> Option<&str> {
        self.fields
            .get(usize::from(id.checked_sub(1)?))
            .map(String::as_str)
    }
}

#[cfg(windows)]
mod safe;
#[cfg(windows)]
pub use safe::{SafeReport, SummaryError};
#[cfg(windows)]
mod export;
#[cfg(windows)]
pub use export::{ExportError, ExportPreview};
#[cfg(windows)]
mod baseline;
#[cfg(windows)]
pub use baseline::{
    Baseline, Compatibility, CoverageBaseline, EvidenceCount, IncomparableReason, LocationKey,
    PrivacyBaselineItem, StatBaselineItem, StatMetric, StatTarget, DETECTOR_VERSION,
};
#[cfg(windows)]
mod compare;
#[cfg(windows)]
pub use compare::{RecheckComparison, RecheckDomain, RecheckItem, RecheckStatus};
mod compat;
#[cfg(windows)]
pub use compat::read_compatible_report_file;
pub use compat::{
    read_compatible_report, CompatibleReport, ReportReadError, CURRENT_REPORT_VERSION,
};
