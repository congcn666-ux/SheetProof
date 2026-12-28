//! 只暂存一行的三个映射值。空行包括范围内未物理写出的行。
use super::{CountMode, GroupMode, Mapping, Origin, Plan};
use crate::{
    engine::{Code, Diagnostic, Role},
    package::{Catalog, Workbook},
    spreadsheet::{Cell, CellRange, Scalar, Styles},
};
use std::{
    collections::BTreeMap,
    io::{Read, Seek},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RowIssue {
    MissingGroup,
    MergedGroup,
    PivotGroup,
    InvalidGroup,
    FormulaGroup,
    UnexpectedTotal,
    MissingTotal,
    InvalidTotal,
}
#[derive(Default)]
pub struct Problem {
    pub count: u32,
    pub rows: Vec<u32>,
}
impl Problem {
    pub(super) fn add(&mut self, n: u32) {
        self.count += 1;
        if self.rows.len() < 20 {
            self.rows.push(n)
        }
    }
}
#[derive(Default)]
pub struct RowAudit {
    pub details: u32,
    pub blank: u32,
    pub hidden: u32,
    pub excluded: u32,
    pub total_seen: bool,
    pub trim_collisions: u32,
    pub groups: BTreeMap<String, u32>,
    pub problems: BTreeMap<RowIssue, Problem>,
}
impl RowAudit {
    fn problem(&mut self, issue: RowIssue, row: u32) {
        self.problems.entry(issue).or_default().add(row)
    }
}

#[derive(Default, PartialEq, Eq)]
pub(super) enum Kind {
    #[default]
    Blank,
    Text,
    Number,
    Error,
    Invalid,
    Merged,
}
#[derive(Default)]
pub(super) struct Datum {
    pub kind: Kind,
    pub raw: String,
    pub formula: bool,
    pub origin: Origin,
}
impl Datum {
    fn decode(c: &Cell<'_>, styles: &Styles) -> Self {
        let (kind, s) = match c.scalar(styles) {
            Scalar::Blank => (Kind::Blank, ""),
            Scalar::Text(s) if s.trim().is_empty() => (Kind::Blank, ""),
            Scalar::Text(s) => (Kind::Text, s),
            Scalar::Number(s) => (Kind::Number, s),
            Scalar::Error(_) => (Kind::Error, ""),
            _ => (Kind::Invalid, ""),
        };
        Self {
            kind,
            raw: s.to_owned(),
            formula: c.formula.is_some(),
            origin: Origin::Cell,
        }
    }
}
#[derive(Default)]
pub(super) struct Row {
    pub number: u32,
    pub hidden: bool,
    pub group: Datum,
    pub count: Datum,
    pub money: Datum,
}
pub(super) fn reserve(left: &mut usize, n: usize) -> Result<(), Code> {
    *left = left.checked_sub(n).ok_or(Code::IndexBudget)?;
    Ok(())
}
// 每列按起点排序并保存截止行前缀最大值，避免对每一行遍历所有透视表。
struct Column {
    intervals: Vec<(u32, u32)>,
    uncertain: bool,
}
impl Column {
    fn new(locations: &[CellRange], col: u16, uncertain: bool) -> Self {
        let mut intervals: Vec<_> = locations
            .iter()
            .filter(|r| (r.first_col..=r.last_col).contains(&col))
            .map(|r| (r.first_row, r.last_row))
            .collect();
        intervals.sort_unstable();
        let mut end = 0;
        for (_, last) in &mut intervals {
            end = end.max(*last);
            *last = end;
        }
        Self {
            intervals,
            uncertain,
        }
    }
    fn contains(&self, n: u32) -> bool {
        let i = self.intervals.partition_point(|r| r.0 <= n);
        i > 0 && self.intervals[i - 1].1 >= n
    }
    fn origin(&self, n: u32, formula: bool) -> Origin {
        if formula {
            Origin::Formula
        } else if self.contains(n) {
            Origin::Pivot
        } else if self.uncertain {
            Origin::UncertainPivot
        } else {
            Origin::Cell
        }
    }
}
impl Plan<'_> {
    pub fn audit_rows<R: Read + Seek>(
        &self,
        wb: &mut Workbook<'_, R>,
        cat: &Catalog,
    ) -> Result<Option<RowAudit>, Diagnostic> {
        let Self::Requested(m) = self else {
            return Ok(None);
        };
        m.walk(wb, cat, |_, _, _| Ok(())).map(Some)
    }
}
impl Mapping<'_> {
    pub(super) fn walk<R: Read + Seek>(
        &self,
        wb: &mut Workbook<'_, R>,
        cat: &Catalog,
        visit: impl FnMut(Option<&str>, &Row, &mut usize) -> Result<(), Code>,
    ) -> Result<RowAudit, Diagnostic> {
        self.walk_and_index(wb, cat, None, None, visit)
            .map(|(a, _)| a)
    }

    pub(super) fn walk_and_index<R: Read + Seek>(
        &self,
        wb: &mut Workbook<'_, R>,
        cat: &Catalog,
        specs: Option<&[crate::privacy::FieldSpec]>,
        joined: Option<&mut super::published::Joined<'_>>,
        mut visit: impl FnMut(Option<&str>, &Row, &mut usize) -> Result<(), Code>,
    ) -> Result<(RowAudit, Option<crate::privacy::SourceFields>), Diagnostic> {
        let r = self.rules;
        let role = wb.role();
        let err = |code| Diagnostic { role, code };
        let (prior, group, count, money, total) = match role {
            Role::Source => (
                self.source,
                r.source_group,
                r.count.and_then(|c| match c.mode {
                    CountMode::Rows => None,
                    CountMode::Distinct(k) => Some(k),
                }),
                r.money.map(|m| m.source),
                None,
            ),
            Role::Published => (
                self.published,
                r.published_group,
                r.count.map(|c| c.published),
                r.money.map(|m| m.published),
                r.total.map(|t| t.row),
            ),
        };
        let bound = wb.rebind_statistics(cat, prior)?;
        let merged = |col| Column::new(&bound.merges, col, false);
        let merged_group = merged(group);
        let merged_count = count.map(merged);
        let merged_money = money.map(merged);
        let s = bound.selection();
        let range = s.data;
        let part = wb
            .sheet_map(cat)?
            .sheets
            .into_iter()
            .find(|p| p.order == s.sheet_order)
            .and_then(|p| p.part)
            .ok_or(err(Code::InvalidSheet))?;
        let pivots = wb.pivot_map(cat)?;
        let uncertain = pivots.gaps.contains(&part)
            || cat
                .candidates(crate::package::Kind::PivotTable)
                .any(|id| pivots.gaps.contains(&id));
        let locations: Vec<_> = pivots
            .caches
            .into_iter()
            .flat_map(|c| c.users)
            .filter(|u| u.sheet == part)
            .filter_map(|u| u.location)
            .collect();
        let pivot = |col| Column::new(&locations, col, uncertain);
        let group_origin = pivot(group);
        let count_origin = count.map(pivot);
        let amount_origin = money.map(pivot);
        let mut left = wb.control().budget().index_bytes;
        let mut collector = specs
            .map(|s| crate::privacy::FieldCollector::new(&bound, s, &mut left))
            .transpose()?;

        let mut out = RowAudit {
            blank: range.last_row - range.first_row + 1,
            hidden: bound.hidden_rows,
            ..RowAudit::default()
        };
        let mut spellings = BTreeMap::<String, String>::new();
        let mut consume = |mut row: Row, left: &mut usize| -> Result<(), Code> {
            let n = row.number;
            if n == 0 {
                return Ok(());
            }
            if merged_group.contains(n) {
                row.group.kind = Kind::Merged
            }
            if merged_count.as_ref().is_some_and(|c| c.contains(n)) {
                row.count.kind = Kind::Merged
            }
            if merged_money.as_ref().is_some_and(|c| c.contains(n)) {
                row.money.kind = Kind::Merged
            }
            row.group.origin = group_origin.origin(n, row.group.formula);
            if let Some(col) = &count_origin {
                row.count.origin = col.origin(n, row.count.formula)
            }
            if let Some(col) = &amount_origin {
                row.money.origin = col.origin(n, row.money.formula)
            }
            let value = &row.group.raw;
            let subtotal = matches!(
                value.trim(),
                "合计" | "总计" | "小计" | "总人数" | "Grand Total" | "Subtotal"
            );
            if Some(n) == total {
                out.total_seen = true;
                if row.group.kind != Kind::Text
                    || !subtotal
                    || matches!(value.trim(), "小计" | "Subtotal")
                    || row.group.formula
                {
                    out.problem(RowIssue::InvalidTotal, n);
                }
                return visit(None, &row, left);
            }
            out.blank -= 1;
            if role == Role::Source && r.exclude_hidden && row.hidden {
                out.excluded += 1;
                return Ok(());
            }
            let issue = if row.group.kind == Kind::Merged {
                Some(RowIssue::MergedGroup)
            } else if row.group.formula {
                Some(RowIssue::FormulaGroup)
            } else if role == Role::Source && row.group.origin != Origin::Cell {
                Some(RowIssue::PivotGroup)
            } else if row.group.kind == Kind::Blank {
                Some(RowIssue::MissingGroup)
            } else if row.group.kind != Kind::Text {
                Some(RowIssue::InvalidGroup)
            } else if subtotal {
                Some(RowIssue::UnexpectedTotal)
            } else {
                None
            };
            if let Some(issue) = issue {
                out.problem(issue, n);
                return Ok(());
            }
            let trimmed = value.trim();
            if let Some(first) = spellings.get(trimmed) {
                if !first.is_empty() && first != value {
                    out.trim_collisions += 1;
                    spellings.get_mut(trimmed).ok_or(Code::InvalidCell)?.clear();
                }
            } else {
                reserve(left, 192 + trimmed.len() + value.len())?;
                spellings.insert(trimmed.to_owned(), value.clone());
            }
            let group = if r.group_mode == GroupMode::TrimConfirmed {
                trimmed
            } else {
                value
            };
            if let Some(num) = out.groups.get_mut(group) {
                *num += 1
            } else {
                reserve(left, 128 + group.len())?;
                out.groups.insert(group.to_owned(), 1);
            }
            out.details += 1;
            visit(Some(group), &row, left)
        };
        let mut row = Row::default();
        let mut observe = |c: &Cell<'_>, styles: &Styles, left: &mut usize| -> Result<(), Code> {
            if let Some(index) = collector.as_mut() {
                index.observe(c, styles, left)?;
            }
            let p = c.position;
            if !(range.first_col..=range.last_col).contains(&p.column)
                || (!(range.first_row..=range.last_row).contains(&p.row) && Some(p.row) != total)
            {
                return Ok(());
            }
            if c.issue.is_none()
                && c.formula.is_none()
                && c.value().unwrap_or_default().trim().is_empty()
            {
                return Ok(());
            }
            if p.row != row.number {
                consume(std::mem::take(&mut row), left)?;
                row.number = p.row;
                row.hidden = p.row_hidden;
            }
            if p.column == group {
                row.group = Datum::decode(c, styles);
            }
            if Some(p.column) == count {
                row.count = Datum::decode(c, styles);
            }
            if Some(p.column) == money {
                row.money = Datum::decode(c, styles);
            }
            Ok(())
        };
        if let Some(join) = joined {
            // 统计局部失败时继续全包隐私扫描。选中表未读到末尾则不能交付半张汇总。
            let mut failure = None;
            let mut seen = false;
            let result =
                wb.check_privacy_with(cat, join.fields, &mut |id, cell, styles, remaining| {
                    if id != part || failure.is_some() {
                        return;
                    }
                    seen = true;
                    failure = cell.and_then(|c| observe(c, styles, remaining)).err();
                    left = *remaining;
                });
            let error = result.as_ref().err().copied();
            join.result = Some(result);
            if let Some(e) = error {
                return Err(e);
            }
            if let Some(code) = failure {
                return Err(err(code));
            }
            if !seen {
                return Err(err(Code::InvalidSheet));
            }
        } else {
            let strings = wb.string_table_limited(cat, &mut left)?;
            let styles = wb.styles(cat)?;
            wb.read_cells(part, &strings, |c| observe(&c, &styles, &mut left))
                .map_err(|e| err(e.code))?;
        }
        consume(row, &mut left).map_err(err)?;
        if let Some(n) = total {
            if !out.total_seen {
                out.problem(RowIssue::MissingTotal, n)
            }
        }
        Ok((out, collector.map(|c| c.finish(left))))
    }
}
