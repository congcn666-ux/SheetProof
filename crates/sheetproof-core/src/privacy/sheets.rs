//! 按物理工作表遍历。局部读取失败保留可定位的阳性，失败表的计数仅为下限。
use super::{charge, Hit, Matcher, ValueKind};
use crate::{
    engine::{Code, Diagnostic, Role},
    package::{Catalog, Kind, Workbook},
    spreadsheet::{CellFailure, CellPosition, RichText, Scalar, SheetState, Storage, StringTable},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Read, Seek},
};

#[derive(Clone, Copy)]
pub struct CellSite {
    pub part: usize,
    pub sheet: Option<(u32, SheetState)>,
    pub position: CellPosition,
    pub storage: Storage,
    pub formula_cache: bool,
    pub shared_index: Option<usize>,
}
pub struct SheetCheck {
    pub part: usize,
    pub sheet: Option<(u32, SheetState)>,
    pub cells: u64,
    pub issues: u64,
    pub first_issue: Option<(CellPosition, Code)>,
    pub failure: Option<CellFailure>,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ReferenceState {
    Referenced(u64),
    Unused,
    Unknown,
}
pub struct StringEvidence {
    pub part: usize,
    pub index: usize,
    pub hits: Vec<Hit>,
    pub state: ReferenceState,
    pub examples: Vec<CellSite>,
}
impl StringEvidence {
    fn reference(&mut self, site: CellSite, left: &mut usize) -> Result<(), Code> {
        self.state = match self.state {
            ReferenceState::Referenced(n) => ReferenceState::Referenced(n + 1),
            _ => ReferenceState::Referenced(1),
        };
        if self.examples.len() < 20 {
            if self.examples.len() == self.examples.capacity() {
                let extra = self.examples.len().max(1).min(20 - self.examples.len());
                charge(left, extra * std::mem::size_of::<CellSite>())?;
                self.examples
                    .try_reserve_exact(extra)
                    .map_err(|_| Code::IndexBudget)?;
            }
            self.examples.push(site);
        }
        Ok(())
    }
}
#[derive(Default)]
pub struct SheetScan {
    pub strings: Vec<StringEvidence>,
    pub string_gaps: Vec<(Option<usize>, Code)>,
    pub sheets: Vec<SheetCheck>,
    pub missing_sheets: usize,
    pub positions: u64,
    pub distinct: usize,
}
fn fatal(code: Code) -> bool {
    matches!(
        code,
        Code::Cancelled | Code::Timeout | Code::IndexBudget | Code::WorkLimit | Code::ExpandedLimit
    )
}

impl SheetScan {
    fn inspect_string(
        &mut self,
        part: usize,
        i: usize,
        value: &RichText,
        matcher: &Matcher<'_>,
        left: &mut usize,
    ) -> Result<(), Code> {
        if (value.has_extension || !value.phonetic.is_empty())
            && self.string_gaps.last() != Some(&(Some(part), Code::UnsupportedCell))
        {
            self.string_gaps.push((Some(part), Code::UnsupportedCell));
        }
        let hits = matcher.text(&value.text)?;
        if !hits.is_empty() {
            charge(left, 256 + hits.capacity() * std::mem::size_of::<Hit>())?;
            self.strings.push(StringEvidence {
                part,
                index: i,
                hits,
                state: ReferenceState::Unknown,
                examples: Vec::new(),
            });
        }
        Ok(())
    }
}
impl<R: Read + Seek> Workbook<'_, R> {
    /// 回调一次代表一个物理位置。调用整体返回 Err 时必须丢弃回调结果。
    pub fn scan_sheets(
        &mut self,
        catalog: &Catalog,
        index: &Matcher<'_>,
        emit: impl FnMut(CellSite, &[Hit]) -> Result<(), Code>,
    ) -> Result<SheetScan, Diagnostic> {
        self.scan_sheets_with(catalog, index, emit, &mut |_, _, _, _| {})
    }

    pub(super) fn scan_sheets_with(
        &mut self,
        catalog: &Catalog,
        index: &Matcher<'_>,
        mut emit: impl FnMut(CellSite, &[Hit]) -> Result<(), Code>,
        observe: &mut super::SheetObserver<'_>,
    ) -> Result<SheetScan, Diagnostic> {
        let role = self.role();
        let err = |code| Diagnostic { role, code };
        if role != Role::Published {
            return Err(err(Code::InvalidSelection));
        }
        let map = self.sheet_map(catalog)?;
        let mut out = SheetScan::default();
        let mut known = BTreeMap::new();
        for sheet in map.sheets {
            if let Some(id) = sheet.part {
                known.insert(id, (sheet.order, sheet.state));
            } else {
                out.missing_sheets += 1;
            }
        }
        let styles = self.styles(catalog)?;
        let mut left = index.bytes_left.min(self.control().budget().index_bytes);
        let table = match self.string_table_limited(catalog, &mut left) {
            Ok(t) => t,
            Err(e) if fatal(e.code) => return Err(e),
            Err(e) => {
                out.string_gaps.push((None, e.code));
                StringTable::unavailable(role)
            }
        };
        for id in catalog.candidates(Kind::SharedStrings) {
            if table.part() == Some(id) {
                for (i, value) in table.values().iter().enumerate() {
                    match out.inspect_string(id, i, value, index, &mut left) {
                        Ok(()) => {}
                        Err(e) if fatal(e) => return Err(err(e)),
                        Err(e) => {
                            out.string_gaps.push((Some(id), e));
                            break;
                        }
                    }
                }
            } else {
                out.string_gaps.push((Some(id), Code::InvalidRelationship));
                if let Err(e) =
                    self.walk_strings(id, |i, v| out.inspect_string(id, i, &v, index, &mut left))
                {
                    if fatal(e.code) {
                        return Err(e);
                    }
                    out.string_gaps.push((Some(id), e.code));
                }
            }
        }
        let mut distinct = BTreeSet::new();
        for part in catalog.candidates(Kind::Worksheet) {
            let sheet = known.get(&part).copied();
            let mut check = SheetCheck {
                part,
                sheet,
                cells: 0,
                issues: 0,
                first_issue: None,
                failure: None,
            };
            let mut callback_error = None;
            let result = self.read_cells(part, &table, |cell| {
                observe(part, Ok(&cell), &styles, &mut left);
                check.cells += 1;
                let position = cell.position;
                let site = CellSite {
                    part,
                    sheet,
                    position,
                    storage: cell.storage,
                    formula_cache: cell.formula.is_some(),
                    shared_index: cell
                        .shared
                        .and_then(|_| cell.raw.as_deref()?.trim().parse().ok()),
                };
                if cell.inline.as_ref().is_some_and(|v| !v.phonetic.is_empty()) {
                    check.issues += 1;
                    check
                        .first_issue
                        .get_or_insert((position, Code::UnsupportedCell));
                }
                let scalar = cell.scalar(&styles);
                let local;
                let hits = if let (Some(id), Some(i)) = (table.part(), site.shared_index) {
                    if let Some(code) = cell.issue {
                        check.issues += 1;
                        check.first_issue.get_or_insert((position, code));
                    }
                    let Ok(slot) = out
                        .strings
                        .binary_search_by_key(&(id, i), |s| (s.part, s.index))
                    else {
                        return Ok(());
                    };
                    let entry = &mut out.strings[slot];
                    entry.reference(site, &mut left)?;
                    entry.hits.as_slice()
                } else {
                    local = match scalar {
                        Scalar::Blank | Scalar::Error(_) => return Ok(()),
                        Scalar::Uncertain => {
                            check.issues += 1;
                            check.first_issue.get_or_insert((
                                position,
                                cell.issue.unwrap_or(Code::UnsupportedCell),
                            ));
                            return Ok(());
                        }
                        Scalar::Text(s) => index.text(s),
                        other => {
                            let (kind, raw) = ValueKind::decode(other).ok_or(Code::InvalidCell)?;
                            index.whole(kind, raw)
                        }
                    }?;
                    local.as_slice()
                };
                if hits.is_empty() {
                    return Ok(());
                }
                for hit in hits {
                    if distinct.insert(hit.value_id) {
                        charge(&mut left, 64)?;
                    }
                }
                if let Err(code) = emit(site, hits) {
                    callback_error = Some(code);
                    return Err(code);
                }
                out.positions += 1;
                Ok(())
            });
            if let Some(code) = callback_error {
                return Err(err(code));
            }
            if let Err(failure) = result {
                if fatal(failure.code) {
                    return Err(err(failure.code));
                }
                observe(part, Err(failure.code), &styles, &mut left);
                check.failure = Some(failure);
            }
            out.sheets.push(check);
        }
        if out.missing_sheets == 0
            && out
                .sheets
                .iter()
                .all(|s| s.failure.is_none() && s.issues == 0)
        {
            for item in &mut out.strings {
                if table.part() == Some(item.part) && item.state == ReferenceState::Unknown {
                    item.state = ReferenceState::Unused;
                }
            }
        }
        out.distinct = distinct.len();
        Ok(out)
    }
}
