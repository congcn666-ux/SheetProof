//! 表头候选只传行号和结构。明确指定表头后才能查看标题，选区必须经核心重新绑定。
use crate::files::{Files, Keys, Side};
use serde::{Deserialize, Serialize};
use sheetproof_core::{
    engine::{Code, Diagnostic, Role, ScanControl},
    package::SelectedInput,
    spreadsheet::{CellRange, Confidence, Selection, SheetState},
};
use std::sync::Mutex;
use tauri::{State, WebviewWindow};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Query {
    sheet: Option<u32>,
    header: Option<u32>,
    data: Option<String>,
}

#[derive(Serialize)]
struct Sheet {
    order: u32,
    name: String,
    state: SheetState,
    available: bool,
}

#[derive(Serialize)]
struct Candidate {
    row: u32,
    columns: usize,
    likely: bool,
    hidden: bool,
    merged: bool,
}

#[derive(Serialize)]
struct Column {
    index: u16,
    letter: String,
    title: String,
    hidden: bool,
    duplicate: bool,
    empty: Option<u32>,
}

#[derive(Default, Serialize)]
pub struct Preview {
    sheets: Vec<Sheet>,
    candidates: Vec<Candidate>,
    columns: Vec<Column>,
    suggested: Option<String>,
    hidden_rows: u32,
    empty_rows: u32,
}

fn inspect(input: &SelectedInput, role: Role, request: Query) -> Result<Preview, Code> {
    let err = |code| Diagnostic { role, code };
    if (request.sheet.is_none() && request.header.is_some())
        || (request.header.is_none() && request.data.is_some())
    {
        return Err(Code::InvalidSelection);
    }
    let range = request
        .data
        .map(|s| CellRange::parse(&s).ok_or(Code::InvalidSelection))
        .transpose()?;
    input
        .with_workbook(role, &ScanControl::default(), |wb, catalog| {
            let mut out = Preview::default();
            let map = wb.sheet_map(catalog)?;
            let Some(order) = request.sheet else {
                out.sheets = map
                    .sheets
                    .into_iter()
                    .map(|s| Sheet {
                        order: s.order,
                        name: s.name,
                        state: s.state,
                        available: s.part.is_some(),
                    })
                    .collect();
                return Ok(out);
            };
            let part = map
                .sheets
                .iter()
                .find(|s| s.order == order)
                .and_then(|s| s.part)
                .ok_or(err(Code::InvalidSheet))?;
            let probe = {
                let strings = wb.string_table(catalog)?;
                wb.probe_headers(part, &strings, request.header)
                    .map_err(|e| err(e.code))?
            };
            let Some(header_row) = request.header else {
                out.candidates = probe
                    .candidates
                    .into_iter()
                    .take(3)
                    .map(|h| Candidate {
                        row: h.row,
                        columns: h.columns.len(),
                        likely: h.confidence == Confidence::Likely,
                        hidden: h.row_hidden,
                        merged: h.merged,
                    })
                    .collect();
                return Ok(out);
            };
            let header = probe
                .candidates
                .into_iter()
                .next()
                .ok_or(err(Code::InvalidHeader))?;
            if let Some(bounds) = probe.summary.bounds.filter(|b| b.last_row > header_row) {
                let first = header.columns.first().ok_or(err(Code::InvalidHeader))?;
                let last = header.columns.last().ok_or(err(Code::InvalidHeader))?;
                out.suggested = Some(format!(
                    "{}{}:{}{}",
                    first.letter,
                    header_row + 1,
                    last.letter,
                    bounds.last_row
                ));
            }
            out.columns = header
                .columns
                .into_iter()
                .filter(|c| range.is_none_or(|r| (r.first_col..=r.last_col).contains(&c.index)))
                .map(|c| Column {
                    index: c.index,
                    letter: c.letter,
                    title: c.title.unwrap_or_default(),
                    hidden: c.hidden,
                    duplicate: c.duplicate,
                    empty: None,
                })
                .collect();
            if let Some(data) = range {
                let selection = Selection {
                    sheet_order: order,
                    header_row,
                    data,
                    columns: out.columns.iter().map(|c| c.index).collect(),
                };
                let binding = match role {
                    Role::Source => wb.bind_range(catalog, selection)?,
                    Role::Published => wb.bind_statistics(catalog, selection)?,
                };
                let rows = data.last_row - data.first_row + 1;
                out.hidden_rows = binding.hidden_rows;
                out.empty_rows = binding.empty_rows;
                for (column, bound) in out.columns.iter_mut().zip(binding.selected()) {
                    column.empty = Some(rows - bound.nonempty);
                }
            }
            Ok(out)
        })
        .map_err(|e| e.code)
}

#[tauri::command]
pub async fn inspect_area(
    window: WebviewWindow,
    state: State<'_, Mutex<Files>>,
    keys: Keys,
    side: Side,
    query: Query,
) -> Result<Preview, Code> {
    let role = match side {
        Side::Source => Role::Source,
        Side::Published => Role::Published,
    };
    crate::files::read_selected(&state, window.label(), keys, side, move |input| {
        inspect(input, role, query)
    })
    .await
}

#[cfg(test)]
#[path = "area_tests.rs"]
mod tests;
