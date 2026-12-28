//! SheetProof 核心库。
#[cfg(test)]
mod probe;

pub mod detail_diff;
pub mod engine;
pub mod package;
pub mod policy;
pub mod privacy;
pub mod report;
#[cfg(windows)]
pub mod sdk;
pub mod single_file;
pub mod spreadsheet;
pub mod stats;
