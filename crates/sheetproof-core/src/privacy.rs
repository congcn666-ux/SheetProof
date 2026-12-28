//! 禁发字段只在原表已确认的范围内收集。对外仅提供计数和有限坐标，不派生原值的调试输出。
use crate::{
    engine::{Code, Diagnostic, Role},
    package::{Catalog, Workbook},
    spreadsheet::{Binding, DateSystem, Scalar},
};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    io::{Read, Seek},
};

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Deserialize, serde::Serialize,
)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Semantic {
    Text,
    Name,
    Identifier,
    Phone,
    Email,
}
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Deserialize, serde::Serialize,
)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Placeholder {
    Zero,
    NoneText,
    Dash,
    NotAvailable,
}
impl Placeholder {
    fn detect(raw: &str) -> Option<Self> {
        match raw {
            "0" => Some(Self::Zero),
            "无" => Some(Self::NoneText),
            "-" | "—" => Some(Self::Dash),
            "N/A" | "n/a" => Some(Self::NotAvailable),
            _ => None,
        }
    }
}
#[derive(Clone)]
pub struct FieldSpec {
    pub column: u16,
    pub semantic: Semantic,
    excluded: BTreeSet<Placeholder>,
}
impl FieldSpec {
    pub fn new(column: u16, semantic: Semantic) -> Self {
        Self {
            column,
            semantic,
            excluded: BTreeSet::new(),
        }
    }
    pub fn confirm_exclusion(&mut self, p: Placeholder) {
        self.excluded.insert(p);
    }
}

pub struct FieldReview {
    pub id: u16,
    pub column: u16,
    pub semantic: Semantic,
    pub blank: u32,
    pub errors: u32,
    pub unreadable: u32,
    pub cached: u32,
    pub precision_risk: u32,
    pub placeholders: BTreeMap<Placeholder, u32>,
    pub excluded: u32,
    pub distinct: u32,
    pub duplicates: u32,
    pub hidden_rows: u32,
}
impl FieldReview {
    pub fn has_gaps(&self) -> bool {
        self.distinct == 0 || self.errors + self.unreadable + self.precision_risk + self.cached > 0
    }
}

#[derive(Clone, Copy, Eq, PartialEq, Hash)]
pub enum ValueKind {
    Text,
    Number,
    Boolean,
    IsoDate,
    Serial1900,
    Serial1904,
}
impl ValueKind {
    fn decode<'a>(value: Scalar<'a>) -> Option<(Self, &'a str)> {
        Some(match value {
            Scalar::Text(v) => (Self::Text, v),
            Scalar::Number(v) => (Self::Number, v),
            Scalar::Boolean(b) => (Self::Boolean, if b { "1" } else { "0" }),
            Scalar::IsoDate(v) => (Self::IsoDate, v),
            Scalar::DateSerial(v, DateSystem::Excel1900) => (Self::Serial1900, v),
            Scalar::DateSerial(v, DateSystem::Excel1904) => (Self::Serial1904, v),
            _ => return None,
        })
    }
}
mod matching;
mod sheets;
pub use matching::{Changes, Hit, Matcher, Strength};
pub use sheets::{CellSite, ReferenceState, SheetCheck, SheetScan, StringEvidence};

fn precision_risk(kind: ValueKind, raw: &str) -> bool {
    kind == ValueKind::Number
        && (raw.contains(['e', 'E']) || raw.bytes().filter(u8::is_ascii_digit).count() > 15)
}

#[derive(Default)]
struct Origin {
    count: u32,
    cached: u32,
    rows: Vec<u32>,
}

/// 仅在当前对照集中有效。列号由字段号在 reviews 中定位。
pub struct ExactSource<'a> {
    pub field: u16,
    pub count: u32,
    pub cached: u32,
    pub sample_rows: &'a [u32],
}
#[derive(Default)]
struct Value {
    id: u32,
    origins: BTreeMap<u16, Box<Origin>>,
}
#[derive(Default)]
pub struct SourceFields {
    reviews: Vec<FieldReview>,
    bytes_left: usize,
    values: HashMap<ValueKind, HashMap<Box<str>, Value>>,
}
impl SourceFields {
    pub fn exact(&self, kind: ValueKind, raw: &str) -> Result<Vec<ExactSource<'_>>, Code> {
        if !self.can_index() {
            return Err(Code::EmptySelection);
        }
        let Some(v) = self.values.get(&kind).and_then(|map| map.get(raw)) else {
            return Ok(Vec::new());
        };
        Ok(v.origins
            .iter()
            .map(|(&field, origin)| ExactSource {
                field,
                count: origin.count,
                cached: origin.cached,
                sample_rows: &origin.rows,
            })
            .collect())
    }
    #[cfg(windows)]
    pub(crate) fn into_reviews(self) -> Vec<FieldReview> {
        self.reviews
    }
    pub fn reviews(&self) -> &[FieldReview] {
        &self.reviews
    }
    pub fn can_index(&self) -> bool {
        !self.reviews.is_empty() && self.reviews.iter().all(|r| r.distinct > 0)
    }
}
pub(crate) type SheetObserver<'a> = dyn FnMut(
        usize,
        Result<&crate::spreadsheet::Cell<'_>, Code>,
        &crate::spreadsheet::Styles,
        &mut usize,
    ) + 'a;

fn charge(left: &mut usize, n: usize) -> Result<(), Code> {
    *left = left.checked_sub(n).ok_or(Code::IndexBudget)?;
    Ok(())
}
/// 禁发字段与统计共用单元格流和索引预算。仅在工作表完整读取后交付。
pub(crate) struct FieldCollector<'a> {
    specs: &'a [FieldSpec],
    columns: BTreeMap<u16, usize>,
    range: crate::spreadsheet::CellRange,
    last_id: u32,
    result: SourceFields,
}
impl<'a> FieldCollector<'a> {
    pub(crate) fn new(
        binding: &Binding,
        specs: &'a [FieldSpec],
        left: &mut usize,
    ) -> Result<Self, Diagnostic> {
        let role = binding.role();
        let err = |code| Diagnostic { role, code };
        let invalid = err(Code::InvalidField);
        if role != Role::Source || specs.is_empty() || specs.len() > binding.selected().len() {
            return Err(invalid);
        }
        let range = binding.selection().data;
        let mut result = SourceFields::default();
        let mut columns = BTreeMap::new();
        let selected: BTreeSet<_> = binding.selected().iter().map(|c| c.column).collect();
        for (i, spec) in specs.iter().enumerate() {
            if !selected.contains(&spec.column) || columns.insert(spec.column, i).is_some() {
                return Err(invalid);
            }
            charge(left, 512).map_err(err)?;
            result.reviews.push(FieldReview {
                id: (i + 1) as u16,
                column: spec.column,
                semantic: spec.semantic,
                blank: range.last_row - range.first_row + 1,
                errors: 0,
                unreadable: 0,
                cached: 0,
                precision_risk: 0,
                placeholders: BTreeMap::new(),
                excluded: 0,
                distinct: 0,
                duplicates: 0,
                hidden_rows: binding.hidden_rows,
            });
        }

        if binding.merges.iter().any(|m| {
            m.first_row <= range.last_row
                && m.last_row >= range.first_row
                && columns.range(m.first_col..=m.last_col).next().is_some()
        }) {
            return Err(err(Code::InvalidMerge));
        }
        Ok(Self {
            specs,
            columns,
            range,
            last_id: 0,
            result,
        })
    }
    pub(crate) fn observe(
        &mut self,
        cell: &crate::spreadsheet::Cell<'_>,
        styles: &crate::spreadsheet::Styles,
        left: &mut usize,
    ) -> Result<(), Code> {
        let p = cell.position;
        let Some(&i) = self.columns.get(&p.column) else {
            return Ok(());
        };
        if !(self.range.first_row..=self.range.last_row).contains(&p.row) {
            return Ok(());
        }
        let r = &mut self.result.reviews[i];
        let scalar = cell.scalar(styles);
        let cached = cell.formula.is_some();
        if !cached
            && (matches!(scalar, Scalar::Blank)
                || matches!(scalar,Scalar::Text(s) if s.trim().is_empty()))
        {
            return Ok(());
        }
        r.blank -= 1;
        if matches!(scalar, Scalar::Error(_)) {
            r.errors += 1;
            return Ok(());
        }
        let Some((kind, raw)) = ValueKind::decode(scalar).filter(|(_, s)| !s.trim().is_empty())
        else {
            r.unreadable += 1;
            return Ok(());
        };
        if matches!(kind, ValueKind::Number | ValueKind::Text) {
            if let Some(ph) = Placeholder::detect(raw) {
                *r.placeholders.entry(ph).or_default() += 1;
                if self.specs[i].excluded.contains(&ph) {
                    r.excluded += 1;
                    return Ok(());
                }
            }
        }
        r.cached += u32::from(cached);
        r.precision_risk += u32::from(precision_risk(kind, raw));
        let map = self.result.values.entry(kind).or_default();
        let value = match map.get_mut(raw) {
            Some(v) => v,
            None => {
                charge(left, 160 + raw.len())?;
                self.last_id += 1;
                map.entry(raw.into()).or_insert_with(|| Value {
                    id: self.last_id,
                    ..Value::default()
                })
            }
        };
        let source = match value.origins.entry(r.id) {
            std::collections::btree_map::Entry::Vacant(slot) => {
                charge(left, 224)?;
                r.distinct += 1;
                slot.insert(Box::default())
            }
            std::collections::btree_map::Entry::Occupied(slot) => {
                r.duplicates += 1;
                slot.into_mut()
            }
        };
        if source.rows.len() < 20 {
            if source.rows.len() == source.rows.capacity() {
                let extra = source.rows.len().max(4).min(20 - source.rows.len());
                charge(left, extra * std::mem::size_of::<u32>())?;
                source
                    .rows
                    .try_reserve_exact(extra)
                    .map_err(|_| Code::IndexBudget)?;
            }
            source.rows.push(p.row);
        }
        source.count += 1;
        source.cached += u32::from(cached);
        Ok(())
    }
    pub(crate) fn finish(mut self, left: usize) -> SourceFields {
        self.result.bytes_left = left;
        self.result
    }
}

impl<R: Read + Seek> Workbook<'_, R> {
    pub fn source_fields(
        &mut self,
        catalog: &Catalog,
        prior: &Binding,
        specs: &[FieldSpec],
    ) -> Result<SourceFields, Diagnostic> {
        let role = self.role();
        let err = |code| Diagnostic { role, code };
        let invalid = err(Code::InvalidField);
        if role != Role::Source {
            return Err(invalid);
        }
        let binding = self.rebind(catalog, prior)?;
        let mut left = self.control().budget().index_bytes;
        let mut collector = FieldCollector::new(&binding, specs, &mut left)?;
        let part = self
            .sheet_map(catalog)?
            .sheets
            .into_iter()
            .find(|s| s.order == binding.selection().sheet_order)
            .and_then(|s| s.part)
            .ok_or(invalid)?;

        let styles = self.styles(catalog)?;
        let table = self.string_table_limited(catalog, &mut left)?;
        self.read_cells(part, &table, |cell| {
            collector.observe(&cell, &styles, &mut left)
        })
        .map_err(|e| err(e.code))?;
        Ok(collector.finish(left))
    }
}

mod pivot;
pub use pivot::{CacheLink, PivotMap, PivotUser};

mod cache;
pub use cache::{
    CacheDictionary, CacheField, CacheIssue, CacheItem, CacheKind, CacheReport, RecordCoverage,
    RecordSite,
};

mod chart;
pub use chart::{ChartSummary, ChartUser};

mod threaded;

mod external_link;

mod drawing;

mod expressions;
mod text;
pub use text::{TextIssue, TextScan, TextSite, TextSource};

mod objects;
pub use objects::{ObjectInventory, ObjectKind, PartReview, PartState};

mod report;
pub use report::{
    CacheSummary, DetectorCoverage, DetectorStatus, Example, Group, PrivacyGap, PrivacyReport,
    PrivacyRule, PrivacySummary, Site, Unit,
};
