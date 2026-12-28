//! 双侧完成后才生成报告。迭代借用组名和原始公示行，避免复制大索引。
use super::{CountMode, Expected, Plan, Published, PublishedRow, Reading, Rules};
use crate::{
    engine::Diagnostic,
    package::{Catalog, Workbook},
};
use std::io::{Read, Seek};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    NotRequested,
    Unknown,
    Equal,
    Different(i128),
    Observation(i128),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    People,
    Rows,
    Fen,
}
#[derive(Clone, Copy, Debug)]
pub struct Comparison {
    pub expected: Option<Reading>,
    pub actual: Option<Reading>,
    pub unit: Unit,
    pub state: State,
    rule: &'static str,
}
impl Comparison {
    fn new(
        expected: Option<Reading>,
        actual: Option<Reading>,
        unit: Unit,
        rule: &'static str,
        enabled: bool,
    ) -> Self {
        use Reading::*;
        let state = if !enabled {
            State::NotRequested
        } else {
            match (expected, actual) {
                (Some(Value(a)), Some(Value(b))) if a == b => State::Equal,
                (Some(Value(a)), Some(Value(b))) => b
                    .checked_sub(a)
                    .map(State::Different)
                    .unwrap_or(State::Unknown),
                (Some(Value(a) | Observed(a)), Some(Value(b) | Observed(b))) => b
                    .checked_sub(a)
                    .map(State::Observation)
                    .unwrap_or(State::Unknown),
                _ => State::Unknown,
            }
        };
        Self {
            expected,
            actual,
            unit,
            rule,
            state,
        }
    }
    pub fn code(&self) -> Option<&'static str> {
        matches!(self.state, State::Different(_)).then_some(self.rule)
    }
    pub fn signed_delta(&self) -> Option<String> {
        let n = match self.state {
            State::Different(n) | State::Observation(n) => n,
            State::Equal => 0,
            _ => return None,
        };
        let sign = if n < 0 {
            "−"
        } else if n > 0 {
            "+"
        } else {
            ""
        };
        let v = n.unsigned_abs();
        Some(match self.unit {
            Unit::People => format!("{sign}{v} 人"),
            Unit::Rows => format!("{sign}{v} 行"),
            Unit::Fen => format!("{sign}{}.{:02} 元", v / 100, v % 100),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GroupStatus {
    Unresolved,
    Paired,
    Missing,
    Extra,
    Duplicate,
}
pub struct Group<'a> {
    pub name: &'a str,
    pub published: &'a [PublishedRow],
    pub status: GroupStatus,
    pub count: Comparison,
    pub amount: Comparison,
}
impl Group<'_> {
    pub fn code(&self) -> Option<&'static str> {
        matches!(
            self.status,
            GroupStatus::Missing | GroupStatus::Extra | GroupStatus::Duplicate
        )
        .then_some("STAT-GROUP")
    }
}
pub struct StatReport {
    pub expected: Expected,
    pub published: Published,
    pub rules: Rules,
}
impl Plan<'_> {
    pub fn reconcile<S: Read + Seek, P: Read + Seek>(
        &self,
        src: &mut Workbook<'_, S>,
        sc: &Catalog,
        dst: &mut Workbook<'_, P>,
        pc: &Catalog,
    ) -> Result<Option<StatReport>, Diagnostic> {
        let Self::Requested(m) = self else {
            return Ok(None);
        };
        let expected = self.expected(src, sc)?;
        let published = self.published(dst, pc)?;
        Ok(expected
            .zip(published)
            .map(|(expected, published)| StatReport {
                expected,
                published,
                rules: m.rules,
            }))
    }
}
impl StatReport {
    fn count_unit(&self) -> Unit {
        match self.rules.count.map(|c| c.mode) {
            Some(CountMode::Rows) => Unit::Rows,
            _ => Unit::People,
        }
    }
    /// 按原表组名排序，再列公示表独有组。实际行始终保留，重复时不选代表行。
    pub fn groups(&self) -> impl Iterator<Item = Group<'_>> {
        let source = &self.expected.groups;
        let published = &self.published.groups;
        let source_gap = self.expected.audit.group_gap();
        let published_gap = self.published.audit.group_gap();
        source
            .keys()
            .chain(published.keys().filter(|k| !source.contains_key(*k)))
            .map(move |name| {
                let a = source.get(name);
                let rows = published.get(name).map(Vec::as_slice).unwrap_or_default();
                let status = match rows {
                    [] if published_gap => GroupStatus::Unresolved,
                    [_] if source_gap && a.is_none() => GroupStatus::Unresolved,
                    [] => GroupStatus::Missing,
                    [_] if a.is_some() => GroupStatus::Paired,
                    [_] => GroupStatus::Extra,
                    _ => GroupStatus::Duplicate,
                };
                let b = if let [one] = rows { Some(one) } else { None };
                let reliable = |gap: bool, value: Reading| {
                    if gap && value != Reading::NotRequested {
                        Reading::Invalid(super::Reason::UnknownGroup)
                    } else {
                        value
                    }
                };
                Group {
                    name,
                    published: rows,
                    status,
                    count: Comparison::new(
                        a.map(|d| reliable(source_gap, d.count)),
                        b.map(|d| reliable(published_gap, d.count)),
                        self.count_unit(),
                        "STAT-COUNT",
                        self.rules.count.is_some(),
                    ),
                    amount: Comparison::new(
                        a.map(|d| reliable(source_gap, d.amount)),
                        b.map(|d| reliable(published_gap, d.amount)),
                        Unit::Fen,
                        "STAT-SUM",
                        self.rules.money.is_some(),
                    ),
                }
            })
    }
}

pub struct Metrics {
    pub count: Comparison,
    pub amount: Comparison,
}
pub struct Totals {
    /// 原表分组合计与公示分组合计。
    pub sums: Metrics,
    /// 原表按指定口径重算与公示总计行。
    pub declared: Metrics,
    /// 公示分组合计与公示总计行。全局去重人数不可加。
    pub internal: Metrics,
}

impl super::RowAudit {
    pub(super) fn group_gap(&self) -> bool {
        self.problems.keys().any(|k| {
            !matches!(
                k,
                super::RowIssue::InvalidTotal | super::RowIssue::MissingTotal
            )
        })
    }
}
impl StatReport {
    fn published_sums(&self) -> Option<(Reading, Reading)> {
        let p = &self.published;
        if p.groups.is_empty() || p.audit.group_gap() {
            return None;
        }
        let mut count = Reading::NotRequested;
        let mut amount = Reading::NotRequested;
        for rows in p.groups.values() {
            let [row] = rows.as_slice() else { return None };
            count = count.plus(row.count);
            amount = amount.plus(row.amount);
        }
        Some((count, amount))
    }

    pub fn totals(&self) -> Totals {
        let total = self.rules.total;
        let global = total.is_some_and(|t| t.mode == super::TotalMode::GlobalDistinct);
        let declared = self
            .published
            .total
            .as_ref()
            .filter(|_| {
                !self
                    .published
                    .audit
                    .problems
                    .contains_key(&super::RowIssue::InvalidTotal)
            })
            .map(|r| (r.count, r.amount));
        let expected = &self.expected;
        let src = Some((expected.group_sum, expected.amount));
        let target = Some((
            if global {
                expected.global
            } else {
                expected.group_sum
            },
            expected.amount,
        ));
        let sums = self.published_sums();
        let compare = |a: Option<(Reading, Reading)>,
                       b: Option<(Reading, Reading)>,
                       enabled: bool,
                       additive: bool| Metrics {
            count: Comparison::new(
                a.map(|v| v.0),
                b.map(|v| v.0),
                self.count_unit(),
                "STAT-TOTAL",
                enabled && self.rules.count.is_some() && (!additive || !global),
            ),
            amount: Comparison::new(
                a.map(|v| v.1),
                b.map(|v| v.1),
                Unit::Fen,
                "STAT-TOTAL",
                enabled && self.rules.money.is_some(),
            ),
        };
        Totals {
            sums: compare(src, sums, true, false),
            declared: compare(target, declared, total.is_some(), false),
            internal: compare(sums, declared, total.is_some(), true),
        }
    }
}
