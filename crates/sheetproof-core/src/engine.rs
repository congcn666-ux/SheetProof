//! 跨适配器共用的会话控制与受限错误。
use std::{
    io,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use thiserror::Error;

#[derive(Debug, Copy, Clone, Eq, PartialEq, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Source,
    Published,
}

#[derive(Debug, Copy, Clone, Eq, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Code {
    ReadFailed,
    InputChanged,
    SameFile,
    SameContent,
    NonLocal,
    NeedsDownload,
    UnsupportedPath,
    InputTooLarge,
    UnsupportedExtension,
    CompoundDocument,
    UnknownContainer,
    InvalidZip,
    UnsupportedZip,
    EncryptedEntry,
    UnsupportedCompression,
    TooManyEntries,
    DuplicatePart,
    InvalidPartName,
    IndexBudget,
    PartLimit,
    ExpandedLimit,
    WorkLimit,
    UnreadTail,
    XmlDepth,
    EventLimit,
    TextLimit,
    CandidateLimit,
    InvalidXml,
    InvalidContentTypes,
    MissingRoot,
    MissingWorkbook,
    WorkbookType,
    StrictWorkbook,
    MacroWorkbook,
    InvalidRelationship,
    InvalidSheet,
    InvalidHeader,
    InvalidField,
    InvalidSelection,
    EmptySelection,
    BindingChanged,
    CoordinateConflict,
    InvalidCell,
    InvalidMerge,
    UnsupportedCell,
    UnsupportedFormula,
    InvalidStyles,
    MissingStrings,
    InvalidStrings,
    InvalidStringIndex,
    StringOutOfRange,
    DtdForbidden,
    Cancelled,
    Timeout,
}

/// 错误只携带受控字段，不能附带底层错误、文件名或内容。
#[derive(Debug, Copy, Clone, Eq, PartialEq, Error)]
#[error("{role:?}: {code:?}")]
pub struct Diagnostic {
    pub role: Role,
    pub code: Code,
}

impl Diagnostic {
    pub fn read(role: Role, _: io::Error) -> Self {
        Self {
            role,
            code: Code::ReadFailed,
        }
    }
}

/// 首轮上限见设计 11.2。字节统一按二进制单位换算。
#[derive(Clone, Copy, Debug)]
pub struct Budget {
    pub input_bytes: u64,
    pub entries: usize,
    pub part_bytes: u64,
    pub expanded_bytes: u64,
    /// 包含重复读取的每文件累计解压工作量。
    pub work_bytes: u64,
    pub xml_depth: usize,
    pub text_bytes: usize,
    pub match_candidates: usize,
    pub event_bytes: usize,
    pub xml_events: u64,
    pub index_bytes: usize,
    pub timeout: Duration,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            input_bytes: 100 << 20,
            entries: 10_000,
            part_bytes: 512 << 20,
            expanded_bytes: 1 << 30,
            work_bytes: 2 << 30,
            xml_depth: 128,
            text_bytes: 1 << 20,
            match_candidates: 4096,
            event_bytes: 2 << 20,
            xml_events: 32_000_000,
            index_bytes: 384 << 20,
            timeout: Duration::from_secs(120),
        }
    }
}

#[derive(Clone, Default)]
pub struct Cancellation(Arc<AtomicBool>);

impl Cancellation {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// 累计已解压的字节数，包含重复读取。不表示覆盖比例或已通过验证。
#[derive(Clone, Default)]
pub struct ReadMeter(Arc<AtomicU64>);

impl ReadMeter {
    pub fn expanded_bytes(&self) -> u64 {
        self.0.load(Ordering::Relaxed)
    }
}

pub struct ScanControl {
    budget: Budget,
    start: Instant,
    cancellation: Cancellation,
    meter: ReadMeter,
}

impl Default for ScanControl {
    fn default() -> Self {
        Self::new(Budget::default())
    }
}

impl ScanControl {
    pub fn new(budget: Budget) -> Self {
        Self::with_cancellation(budget, Cancellation::default())
    }

    pub(crate) fn with_cancellation(budget: Budget, cancellation: Cancellation) -> Self {
        Self {
            budget,
            start: Instant::now(),
            cancellation,
            meter: ReadMeter::default(),
        }
    }

    pub fn budget(&self) -> &Budget {
        &self.budget
    }

    pub(crate) fn record_read(&self, bytes: usize) {
        self.meter.0.fetch_add(bytes as u64, Ordering::Relaxed);
    }

    pub fn cancellation(&self) -> Cancellation {
        self.cancellation.clone()
    }

    pub fn check(&self, role: Role) -> Result<(), Diagnostic> {
        let code = if self.cancellation.0.load(Ordering::Relaxed) {
            Code::Cancelled
        } else if self.start.elapsed() >= self.budget.timeout {
            Code::Timeout
        } else {
            return Ok(());
        };
        Err(Diagnostic { role, code })
    }
}

#[cfg(windows)]
mod inspect;
#[cfg(windows)]
pub use inspect::{inspect, FilePreview, RowPreview, SheetPreview};
#[cfg(windows)]
mod session;
#[cfg(windows)]
pub use session::{CheckReport, Progress, Session, Stage};
mod assessment;
pub use assessment::{Assessment, Cause, Coverage, Decision, Execution, Privacy, Statistics};
