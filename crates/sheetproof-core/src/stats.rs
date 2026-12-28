//! 独立统计。绑定仅约束统计行，不改变隐私扫描的物理部件范围。
use crate::{
    engine::Role,
    spreadsheet::{column_letter, Binding},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum CountMode {
    Rows,
    Distinct(u16),
}
#[derive(Clone, Copy, Debug, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct Count {
    pub mode: CountMode,
    pub published: u16,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Currency {
    Yuan,
    Fen,
}
impl Currency {
    fn label(self) -> &'static str {
        match self {
            Self::Yuan => "元",
            Self::Fen => "分",
        }
    }
}
#[derive(Clone, Copy, Debug, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct Money {
    pub source: u16,
    pub published: u16,
    pub source_unit: Currency,
    pub published_unit: Currency,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum TotalMode {
    GroupSum,
    GlobalDistinct,
}
#[derive(Clone, Copy, Debug, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct Total {
    pub row: u32,
    pub mode: TotalMode,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum GroupMode {
    #[default]
    Exact,
    TrimConfirmed,
}
#[derive(Clone, Copy, Debug, Default, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rules {
    pub source_group: u16,
    pub published_group: u16,
    pub count: Option<Count>,
    pub money: Option<Money>,
    pub total: Option<Total>,
    pub group_mode: GroupMode,
    pub exclude_hidden: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanError {
    Role,
    NoMetric,
    Column,
    TotalRow,
    TotalMode,
    Unit,
}

pub enum Plan<'a> {
    NotRequested,
    Requested(Mapping<'a>),
}
pub struct Mapping<'a> {
    source: &'a Binding,
    published: &'a Binding,
    pub(crate) rules: Rules,
}
fn title(b: &Binding, col: u16) -> Result<&str, PlanError> {
    b.selected()
        .iter()
        .find(|s| s.column == col)
        .map(|s| s.title.as_str())
        .ok_or(PlanError::Column)
}
fn check_unit(header: &str, unit: Currency) -> Result<(), PlanError> {
    let h = header.trim();
    for (suffix, u) in [("元", Currency::Yuan), ("分", Currency::Fen)] {
        if (h.ends_with(&format!("（{suffix}）"))
            || h.ends_with(&format!("({suffix})"))
            || h.ends_with(&format!("/{suffix}")))
            && unit != u
        {
            return Err(PlanError::Unit);
        }
    }
    Ok(())
}

impl Rules {
    pub(crate) fn validate<'a>(
        &self,
        source: impl Fn(u16) -> Result<&'a str, PlanError>,
        published: impl Fn(u16) -> Result<&'a str, PlanError>,
        header: u32,
        data: crate::spreadsheet::CellRange,
    ) -> Result<(), PlanError> {
        let rules = self;
        if rules.count.is_none() && rules.money.is_none() {
            return Err(PlanError::NoMetric);
        }
        source(rules.source_group)?;
        published(rules.published_group)?;
        let mut source_key = None;
        if let Some(c) = rules.count {
            published(c.published)?;
            if c.published == rules.published_group {
                return Err(PlanError::Column);
            }
            if let CountMode::Distinct(k) = c.mode {
                source(k)?;
                if k == rules.source_group {
                    return Err(PlanError::Column);
                }
                source_key = Some(k);
            }
        }
        if let Some(m) = rules.money {
            if m.source == rules.source_group
                || Some(m.source) == source_key
                || m.published == rules.published_group
                || rules.count.is_some_and(|c| c.published == m.published)
            {
                return Err(PlanError::Column);
            }
            check_unit(source(m.source)?, m.source_unit)?;
            check_unit(published(m.published)?, m.published_unit)?;
        }
        if let Some(total) = rules.total {
            if total.row <= header
                || total.row > 1_048_576
                || (data.first_row..=data.last_row).contains(&total.row)
            {
                return Err(PlanError::TotalRow);
            }
            if total.mode == TotalMode::GlobalDistinct && source_key.is_none() {
                return Err(PlanError::TotalMode);
            }
        }
        Ok(())
    }
}

impl<'a> Plan<'a> {
    pub fn compile(
        source: &'a Binding,
        published: &'a Binding,
        rules: Rules,
    ) -> Result<Self, PlanError> {
        if source.role() != Role::Source || published.role() != Role::Published {
            return Err(PlanError::Role);
        }
        rules.validate(
            |c| title(source, c),
            |c| title(published, c),
            published.selection().header_row,
            published.selection().data,
        )?;
        Ok(Self::Requested(Mapping {
            source,
            published,
            rules,
        }))
    }
    /// 含本地标题，不可用于外发摘要。
    pub fn summary(&self) -> String {
        let Self::Requested(m) = self else {
            return "统计未请求".into();
        };
        let r = m.rules;
        let col = |b: &Binding, n| {
            format!(
                "{} 列「{}」",
                column_letter(n).unwrap_or_default(),
                title(b, n).unwrap_or_default()
            )
        };
        let range = |b: &Binding| {
            let s = b.selection();
            format!(
                "第 {} 张表第 {}～{} 行",
                s.sheet_order, s.data.first_row, s.data.last_row
            )
        };
        let mut desc = format!(
            "原表{}，{}，按{}{}分组，公示表{}按{}核对",
            range(m.source),
            if r.exclude_hidden {
                "排除原表隐藏行"
            } else {
                "含隐藏行"
            },
            col(m.source, r.source_group),
            if r.group_mode == GroupMode::Exact {
                "精确"
            } else {
                "去首尾空白后"
            },
            range(m.published),
            col(m.published, r.published_group)
        );
        if let Some(c) = r.count {
            let how = match c.mode {
                CountMode::Rows => "按明细行数".into(),
                CountMode::Distinct(n) => format!("按{}组内去重", col(m.source, n)),
            };
            desc += &format!("，{}与公示{}比较", how, col(m.published, c.published));
        }
        if let Some(v) = r.money {
            desc += &format!(
                "，逐笔汇总原表{}（{}），对照公示{}（{}），精确到分",
                col(m.source, v.source),
                v.source_unit.label(),
                col(m.published, v.published),
                v.published_unit.label()
            );
        }
        match r.total {
            Some(t) => {
                desc += &format!(
                    "，第 {} 行为总计（{}）。",
                    t.row,
                    if t.mode == TotalMode::GlobalDistinct {
                        "人数全局去重"
                    } else {
                        "组间相加"
                    }
                )
            }
            None => desc += "，无总计行。",
        }
        desc
    }
}

mod rows;
pub use rows::{Problem, RowAudit, RowIssue};

mod source;
pub use source::{Detail, Expected, Reading, Reason};

mod decimal;
pub use decimal::cents;
mod published;
pub use published::{Origin, Published, PublishedRow};
mod compare;
pub use compare::{Comparison, Group, GroupStatus, StatReport, State, Unit};
pub use compare::{Metrics, Totals};
mod multi;
pub use multi::{
    FilterAudit, FilterOp, FilterRule, FilterValue, GroupKey, KeyPart, MultiGroupComparison,
    MultiGroupExpected, MultiGroupPlan, MultiGroupReport, MultiGroupRow, MultiRules,
};
mod rounding;
pub use rounding::{
    aggregate_with_rounding, compare_with_tolerance, ExactDecimal, RoundingComparison,
    RoundingMethod, RoundingPolicy, RoundingStage, ToleranceStatus,
};
