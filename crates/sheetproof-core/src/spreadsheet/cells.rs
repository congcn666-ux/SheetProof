//! 仅枚举物理单元格，缺格不发事件。调用者应在整张表成功读完后再使用累积结果。
use super::{
    layout::coordinate, CellPosition, InlineText, Layout, RichText, StringTable, WorksheetEvent,
};
use crate::{
    engine::{Code, Role},
    package::{
        xml::{append_text, Node, Tag},
        Workbook, MAIN_NS,
    },
};
use std::io::{Read, Seek};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellFailure {
    pub role: Role,
    pub part: usize,
    pub coordinate: Option<(u32, u16)>,
    pub code: Code,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellRange {
    pub first_row: u32,
    pub first_col: u16,
    pub last_row: u32,
    pub last_col: u16,
}

impl CellRange {
    pub fn parse(raw: &str) -> Option<Self> {
        let (from, to) = raw.split_once(':').unwrap_or((raw, raw));
        let (first_row, first_col) = coordinate(from)?;
        let (last_row, last_col) = coordinate(to)?;
        (first_row <= last_row && first_col <= last_col).then_some(Self {
            first_row,
            first_col,
            last_row,
            last_col,
        })
    }

    fn include(&mut self, p: CellPosition) {
        self.first_row = self.first_row.min(p.row);
        self.last_row = self.last_row.max(p.row);
        self.first_col = self.first_col.min(p.column);
        self.last_col = self.last_col.max(p.column);
    }
}

#[derive(Default)]
pub struct SheetSummary {
    pub bounds: Option<CellRange>,
    pub cell_count: u64,
    pub merges: Vec<CellRange>,
    pub layout: Layout,
    pub cell_issues: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Storage {
    Number,
    Inline,
    Shared,
    Text,
    Boolean,
    Date,
    Error,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormulaKind {
    Normal,
    Shared,
    Array,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CacheState {
    Missing,
    Empty,
    Error,
    Value,
}

pub struct Formula {
    pub kind: FormulaKind,
    pub text: String,
}

pub struct Cell<'a> {
    pub style: Option<u32>,
    pub formula: Option<Formula>,
    pub part: usize,
    pub position: CellPosition,
    pub storage: Storage,
    /// v 中的词法值，包含未展开的共享字符串索引。
    pub raw: Option<String>,
    pub inline: Option<RichText>,
    pub shared: Option<&'a RichText>,
    pub issue: Option<Code>,
}

impl Cell<'_> {
    pub fn cache_state(&self) -> Option<CacheState> {
        self.formula.as_ref()?;
        Some(match self.raw.as_deref() {
            None => CacheState::Missing,
            Some("") => CacheState::Empty,
            Some(_) if self.storage == Storage::Error => CacheState::Error,
            Some(_) => CacheState::Value,
        })
    }

    pub fn boolean(&self) -> Option<bool> {
        if self.storage != Storage::Boolean {
            return None;
        }
        match self.raw.as_deref()?.trim() {
            "1" | "true" => Some(true),
            "0" | "false" => Some(false),
            _ => None,
        }
    }

    pub fn value(&self) -> Option<&str> {
        match self.storage {
            Storage::Shared => self.shared.map(|s| s.text.as_str()),
            Storage::Inline => self.inline.as_ref().map(|s| s.text.as_str()),
            Storage::Unknown => None,
            _ => self.raw.as_deref(),
        }
    }
}

#[derive(Clone, Copy)]
enum Field {
    Formula,
    Value,
    Inline,
    Other,
}

struct Builder {
    style: Option<u32>,
    formula: Option<Formula>,
    position: CellPosition,
    storage: Storage,
    field: Field,
    depth: usize,
    raw: Option<String>,
    inline: Option<InlineText>,
    issue: Option<Code>,
}

impl Builder {
    fn new(position: CellPosition, tag: Tag) -> Result<Self, Code> {
        let storage = match tag.attr("t").unwrap_or("n") {
            "n" => Storage::Number,
            "inlineStr" => Storage::Inline,
            "s" => Storage::Shared,
            "str" => Storage::Text,
            "b" => Storage::Boolean,
            "d" => Storage::Date,
            "e" => Storage::Error,
            _ => Storage::Unknown,
        };
        Ok(Self {
            style: tag
                .attr("s")
                .map(str::parse)
                .transpose()
                .map_err(|_| Code::InvalidCell)?,
            formula: None,
            position,
            storage,
            field: Field::Other,
            depth: 0,
            raw: None,
            inline: None,
            issue: (storage == Storage::Unknown).then_some(Code::UnsupportedCell),
        })
    }

    fn content(&mut self, node: Node<'_>, limit: usize) -> Result<(), Code> {
        let end = matches!(node, Node::End);
        if let Node::Start(ref tag) = node {
            if self.depth == 0 {
                let name = if tag.ns == MAIN_NS {
                    tag.name.as_str()
                } else {
                    ""
                };
                self.field = match name {
                    "f" if self.formula.is_none() && self.storage != Storage::Inline => {
                        let kind = match tag.attr("t").unwrap_or("normal") {
                            "normal" => FormulaKind::Normal,
                            "shared" => FormulaKind::Shared,
                            "array" => FormulaKind::Array,
                            _ => FormulaKind::Other,
                        };
                        if kind != FormulaKind::Normal {
                            self.issue = Some(Code::UnsupportedFormula);
                        }
                        self.formula = Some(Formula {
                            kind,
                            text: String::new(),
                        });
                        Field::Formula
                    }
                    "v" if self.raw.is_none() && self.storage != Storage::Inline => {
                        self.raw = Some(String::new());
                        Field::Value
                    }
                    "is" if self.inline.is_none() && self.storage == Storage::Inline => {
                        self.inline = Some(InlineText::new(limit));
                        Field::Inline
                    }
                    "f" | "v" | "is" => return Err(Code::InvalidCell),
                    _ => {
                        self.issue = Some(Code::UnsupportedCell);
                        Field::Other
                    }
                }
            } else if matches!(self.field, Field::Value | Field::Formula) {
                return Err(Code::InvalidCell);
            }
            self.depth += 1;
        }
        if self.depth == 0 {
            return match node {
                Node::Text(s) if s.trim().is_empty() => Ok(()),
                _ => Err(Code::InvalidCell),
            };
        }
        match self.field {
            Field::Inline => self.inline.as_mut().ok_or(Code::InvalidCell)?.push(node)?,
            Field::Formula => {
                if let Node::Text(s) = node {
                    append_text(
                        &mut self.formula.as_mut().ok_or(Code::InvalidCell)?.text,
                        s,
                        limit,
                    )?;
                }
            }
            Field::Value => {
                if let Node::Text(s) = node {
                    append_text(self.raw.as_mut().ok_or(Code::InvalidCell)?, s, limit)?;
                }
            }
            Field::Other => {}
        }
        if end {
            self.depth -= 1;
        }
        Ok(())
    }

    fn finish(self, part: usize, table: &StringTable) -> Result<Cell<'_>, Code> {
        let mut issue = self.issue;
        let inline = self.inline.map(InlineText::finish).transpose()?;
        if inline.as_ref().is_some_and(|v| v.has_extension) {
            issue = Some(Code::UnsupportedCell);
        }
        let mut shared = None;
        if self.storage == Storage::Shared {
            match table.resolve(self.raw.as_deref().unwrap_or(""), part, self.position) {
                Ok(value) => {
                    shared = Some(value);
                    if value.has_extension {
                        issue = Some(Code::UnsupportedCell);
                    }
                }
                Err(e) => issue = Some(e.code),
            }
        }
        let mut cell = Cell {
            style: self.style,
            formula: self.formula,
            part,
            position: self.position,
            storage: self.storage,
            raw: self.raw,
            inline,
            shared,
            issue,
        };
        if cell.storage == Storage::Boolean && cell.raw.is_some() && cell.boolean().is_none() {
            cell.issue = Some(Code::InvalidCell);
        }
        Ok(cell)
    }
}

impl<R: Read + Seek> Workbook<'_, R> {
    pub fn read_cells<'t>(
        &mut self,
        part: usize,
        table: &'t StringTable,
        mut visit: impl FnMut(Cell<'t>) -> Result<(), Code>,
    ) -> Result<SheetSummary, CellFailure> {
        let mut summary = SheetSummary::default();
        let mut current = None;
        let mut coordinate = None;
        let limit = self.control().budget().text_bytes;
        let mut remaining = self.control().budget().index_bytes;
        summary.layout = self
            .walk_traced(part, &mut coordinate, |event| {
                match event {
                    WorksheetEvent::CellStart(p, tag) => {
                        current = Some(Builder::new(p, tag)?);
                    }
                    WorksheetEvent::Content(node) => current
                        .as_mut()
                        .ok_or(Code::InvalidCell)?
                        .content(node, limit)?,
                    WorksheetEvent::CellEnd => {
                        let cell = current
                            .take()
                            .ok_or(Code::InvalidCell)?
                            .finish(part, table)?;
                        let p = cell.position;
                        summary
                            .bounds
                            .get_or_insert(CellRange {
                                first_row: p.row,
                                last_row: p.row,
                                first_col: p.column,
                                last_col: p.column,
                            })
                            .include(p);
                        summary.cell_count += 1;
                        summary.cell_issues += u64::from(cell.issue.is_some());
                        visit(cell)?;
                    }
                    WorksheetEvent::Merge(tag) => {
                        let range = tag
                            .attr("ref")
                            .and_then(CellRange::parse)
                            .ok_or(Code::InvalidMerge)?;
                        remaining = remaining
                            .checked_sub(2 * std::mem::size_of::<CellRange>())
                            .ok_or(Code::IndexBudget)?;
                        summary.merges.push(range);
                    }
                    WorksheetEvent::Row { .. } | WorksheetEvent::Hyperlink(_) => {}
                }
                Ok(())
            })
            .map_err(|e| CellFailure {
                role: e.role,
                part,
                coordinate,
                code: e.code,
            })?;
        Ok(summary)
    }
}
