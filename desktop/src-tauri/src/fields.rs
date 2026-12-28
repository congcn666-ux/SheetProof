//! 将质量计数与显式请求的原值样例分开。样例不进入规则或任何共享状态。
use crate::files::{read_selected, Files, Keys, Side};
use serde::{Deserialize, Serialize};
use sheetproof_core::{
    engine::{Code, Role, ScanControl},
    package::SelectedInput,
    privacy::{FieldSpec, Semantic},
    spreadsheet::{CellRange, Selection, Storage},
};
use std::sync::Mutex;
use tauri::{State, WebviewWindow};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Area {
    sheet: u32,
    header: u32,
    data: String,
}
impl Area {
    pub(crate) fn selection(&self, columns: Vec<u16>) -> Result<Selection, Code> {
        Ok(Selection {
            sheet_order: self.sheet,
            header_row: self.header,
            data: CellRange::parse(&self.data).ok_or(Code::InvalidSelection)?,
            columns,
        })
    }
}

#[derive(Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Choice {
    pub(crate) column: u16,
    pub(crate) semantic: Semantic,
}

#[derive(Serialize)]
pub struct Quality {
    column: u16,
    blank: u32,
    distinct: u32,
    duplicates: u32,
    precision_risk: u32,
    placeholders: u32,
    unreadable: u32,
    cached: u32,
}

fn review(input: &SelectedInput, area: &Area, fields: &[Choice]) -> Result<Vec<Quality>, Code> {
    if fields.is_empty() || fields.len() > 16384 {
        return Err(Code::InvalidField);
    }
    let selection = area.selection(fields.iter().map(|f| f.column).collect())?;
    let specs: Vec<_> = fields
        .iter()
        .map(|f| FieldSpec::new(f.column, f.semantic))
        .collect();
    input
        .with_workbook(Role::Source, &ScanControl::default(), |book, catalog| {
            let bound = book.bind_range(catalog, selection)?;
            let index = book.source_fields(catalog, &bound, &specs)?;
            Ok(index
                .reviews()
                .iter()
                .map(|r| Quality {
                    column: r.column,
                    blank: r.blank,
                    distinct: r.distinct,
                    duplicates: r.duplicates,
                    precision_risk: r.precision_risk,
                    placeholders: r.placeholders.values().sum(),
                    unreadable: r.errors + r.unreadable,
                    cached: r.cached,
                })
                .collect())
        })
        .map_err(|e| e.code)
}

fn bounded(value: &str) -> String {
    let mut chars = value.chars();
    let mut text: String = chars.by_ref().take(40).collect();
    if chars.next().is_some() {
        text.push('…');
    }
    text
}

fn examples(input: &SelectedInput, area: &Area, column: u16) -> Result<Vec<String>, Code> {
    let selection = area.selection(vec![column])?;
    let data = selection.data;
    input
        .with_workbook(Role::Source, &ScanControl::default(), |book, catalog| {
            book.bind_range(catalog, selection)?;
            let error = |code| sheetproof_core::engine::Diagnostic {
                role: Role::Source,
                code,
            };
            let part = book
                .sheet_map(catalog)?
                .sheets
                .into_iter()
                .find(|s| s.order == area.sheet)
                .and_then(|s| s.part)
                .ok_or(error(Code::InvalidSheet))?;
            let strings = book.string_table(catalog)?;
            let mut result = Vec::new();
            book.read_cells(part, &strings, |cell| {
                if result.len() < 3
                    && cell.position.column == column
                    && (data.first_row..=data.last_row).contains(&cell.position.row)
                    && cell.formula.is_none()
                    && cell.issue.is_none()
                    && cell.storage != Storage::Error
                {
                    if let Some(raw) = cell.value().filter(|x| !x.trim().is_empty()) {
                        result.push(bounded(raw));
                    }
                }
                Ok(())
            })
            .map_err(|e| error(e.code))?;
            Ok(result)
        })
        .map_err(|e| e.code)
}

#[tauri::command]
pub async fn review_fields(
    window: WebviewWindow,
    state: State<'_, Mutex<Files>>,
    keys: Keys,
    area: Area,
    fields: Vec<Choice>,
) -> Result<Vec<Quality>, Code> {
    read_selected(&state, window.label(), keys, Side::Source, move |input| {
        review(input, &area, &fields)
    })
    .await
}

#[tauri::command]
pub async fn field_examples(
    window: WebviewWindow,
    state: State<'_, Mutex<Files>>,
    keys: Keys,
    area: Area,
    column: u16,
) -> Result<Vec<String>, Code> {
    read_selected(&state, window.label(), keys, Side::Source, move |input| {
        examples(input, &area, column)
    })
    .await
}

#[cfg(test)]
#[path = "fields_tests.rs"]
mod tests;
