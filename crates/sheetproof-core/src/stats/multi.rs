//! 多维类型化分组与受限筛选（X1-08）。
//! - 使用有序类型化元组键 `GroupKey(Vec<KeyPart>)`，绝不拼接文本键，防止不同元组错误合并。
//! - 筛选仅允许封闭受限条件枚举，不执行任意表达式/脚本，并独立记录纳入/排除行数。
//! - 统计筛选绝不缩小隐私禁发字段的收集范围（先入隐私索引，再按统计条件筛选）。
use super::{
    decimal::cents, Count, CountMode, Currency, Detail, GroupMode, GroupStatus, Money, Reading,
    Reason, TotalMode,
};
use crate::{
    engine::{Code, Diagnostic, Role},
    package::{Catalog, Workbook},
    privacy::{FieldCollector, FieldSpec, SourceFields},
    spreadsheet::{Binding, Cell, Scalar, Styles},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Read, Seek},
};

/// 有序类型化分组键分量，保留值类型避免文本与数值或拼接冲突。
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum KeyPart {
    Text(String),
    Number(String),
    Boolean(bool),
}

/// 多维有序复合键（禁止直接拼接文本键）。
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct GroupKey(pub Vec<KeyPart>);

/// 封闭筛选值枚举。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum FilterValue {
    Text(String),
    Number(String),
    Boolean(bool),
}

/// 受限筛选操作符，绝不开放脚本或表达式求值。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "op",
    content = "arg",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum FilterOp {
    Eq(FilterValue),
    NotEq(FilterValue),
    In(Vec<FilterValue>),
    NotIn(Vec<FilterValue>),
    GreaterThanCents(i128),
    GreaterEqCents(i128),
    LessThanCents(i128),
    LessEqCents(i128),
    NonEmpty,
    IsEmpty,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FilterRule {
    pub column: u16,
    pub op: FilterOp,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct FilterAudit {
    pub total_rows: u32,
    pub included_rows: u32,
    pub excluded_rows: u32,
    pub hidden_excluded: u32,
    pub per_rule_excluded: Vec<u32>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MultiRules {
    pub source_groups: Vec<u16>,
    pub published_groups: Vec<u16>,
    pub group_mode: GroupMode,
    pub exclude_hidden: bool,
    pub filters: Vec<FilterRule>,
    pub count: Option<Count>,
    pub money: Option<Money>,
    pub total_mode: Option<TotalMode>,
    /// 旧模板未显式指定时默认严格零容差。
    #[serde(default)]
    pub rounding: super::RoundingPolicy,
}

pub struct MultiGroupPlan<'a> {
    pub source: &'a Binding,
    pub published: &'a Binding,
    pub rules: MultiRules,
}

pub struct MultiGroupExpected {
    pub filter_audit: FilterAudit,
    pub groups: BTreeMap<GroupKey, Detail>,
    pub group_sum: Reading,
    pub global: Reading,
    pub amount: Reading,
}

#[derive(Clone, Debug)]
pub struct MultiGroupRow {
    pub key: GroupKey,
    pub count: Reading,
    pub amount: Reading,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MultiGroupComparison {
    pub key: GroupKey,
    pub status: GroupStatus,
    pub expected_count: Reading,
    pub published_count: Reading,
    pub expected_amount: Reading,
    pub published_amount: Reading,
}

pub struct MultiGroupReport {
    pub filter_audit: FilterAudit,
    pub groups: Vec<MultiGroupComparison>,
    pub expected_group_sum: Reading,
    pub expected_global: Reading,
    pub expected_amount: Reading,
}

impl MultiGroupReport {
    pub fn has_differences(&self) -> bool {
        self.groups.iter().any(|g| {
            g.status != GroupStatus::Paired
                || g.expected_count != g.published_count
                || g.expected_amount != g.published_amount
        })
    }
}

fn scalar_to_key_part(scalar: Scalar<'_>, mode: GroupMode) -> Option<KeyPart> {
    match scalar {
        Scalar::Text(s) => {
            let v = if mode == GroupMode::TrimConfirmed {
                s.trim()
            } else {
                s
            };
            (!v.trim().is_empty()).then(|| KeyPart::Text(v.to_owned()))
        }
        Scalar::Number(s) => (!s.trim().is_empty()).then(|| KeyPart::Number(s.trim().to_owned())),
        Scalar::Boolean(b) => Some(KeyPart::Boolean(b)),
        _ => None,
    }
}

fn cell_matches_filter(cell: Option<&OwnedCell>, op: &FilterOp) -> bool {
    let empty = cell.is_none_or(|c| matches!(c, OwnedCell::Blank));
    match op {
        FilterOp::IsEmpty => empty,
        FilterOp::NonEmpty => !empty,
        FilterOp::Eq(target) => cell.is_some_and(|c| c.equals(target)),
        FilterOp::NotEq(target) => !cell.is_some_and(|c| c.equals(target)),
        FilterOp::In(list) => cell.is_some_and(|c| list.iter().any(|v| c.equals(v))),
        FilterOp::NotIn(list) => !cell.is_some_and(|c| list.iter().any(|v| c.equals(v))),
        FilterOp::GreaterThanCents(bound) => {
            cell.and_then(|c| c.as_cents()).is_some_and(|v| v > *bound)
        }
        FilterOp::GreaterEqCents(bound) => {
            cell.and_then(|c| c.as_cents()).is_some_and(|v| v >= *bound)
        }
        FilterOp::LessThanCents(bound) => {
            cell.and_then(|c| c.as_cents()).is_some_and(|v| v < *bound)
        }
        FilterOp::LessEqCents(bound) => {
            cell.and_then(|c| c.as_cents()).is_some_and(|v| v <= *bound)
        }
    }
}

#[derive(Clone, Debug)]
enum OwnedCell {
    Blank,
    Text(String),
    Number(String),
    Boolean(bool),
    Error,
}

impl OwnedCell {
    fn from_cell(cell: &Cell<'_>, styles: &Styles) -> Self {
        match cell.scalar(styles) {
            Scalar::Blank => Self::Blank,
            Scalar::Text(s) if s.trim().is_empty() => Self::Blank,
            Scalar::Text(s) => Self::Text(s.to_owned()),
            Scalar::Number(s) => Self::Number(s.to_owned()),
            Scalar::Boolean(b) => Self::Boolean(b),
            _ => Self::Error,
        }
    }

    fn equals(&self, val: &FilterValue) -> bool {
        match (self, val) {
            (Self::Text(a), FilterValue::Text(b)) => a == b,
            (Self::Number(a), FilterValue::Number(b)) => a.trim() == b.trim(),
            (Self::Boolean(a), FilterValue::Boolean(b)) => a == b,
            _ => false,
        }
    }

    fn as_cents(&self) -> Option<i128> {
        match self {
            Self::Number(s) | Self::Text(s) => cents(s.trim(), Currency::Yuan).ok(),
            _ => None,
        }
    }

    fn as_key_part(&self, mode: GroupMode) -> Option<KeyPart> {
        match self {
            Self::Text(s) => scalar_to_key_part(Scalar::Text(s), mode),
            Self::Number(s) => scalar_to_key_part(Scalar::Number(s), mode),
            Self::Boolean(b) => Some(KeyPart::Boolean(*b)),
            _ => None,
        }
    }

    fn as_distinct_key(&self) -> Result<(bool, String), Reason> {
        match self {
            Self::Text(s) => Ok((false, s.clone())),
            Self::Number(s) if s.len() <= 15 && s.bytes().all(|b| b.is_ascii_digit()) => {
                Ok((true, s.clone()))
            }
            Self::Blank => Err(Reason::MissingKey),
            _ => Err(Reason::UnreliableKey),
        }
    }

    fn as_money(&self, unit: Currency) -> Reading {
        match self {
            Self::Number(s) | Self::Text(s) => match cents(s.trim(), unit) {
                Ok(v) => Reading::Value(v),
                Err(r) => Reading::Invalid(r),
            },
            Self::Blank => Reading::Invalid(Reason::Blank),
            _ => Reading::Invalid(Reason::Unsupported),
        }
    }

    fn as_count(&self) -> Reading {
        match self {
            Self::Number(s) | Self::Text(s) => match super::decimal::scaled(s.trim(), 0) {
                Ok(v) if v >= 0 => Reading::Value(v),
                Ok(_) => Reading::Invalid(Reason::NegativeCount),
                Err(Reason::SubCent) => Reading::Invalid(Reason::FractionalCount),
                Err(r) => Reading::Invalid(r),
            },
            Self::Blank => Reading::Invalid(Reason::Blank),
            _ => Reading::Invalid(Reason::Unsupported),
        }
    }
}

fn validate_multi_rules(rules: &MultiRules) -> Result<(), Code> {
    if rules.source_groups.is_empty()
        || rules.source_groups.len() != rules.published_groups.len()
        || (rules.count.is_none() && rules.money.is_none())
    {
        return Err(Code::InvalidSelection);
    }
    let src_set: BTreeSet<u16> = rules.source_groups.iter().copied().collect();
    let dst_set: BTreeSet<u16> = rules.published_groups.iter().copied().collect();
    if src_set.len() != rules.source_groups.len() || dst_set.len() != rules.published_groups.len() {
        return Err(Code::InvalidSelection);
    }
    Ok(())
}

impl<'a> MultiGroupPlan<'a> {
    pub fn compile(
        source: &'a Binding,
        published: &'a Binding,
        rules: MultiRules,
    ) -> Result<Self, Code> {
        if source.role() != Role::Source || published.role() != Role::Published {
            return Err(Code::InvalidSelection);
        }
        validate_multi_rules(&rules)?;
        Ok(Self {
            source,
            published,
            rules,
        })
    }

    /// 同一遍原表扫描中：先将所有原表行纳入禁发字段索引（不受筛选缩小），再应用受限筛选与多维类型化分组重算。
    pub fn expected_with_fields<R: Read + Seek>(
        &self,
        wb: &mut Workbook<'_, R>,
        cat: &Catalog,
        specs: &[FieldSpec],
    ) -> Result<(MultiGroupExpected, SourceFields), Diagnostic> {
        let role = wb.role();
        let err = |code| Diagnostic { role, code };
        if role != Role::Source {
            return Err(err(Code::InvalidSelection));
        }
        let binding = wb.rebind(cat, self.source)?;
        let mut left = wb.control().budget().index_bytes;
        let mut collector = FieldCollector::new(&binding, specs, &mut left)?;
        let part = wb
            .sheet_map(cat)?
            .sheets
            .into_iter()
            .find(|s| s.order == binding.selection().sheet_order)
            .and_then(|s| s.part)
            .ok_or(err(Code::InvalidSelection))?;
        let styles = wb.styles(cat)?;
        let table = wb.string_table_limited(cat, &mut left)?;
        let range = binding.selection().data;

        let mut needed_cols: BTreeSet<u16> = self.rules.source_groups.iter().copied().collect();
        for f in &self.rules.filters {
            needed_cols.insert(f.column);
        }
        if let Some(Count {
            mode: CountMode::Distinct(k),
            ..
        }) = self.rules.count
        {
            needed_cols.insert(k);
        }
        if let Some(m) = self.rules.money {
            needed_cols.insert(m.source);
        }

        let mut rows: BTreeMap<u32, (bool, BTreeMap<u16, OwnedCell>)> = BTreeMap::new();
        wb.read_cells(part, &table, |cell| {
            // 第一步：无条件送入隐私禁发字段收集器，绝不因统计筛选或隐藏行缩小隐私索引范围！
            collector.observe(&cell, &styles, &mut left)?;
            let p = cell.position;
            if !(range.first_row..=range.last_row).contains(&p.row)
                || !needed_cols.contains(&p.column)
            {
                return Ok(());
            }
            let entry = rows
                .entry(p.row)
                .or_insert_with(|| (p.row_hidden, BTreeMap::new()));
            entry.0 |= p.row_hidden;
            entry
                .1
                .insert(p.column, OwnedCell::from_cell(&cell, &styles));
            Ok(())
        })
        .map_err(|e| err(e.code))?;

        let fields = collector.finish(left);
        let mut filter_audit = FilterAudit {
            per_rule_excluded: vec![0; self.rules.filters.len()],
            ..FilterAudit::default()
        };
        let mut groups: BTreeMap<GroupKey, (Detail, BTreeSet<(bool, String)>)> = BTreeMap::new();
        let mut global_keys: BTreeSet<(bool, String)> = BTreeSet::new();
        let mut global_invalid: Option<Reason> = None;

        for (row_num, (hidden, cols)) in rows {
            if cols.values().all(|c| matches!(c, OwnedCell::Blank)) {
                continue;
            }
            filter_audit.total_rows += 1;
            if self.rules.exclude_hidden && hidden {
                filter_audit.excluded_rows += 1;
                filter_audit.hidden_excluded += 1;
                continue;
            }
            let mut blocked = false;
            for (idx, rule) in self.rules.filters.iter().enumerate() {
                if !cell_matches_filter(cols.get(&rule.column), &rule.op) {
                    filter_audit.per_rule_excluded[idx] += 1;
                    blocked = true;
                    break;
                }
            }
            if blocked {
                filter_audit.excluded_rows += 1;
                continue;
            }
            filter_audit.included_rows += 1;

            let mut key_parts = Vec::with_capacity(self.rules.source_groups.len());
            for &col in &self.rules.source_groups {
                let Some(kp) = cols
                    .get(&col)
                    .and_then(|c| c.as_key_part(self.rules.group_mode))
                else {
                    return Err(err(Code::InvalidSelection));
                };
                key_parts.push(kp);
            }
            let gk = GroupKey(key_parts);
            let (detail, keys) = groups.entry(gk).or_default();
            detail.rows += 1;
            if let Some(m) = self.rules.money {
                let v = cols
                    .get(&m.source)
                    .map_or(Reading::Invalid(Reason::Blank), |c| {
                        c.as_money(m.source_unit)
                    });
                detail.amount = detail.amount.plus(v);
            }
            match self.rules.count.map(|c| c.mode) {
                None => {}
                Some(CountMode::Rows) => {
                    detail.count = Reading::Value(detail.rows.into());
                }
                Some(CountMode::Distinct(kcol)) => {
                    let key_res = cols
                        .get(&kcol)
                        .map_or(Err(Reason::MissingKey), OwnedCell::as_distinct_key);
                    match key_res {
                        Ok(k) => {
                            if !keys.insert(k.clone()) {
                                detail.duplicates.add(row_num);
                            } else {
                                global_keys.insert(k);
                            }
                            if !matches!(detail.count, Reading::Invalid(_)) {
                                detail.count = Reading::Value(keys.len() as i128);
                            }
                        }
                        Err(reason) => {
                            detail.bad_keys.add(row_num);
                            detail.count = Reading::Invalid(reason);
                            global_invalid = global_invalid.or(Some(reason));
                        }
                    }
                }
            }
        }

        let mut group_sum = if self.rules.count.is_some() {
            Reading::Value(0)
        } else {
            Reading::NotRequested
        };
        let mut amount_sum = if self.rules.money.is_some() {
            Reading::Value(0)
        } else {
            Reading::NotRequested
        };
        let mut out_groups = BTreeMap::new();
        for (gk, (detail, _)) in groups {
            if self.rules.count.is_some() {
                group_sum = group_sum.plus(detail.count);
            }
            if self.rules.money.is_some() {
                amount_sum = amount_sum.plus(detail.amount);
            }
            out_groups.insert(gk, detail);
        }
        let global = match self.rules.count.map(|c| c.mode) {
            Some(CountMode::Distinct(_)) => match global_invalid {
                Some(r) => Reading::Invalid(r),
                None => Reading::Value(global_keys.len() as i128),
            },
            _ => Reading::NotRequested,
        };
        Ok((
            MultiGroupExpected {
                filter_audit,
                groups: out_groups,
                group_sum,
                global,
                amount: amount_sum,
            },
            fields,
        ))
    }

    pub fn reconcile_published<R: Read + Seek>(
        &self,
        wb: &mut Workbook<'_, R>,
        cat: &Catalog,
        expected: &MultiGroupExpected,
    ) -> Result<MultiGroupReport, Diagnostic> {
        let role = wb.role();
        let err = |code| Diagnostic { role, code };
        if role != Role::Published {
            return Err(err(Code::InvalidSelection));
        }
        let binding = wb.rebind_statistics(cat, self.published)?;
        let part = wb
            .sheet_map(cat)?
            .sheets
            .into_iter()
            .find(|s| s.order == binding.selection().sheet_order)
            .and_then(|s| s.part)
            .ok_or(err(Code::InvalidSelection))?;
        let styles = wb.styles(cat)?;
        let table = wb.string_table(cat)?;
        let range = binding.selection().data;

        let mut needed: BTreeSet<u16> = self.rules.published_groups.iter().copied().collect();
        if let Some(c) = self.rules.count {
            needed.insert(c.published);
        }
        if let Some(m) = self.rules.money {
            needed.insert(m.published);
        }

        let mut rows: BTreeMap<u32, BTreeMap<u16, OwnedCell>> = BTreeMap::new();
        wb.read_cells(part, &table, |cell| {
            let p = cell.position;
            if !(range.first_row..=range.last_row).contains(&p.row) || !needed.contains(&p.column) {
                return Ok(());
            }
            rows.entry(p.row)
                .or_default()
                .insert(p.column, OwnedCell::from_cell(&cell, &styles));
            Ok(())
        })
        .map_err(|e| err(e.code))?;

        let mut pub_map: BTreeMap<GroupKey, Vec<MultiGroupRow>> = BTreeMap::new();
        for (_, cols) in rows {
            if cols.values().all(|c| matches!(c, OwnedCell::Blank)) {
                continue;
            }
            let mut key_parts = Vec::with_capacity(self.rules.published_groups.len());
            for &col in &self.rules.published_groups {
                let Some(kp) = cols
                    .get(&col)
                    .and_then(|c| c.as_key_part(self.rules.group_mode))
                else {
                    return Err(err(Code::InvalidSelection));
                };
                key_parts.push(kp);
            }
            let gk = GroupKey(key_parts);
            let count = self.rules.count.map_or(Reading::NotRequested, |c| {
                cols.get(&c.published)
                    .map_or(Reading::Invalid(Reason::Blank), OwnedCell::as_count)
            });
            let amount = self.rules.money.map_or(Reading::NotRequested, |m| {
                cols.get(&m.published)
                    .map_or(Reading::Invalid(Reason::Blank), |v| {
                        v.as_money(m.published_unit)
                    })
            });
            pub_map.entry(gk.clone()).or_default().push(MultiGroupRow {
                key: gk,
                count,
                amount,
            });
        }

        let all_keys: BTreeSet<GroupKey> = expected
            .groups
            .keys()
            .chain(pub_map.keys())
            .cloned()
            .collect();
        let mut comparisons = Vec::with_capacity(all_keys.len());
        for gk in all_keys {
            let exp = expected.groups.get(&gk);
            let pub_rows = pub_map.get(&gk);
            match (exp, pub_rows) {
                (Some(e), None) => comparisons.push(MultiGroupComparison {
                    key: gk,
                    status: GroupStatus::Missing,
                    expected_count: e.count,
                    published_count: Reading::NotRequested,
                    expected_amount: e.amount,
                    published_amount: Reading::NotRequested,
                }),
                (None, Some(rows)) => comparisons.push(MultiGroupComparison {
                    key: gk,
                    status: GroupStatus::Extra,
                    expected_count: Reading::NotRequested,
                    published_count: rows[0].count,
                    expected_amount: Reading::NotRequested,
                    published_amount: rows[0].amount,
                }),
                (Some(e), Some(rows)) if rows.len() > 1 => comparisons.push(MultiGroupComparison {
                    key: gk,
                    status: GroupStatus::Duplicate,
                    expected_count: e.count,
                    published_count: rows[0].count,
                    expected_amount: e.amount,
                    published_amount: rows[0].amount,
                }),
                (Some(e), Some(rows)) => comparisons.push(MultiGroupComparison {
                    key: gk,
                    status: GroupStatus::Paired,
                    expected_count: e.count,
                    published_count: rows[0].count,
                    expected_amount: e.amount,
                    published_amount: rows[0].amount,
                }),
                (None, None) => {}
            }
        }
        Ok(MultiGroupReport {
            filter_audit: expected.filter_audit.clone(),
            groups: comparisons,
            expected_group_sum: expected.group_sum,
            expected_global: expected.global,
            expected_amount: expected.amount,
        })
    }
}
