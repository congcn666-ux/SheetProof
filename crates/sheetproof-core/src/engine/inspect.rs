//! 只读结构探测。返回的类型只含有限枚举和数字，不能携带输入名称或值。
use super::{Code, Diagnostic, Role, ScanControl};
use crate::{
    package::{InputPair, Issue, Kind, Package, Target},
    spreadsheet::{CellRange, Confidence, SheetState},
};
use std::{
    io::{Read, Seek},
    path::Path,
};

pub struct FilePreview {
    pub role: Role,
    pub part_count: usize,
    pub orphan_count: usize,
    pub cache_definitions: usize,
    pub cache_records_parts: usize,
    pub external_links: usize,
    pub missing_targets: usize,
    pub unbound_sheets: usize,
    pub flagged_parts: usize,
    pub sheets: Vec<SheetPreview>,
    pub incomplete: bool,
}

pub struct SheetPreview {
    pub order: u32,
    pub part: usize,
    pub state: SheetState,
    pub bounds: Option<CellRange>,
    pub cell_count: u64,
    pub cell_issues: u64,
    pub hidden_rows: u32,
    pub merged_ranges: usize,
    pub candidates: Vec<RowPreview>,
}

pub struct RowPreview {
    pub row: u32,
    pub columns: usize,
    pub confidence: Confidence,
}

pub fn inspect(
    source: &Path,
    published: &Path,
    control: &ScanControl,
) -> Result<[FilePreview; 2], Diagnostic> {
    let mut inputs = InputPair::open(source, published, control)?;
    let a = preview(inputs.reader(Role::Source), source, Role::Source, control)?;
    let b = preview(
        inputs.reader(Role::Published),
        published,
        Role::Published,
        control,
    )?;
    inputs.finish([a, b], control)
}

fn preview(
    reader: impl Read + Seek,
    path: &Path,
    role: Role,
    control: &ScanControl,
) -> Result<FilePreview, Diagnostic> {
    let mut wb = Package::open(reader, path, role, control)?.workbook()?;
    let catalog = wb.catalog()?;
    let map = wb.sheet_map(&catalog)?;
    let strings = wb.string_table(&catalog)?;
    let _styles = wb.styles(&catalog)?;
    let graph = catalog.graph();
    let mut external_links = 0;
    let mut missing_targets = 0;
    for (source, _) in graph.tables() {
        for (_, edge) in graph.edges(source) {
            match edge.target {
                Target::External => external_links += 1,
                Target::Missing => missing_targets += 1,
                _ => {}
            }
        }
    }
    let mut incomplete = missing_targets > 0
        || graph.has_cycle()
        || !map.unbound.is_empty()
        || catalog.items().iter().any(|item| {
            item.issues
                .iter()
                .any(|issue| matches!(issue, Issue::Unreadable(_) | Issue::ConflictingType))
        });
    let mut sheets = Vec::new();
    for sheet in map.sheets {
        let part = sheet.part.ok_or(Diagnostic {
            role,
            code: Code::InvalidSheet,
        })?;
        let probe = wb
            .probe_headers(part, &strings, None)
            .map_err(|e| Diagnostic { role, code: e.code })?;
        let summary = probe.summary;
        incomplete |= summary.cell_issues != 0;
        let candidates = probe
            .candidates
            .into_iter()
            .take(3)
            .map(|c| RowPreview {
                row: c.row,
                columns: c.columns.len(),
                confidence: c.confidence,
            })
            .collect();
        sheets.push(SheetPreview {
            order: sheet.order,
            part,
            state: sheet.state,
            bounds: summary.bounds,
            cell_count: summary.cell_count,
            hidden_rows: summary.layout.hidden_rows,
            merged_ranges: summary.merges.len(),
            cell_issues: summary.cell_issues,
            candidates,
        });
    }
    Ok(FilePreview {
        role,
        part_count: catalog.items().len(),
        orphan_count: catalog
            .items()
            .iter()
            .filter(|item| item.issues.contains(&Issue::Orphan))
            .count(),
        flagged_parts: catalog
            .items()
            .iter()
            .filter(|item| !item.issues.is_empty())
            .count(),
        cache_definitions: catalog.candidates(Kind::CacheDefinition).count(),
        cache_records_parts: catalog.candidates(Kind::CacheRecords).count(),
        external_links,
        missing_targets,
        unbound_sheets: map.unbound.len(),
        sheets,
        incomplete,
    })
}
