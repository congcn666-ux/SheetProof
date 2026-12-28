//! 选区重开按角色、工作表和整行标题位置复核。同名标题不能代替列号。
use super::{CellRange, SheetState};
use crate::{
    engine::{Code, Diagnostic, Role},
    package::{Catalog, Workbook},
};
use std::{
    collections::BTreeMap,
    io::{Read, Seek},
};

#[derive(Clone)]
pub struct Selection {
    pub sheet_order: u32,
    pub header_row: u32,
    pub data: CellRange,
    pub columns: Vec<u16>,
}

pub struct BoundColumn {
    pub column: u16,
    pub title: String,
    pub hidden: bool,
    pub nonempty: u32,
}

pub struct Binding {
    role: Role,
    sheet_id: u32,
    sheet_name: String,
    state: SheetState,
    selection: Selection,
    titles: BTreeMap<u16, String>,
    selected: Vec<BoundColumn>,
    pub hidden_rows: u32,
    pub empty_rows: u32,
    pub(crate) merges: Vec<CellRange>,
}

impl Binding {
    pub(crate) fn header_identity(&self) -> (&str, &BTreeMap<u16, String>) {
        (&self.sheet_name, &self.titles)
    }

    pub fn role(&self) -> Role {
        self.role
    }
    pub fn selected(&self) -> &[BoundColumn] {
        &self.selected
    }
    pub fn selection(&self) -> &Selection {
        &self.selection
    }
    pub(crate) fn matches_header(
        &self,
        name: &str,
        expected: impl ExactSizeIterator<Item = (u16, impl AsRef<str>)>,
    ) -> bool {
        self.sheet_name == name
            && self.titles.len() == expected.len()
            && expected
                .into_iter()
                .all(|(col, title)| self.titles.get(&col).is_some_and(|t| t == title.as_ref()))
    }
    pub fn sheet_id(&self) -> u32 {
        self.sheet_id
    }
    pub fn state(&self) -> SheetState {
        self.state
    }
}

impl<R: Read + Seek> Workbook<'_, R> {
    pub fn bind_range(
        &mut self,
        catalog: &Catalog,
        selection: Selection,
    ) -> Result<Binding, Diagnostic> {
        self.bind_impl(catalog, selection, false)
    }

    /// 统计允许数据区合并，由行读取器逐列降级。表头仍须唯一定位。
    pub fn bind_statistics(
        &mut self,
        catalog: &Catalog,
        selection: Selection,
    ) -> Result<Binding, Diagnostic> {
        self.bind_impl(catalog, selection, true)
    }

    fn bind_impl(
        &mut self,
        catalog: &Catalog,
        selection: Selection,
        statistics: bool,
    ) -> Result<Binding, Diagnostic> {
        let role = self.role();
        let err = |code| Diagnostic { role, code };
        let invalid = err(Code::InvalidSelection);
        let data = selection.data;
        if selection.header_row == 0
            || selection.header_row >= data.first_row
            || data.first_row > data.last_row
            || data.last_row > 1_048_576
            || data.first_col == 0
            || data.first_col > data.last_col
            || data.last_col > 16384
            || selection.columns.is_empty()
        {
            return Err(invalid);
        }
        let cols = data.first_col..=data.last_col;
        let mut counts = BTreeMap::new();
        for &col in &selection.columns {
            if !cols.contains(&col) || counts.insert(col, 0u32).is_some() {
                return Err(invalid);
            }
        }
        let sheets = self.sheet_map(catalog)?;
        let sheet = sheets
            .sheets
            .into_iter()
            .find(|s| s.order == selection.sheet_order)
            .ok_or(invalid)?;
        let part = sheet.part.ok_or(invalid)?;
        let table = self.string_table(catalog)?;
        let mut titles = BTreeMap::new();
        let mut left = self.control().budget().index_bytes;
        let mut nonempty = 0;
        let mut previous = None;
        let summary = self
            .read_cells(part, &table, |cell| {
                let pos = cell.position;
                let value = cell.value().filter(|s| !s.trim().is_empty());
                if pos.row == selection.header_row {
                    if counts.contains_key(&pos.column)
                        && (cell.issue.is_some() || cell.formula.is_some())
                    {
                        return Err(Code::InvalidHeader);
                    }
                    if let Some(s) = value {
                        left = left
                            .checked_sub(128 + 2 * s.len())
                            .ok_or(Code::IndexBudget)?;
                        titles.insert(pos.column, s.to_owned());
                    }
                } else if (data.first_row..=data.last_row).contains(&pos.row)
                    && cols.contains(&pos.column)
                    && (value.is_some() || cell.formula.is_some() || cell.issue.is_some())
                {
                    if previous != Some(pos.row) {
                        nonempty += 1;
                        previous = Some(pos.row);
                    }
                    if let Some(count) = counts.get_mut(&pos.column) {
                        *count += 1;
                    }
                }
                Ok(())
            })
            .map_err(|e| err(e.code))?;
        for area in &summary.merges {
            let header = (area.first_row..=area.last_row).contains(&selection.header_row);
            let body = area.first_row <= data.last_row && area.last_row >= data.first_row;
            if (header || (body && !statistics))
                && area.first_col <= data.last_col
                && area.last_col >= data.first_col
            {
                return Err(err(Code::InvalidMerge));
            }
        }
        if nonempty == 0 {
            return Err(err(Code::EmptySelection));
        }
        let mut selected = Vec::new();
        for &column in &selection.columns {
            let title = titles.get(&column).ok_or(err(Code::InvalidHeader))?.clone();
            selected.push(BoundColumn {
                column,
                title,
                hidden: summary.layout.column_hidden(column),
                nonempty: counts[&column],
            });
        }
        Ok(Binding {
            role,
            sheet_id: sheet.sheet_id,
            sheet_name: sheet.name,
            state: sheet.state,
            selection,
            titles,
            selected,
            hidden_rows: summary.layout.hidden_in(data.first_row, data.last_row),
            merges: if statistics {
                summary.merges
            } else {
                Vec::new()
            },
            empty_rows: data.last_row - data.first_row + 1 - nonempty,
        })
    }

    pub fn rebind(&mut self, catalog: &Catalog, prior: &Binding) -> Result<Binding, Diagnostic> {
        self.rebind_impl(catalog, prior, false)
    }

    pub(crate) fn rebind_statistics(
        &mut self,
        catalog: &Catalog,
        prior: &Binding,
    ) -> Result<Binding, Diagnostic> {
        self.rebind_impl(catalog, prior, true)
    }

    fn rebind_impl(
        &mut self,
        catalog: &Catalog,
        prior: &Binding,
        statistics: bool,
    ) -> Result<Binding, Diagnostic> {
        let changed = Diagnostic {
            role: self.role(),
            code: Code::BindingChanged,
        };
        if prior.role != self.role() {
            return Err(changed);
        }
        let now = self.bind_impl(catalog, prior.selection.clone(), statistics)?;
        if now.sheet_id != prior.sheet_id
            || now.sheet_name != prior.sheet_name
            || now.titles != prior.titles
            || now.state != prior.state
            || now
                .selected
                .iter()
                .zip(&prior.selected)
                .any(|(a, b)| a.hidden != b.hidden)
        {
            return Err(changed);
        }
        Ok(now)
    }
}
