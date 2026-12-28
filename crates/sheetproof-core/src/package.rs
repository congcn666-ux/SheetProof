//! 只读输入与包结构。读取错误在这里丢弃外部文本。
use crate::engine::{Diagnostic, Role};
use std::io::Read;

pub fn read_exact(input: &mut impl Read, role: Role, bytes: &mut [u8]) -> Result<(), Diagnostic> {
    input
        .read_exact(bytes)
        .map_err(|error| Diagnostic::read(role, error))
}

#[cfg(windows)]
mod input;
#[cfg(windows)]
pub(crate) use input::{local_path, read_policy};
#[cfg(windows)]
pub use input::{InputPair, SelectedInput};

mod container;
mod part;
pub use container::{check_container, inventory};
pub use part::PartInfo;
mod stream;
pub use stream::Package;
mod workbook;
pub mod xml;
pub use workbook::Workbook;

pub const MAIN_NS: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
pub const OFFICE_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
mod relations;
pub use relations::{Edge, Graph, Source, Target};
mod catalog;
pub use catalog::{Catalog, Issue, Item, Kind};
