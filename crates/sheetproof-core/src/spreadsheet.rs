//! 表格位置和解码。位置不包含用户输入的名称。
use crate::engine::Role;
use std::num::{NonZeroU16, NonZeroU32};

/// 工作表顺序、行、列均从 1 开始。工作表顺序独立于 sheetId。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellLocation {
    pub role: Role,
    pub sheet: NonZeroU32,
    row: NonZeroU32,
    column: NonZeroU16,
}

impl CellLocation {
    pub fn new(role: Role, sheet: u32, row: u32, column: u16) -> Option<Self> {
        if row > 1_048_576 || column > 16_384 {
            return None;
        }
        Some(Self {
            role,
            sheet: NonZeroU32::new(sheet)?,
            row: NonZeroU32::new(row)?,
            column: NonZeroU16::new(column)?,
        })
    }
    pub fn row(self) -> u32 {
        self.row.get()
    }
    pub fn column(self) -> u16 {
        self.column.get()
    }
}

mod sheets;
pub use sheets::{Sheet, SheetMap, SheetState};
mod layout;
pub use layout::{CellPosition, Layout, WorksheetEvent};
mod strings;
pub use strings::{InlineText, RichText, StringTable, TextError};
mod cells;
pub use cells::{
    CacheState, Cell, CellFailure, CellRange, Formula, FormulaKind, SheetSummary, Storage,
};
mod styles;
pub(crate) use styles::numeric;
pub use styles::{DateSystem, Scalar, Styles};
mod headers;
pub use headers::{column_letter, Confidence, HeaderCandidate, HeaderColumn, HeaderProbe};
mod binding;
pub use binding::{Binding, BoundColumn, Selection};
