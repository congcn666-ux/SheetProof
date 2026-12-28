//! 工作表流。只对 sheetData/row/c 发出一次坐标，隐藏原因可叠加。
use crate::{
    engine::{Code, Diagnostic},
    package::{
        xml::{Node, Tag},
        Workbook, MAIN_NS,
    },
};
use std::io::{Read, Seek};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellPosition {
    pub row: u32,
    pub column: u16,
    pub row_hidden: bool,
    pub column_hidden: bool,
}

pub enum WorksheetEvent<'a> {
    Row { row: u32, hidden: bool },
    CellStart(CellPosition, Tag),
    Content(Node<'a>),
    CellEnd,
    Merge(Tag),
    Hyperlink(Tag),
}

#[derive(Default)]
pub struct Layout {
    pub hidden_rows: u32,
    hidden_ranges: Vec<(u32, u32)>,
    columns: Vec<(u16, u16)>,
}

impl Layout {
    // 在进入数据区前只做一次排序与区间合并，不按声明宽度展开。
    fn compact(&mut self) {
        self.columns.sort_unstable();
        let mut count = 0;
        for i in 0..self.columns.len() {
            let (lo, hi) = self.columns[i];
            if count > 0 && self.columns[count - 1].1 + 1 >= lo {
                let prev = &mut self.columns[count - 1];
                prev.1 = prev.1.max(hi);
            } else {
                self.columns[count] = (lo, hi);
                count += 1;
            }
        }
        self.columns.truncate(count);
    }
    pub fn hidden_in(&self, start: u32, end: u32) -> u32 {
        self.hidden_ranges
            .iter()
            .map(|&(a, b)| {
                let from = a.max(start);
                let to = b.min(end);
                if from <= to {
                    to - from + 1
                } else {
                    0
                }
            })
            .sum()
    }

    pub fn column_hidden(&self, column: u16) -> bool {
        let i = self.columns.partition_point(|&(_, end)| end < column);
        self.columns
            .get(i)
            .is_some_and(|&(start, _)| start <= column)
    }
}

fn boolean(raw: Option<&str>, default: bool) -> Result<bool, Code> {
    match raw {
        None => Ok(default),
        Some("1" | "true") => Ok(true),
        Some("0" | "false") => Ok(false),
        _ => Err(Code::InvalidSheet),
    }
}

fn row_number(raw: &str) -> Option<u32> {
    if raw.starts_with('0') || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    raw.parse().ok().filter(|v| (1..=1_048_576).contains(v))
}

pub(super) fn coordinate(raw: &str) -> Option<(u32, u16)> {
    let mut column = 0u16;
    let split = raw.bytes().position(|b| !b.is_ascii_alphabetic())?;
    for b in raw[..split].bytes() {
        column = column
            .checked_mul(26)?
            .checked_add(u16::from(b.to_ascii_uppercase() - b'A' + 1))?;
    }
    if !(1..=16384).contains(&column) {
        return None;
    }
    Some((row_number(&raw[split..])?, column))
}

#[derive(Clone, Copy, PartialEq)]
enum Scope {
    Sheet,
    Cols,
    Data,
    Row,
    Cell,
    Merges,
    Hyperlinks,
    Other,
}

impl<R: Read + Seek> Workbook<'_, R> {
    pub fn walk_sheet(
        &mut self,
        part: usize,
        emit: impl FnMut(WorksheetEvent<'_>) -> Result<(), Code>,
    ) -> Result<Layout, Diagnostic> {
        self.walk_traced(part, &mut None, emit)
    }

    pub(super) fn walk_traced(
        &mut self,
        part: usize,
        location: &mut Option<(u32, u16)>,
        mut emit: impl FnMut(WorksheetEvent<'_>) -> Result<(), Code>,
    ) -> Result<Layout, Diagnostic> {
        let mut layout = Layout::default();
        let mut data = false;
        let mut default_hidden = false;
        let mut hidden = false;
        let mut row = 0;
        let mut column = 0;
        let mut stack = Vec::new();
        let mut cell_depth = None;
        let mut left = self.control().budget().index_bytes;
        let bad = Code::InvalidSheet;
        self.xml(part, |node| {
            if let Some(depth) = cell_depth {
                match node {
                    Node::End if stack.len() == depth => {
                        stack.pop();
                        cell_depth = None;
                        emit(WorksheetEvent::CellEnd)?;
                        *location = None;
                        return Ok(());
                    }
                    Node::Start(_) => stack.push(Scope::Other),
                    Node::End => {
                        stack.pop();
                    }
                    _ => {}
                }
                return emit(WorksheetEvent::Content(node));
            }
            match node {
                Node::Start(tag) => {
                    let name = if tag.ns == MAIN_NS {
                        tag.name.as_str()
                    } else {
                        ""
                    };
                    let scope = match (stack.last().copied(), name) {
                        (None, "worksheet") => Scope::Sheet,
                        (None, _) => return Err(bad),
                        (Some(Scope::Sheet), "sheetFormatPr") => {
                            if data {
                                return Err(bad);
                            }
                            default_hidden = boolean(tag.attr("zeroHeight"), false)?;
                            Scope::Other
                        }
                        (Some(Scope::Sheet), "cols") if !data => Scope::Cols,
                        (Some(Scope::Cols), "col") => {
                            let bound = |key| {
                                tag.attr(key)
                                    .and_then(|s| s.parse::<u16>().ok())
                                    .filter(|n| (1..=16384).contains(n))
                                    .ok_or(bad)
                            };
                            let lo = bound("min")?;
                            let hi = bound("max")?;
                            if lo > hi {
                                return Err(bad);
                            }
                            if boolean(tag.attr("hidden"), false)? {
                                left = left.checked_sub(8).ok_or(Code::IndexBudget)?;
                                layout.columns.push((lo, hi));
                            }
                            Scope::Other
                        }
                        (Some(Scope::Sheet), "sheetData") if !data => {
                            data = true;
                            layout.compact();
                            Scope::Data
                        }
                        (Some(Scope::Sheet), "cols" | "sheetData") => return Err(bad),
                        (Some(Scope::Data), "row") => {
                            let next = match tag.attr("r") {
                                Some(r) => row_number(r).ok_or(bad)?,
                                None => row + 1,
                            };
                            if next <= row || next > 1_048_576 {
                                return Err(bad);
                            }
                            row = next;
                            column = 0;
                            hidden = boolean(tag.attr("hidden"), default_hidden)?;
                            if hidden {
                                layout.hidden_rows += 1;
                                match layout.hidden_ranges.last_mut() {
                                    Some((_, end)) if *end + 1 == row => *end = row,
                                    _ => {
                                        left = left.checked_sub(16).ok_or(Code::IndexBudget)?;
                                        layout.hidden_ranges.push((row, row));
                                    }
                                }
                            }
                            emit(WorksheetEvent::Row { row, hidden })?;
                            Scope::Row
                        }
                        (Some(Scope::Row), "c") => {
                            let (r, c) = match tag.attr("r") {
                                Some(s) => coordinate(s).ok_or(bad)?,
                                None => (row, column + 1),
                            };
                            *location = Some((r, c));
                            if r != row || c <= column || c > 16384 {
                                return Err(Code::CoordinateConflict);
                            }
                            column = c;
                            cell_depth = Some(stack.len() + 1);
                            let pos = CellPosition {
                                row,
                                column,
                                row_hidden: hidden,
                                column_hidden: layout.column_hidden(column),
                            };
                            emit(WorksheetEvent::CellStart(pos, tag))?;
                            Scope::Cell
                        }
                        (Some(Scope::Sheet), "hyperlinks") => Scope::Hyperlinks,
                        (Some(Scope::Hyperlinks), "hyperlink") => {
                            emit(WorksheetEvent::Hyperlink(tag))?;
                            Scope::Other
                        }
                        (Some(Scope::Sheet), "mergeCells") => Scope::Merges,
                        (Some(Scope::Merges), "mergeCell") => {
                            emit(WorksheetEvent::Merge(tag))?;
                            Scope::Other
                        }
                        _ => Scope::Other,
                    };
                    stack.push(scope);
                }
                Node::End => {
                    stack.pop();
                }
                _ => {}
            }
            Ok(())
        })?;
        if !data {
            return Err(Diagnostic {
                role: self.role(),
                code: bad,
            });
        }
        Ok(layout)
    }
}
