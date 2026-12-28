//! 稳定 Rust SDK 门面（X1-03）。
//! 公开探测、验证、扫描、进度、取消与安全摘要类型，保留独立错误类型，不依赖 GUI/Tauri。
use crate::{
    engine::{
        inspect, Budget, Cancellation, CheckReport, Code, Coverage, Decision, Diagnostic,
        Execution, FilePreview, Privacy, ReadMeter, ScanControl, Session, Stage, Statistics,
    },
    policy::{migrate_policy_file, MigratedPolicy, MigrationError, Policy, PolicyError},
    report::{ExportError, SafeReport, SummaryError},
};
use std::{
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
use thiserror::Error;

/// SDK 独立错误类型，映射规则与 CLI 退出码完全一致，不透传底层路径或单元格原值。
#[derive(Debug, Error)]
pub enum SdkError {
    #[error("Policy error: {0}")]
    Policy(#[from] PolicyError),
    #[error("Migration error: {0}")]
    Migration(#[from] MigrationError),
    #[error("Diagnostic error: {0}")]
    Diagnostic(Diagnostic),
    #[error("Cancelled")]
    Cancelled,
    #[error("Summary error: {0}")]
    Summary(#[from] SummaryError),
    #[error("Export error: {0}")]
    Export(#[from] ExportError),
}

impl From<Diagnostic> for SdkError {
    fn from(d: Diagnostic) -> Self {
        if d.code == Code::Cancelled {
            Self::Cancelled
        } else {
            Self::Diagnostic(d)
        }
    }
}

impl SdkError {
    /// 与 CLI（`sheetproof check` / `inspect` / `validate-policy`）保持一致的受控退出码。
    pub fn exit_code(&self) -> u8 {
        match self {
            Self::Cancelled => 5,
            Self::Policy(PolicyError::Unreadable | PolicyError::InputChanged) => 4,
            Self::Policy(_) => 2,
            Self::Migration(MigrationError::Unreadable) => 4,
            Self::Migration(_) => 2,
            Self::Diagnostic(d) => SafeReport::failed(*d).map(|r| r.exit_code()).unwrap_or(4),
            Self::Summary(_) | Self::Export(_) => 4,
        }
    }
}

/// 可跨线程共享的取消令牌。
#[derive(Clone, Default)]
pub struct CancellationHandle {
    inner: Cancellation,
    flag: Arc<AtomicBool>,
}

impl CancellationHandle {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.flag.store(true, Ordering::SeqCst);
        self.inner.cancel();
    }

    pub fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::SeqCst)
    }
}

/// 扫描阶段进度事件（不含路径或原值）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScanProgress {
    pub session_id: u64,
    pub stage: Stage,
    pub expanded_bytes: u64,
}

/// 双文件只读结构探测结果。
pub struct Inspection {
    pub source: FilePreview,
    pub published: FilePreview,
    pub incomplete: bool,
}

/// 完整核验结果，同时提供受控外发摘要与本机详细查询视图。
pub struct CheckOutcome {
    pub exit_code: u8,
    pub execution: Execution,
    pub privacy: Privacy,
    pub statistics: Statistics,
    pub coverage: Coverage,
    pub decision: Decision,
    pub summary: SafeReport,
    pub report: CheckReport,
}

impl CheckOutcome {
    pub fn summary_json(&self) -> Result<Vec<u8>, SdkError> {
        Ok(self.summary.to_json()?)
    }

    pub fn write_summary_new(
        &self,
        target: &Path,
        source: &Path,
        published: &Path,
    ) -> Result<(), SdkError> {
        Ok(self.summary.write_new(target, &[source, published])?)
    }
}

/// 面向外部程序调用的稳定只读客户端入口。
#[derive(Clone, Copy, Debug, Default)]
pub struct Client {
    budget: Budget,
}

impl Client {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_budget(budget: Budget) -> Self {
        Self { budget }
    }

    pub fn budget(&self) -> Budget {
        self.budget
    }

    pub fn inspect(
        &self,
        source: &Path,
        published: &Path,
        cancel: &CancellationHandle,
    ) -> Result<Inspection, SdkError> {
        if cancel.is_cancelled() {
            return Err(SdkError::Cancelled);
        }
        let control = ScanControl::with_cancellation(self.budget, cancel.inner.clone());
        let files = inspect(source, published, &control)?;
        let [src, dst] = files;
        let incomplete = src.incomplete || dst.incomplete;
        Ok(Inspection {
            source: src,
            published: dst,
            incomplete,
        })
    }

    pub fn load_policy(&self, path: &Path) -> Result<Policy, SdkError> {
        Ok(Policy::open(path)?)
    }

    pub fn migrate_policy(&self, path: &Path) -> Result<MigratedPolicy, SdkError> {
        Ok(migrate_policy_file(path)?)
    }

    pub fn validate_policy(
        &self,
        source: &Path,
        published: &Path,
        policy: &Policy,
    ) -> Result<(), SdkError> {
        policy.validate_files(source, published)?;
        Ok(())
    }

    pub fn check(
        &self,
        source: &Path,
        published: &Path,
        policy: &Policy,
        cancel: &CancellationHandle,
        mut on_progress: impl FnMut(ScanProgress),
    ) -> Result<CheckOutcome, SdkError> {
        if cancel.is_cancelled() {
            return Err(SdkError::Cancelled);
        }
        let meter = ReadMeter::default();
        let session = Session::with_controls(policy, cancel.inner.clone(), meter.clone());
        let report = session.run(source, published, |event| {
            on_progress(ScanProgress {
                session_id: event.id,
                stage: event.stage,
                expanded_bytes: meter.expanded_bytes(),
            });
        })?;
        let assessment = report.assessment();
        let summary = SafeReport::from_check(&report)?;
        Ok(CheckOutcome {
            exit_code: summary.exit_code(),
            execution: assessment.execution,
            privacy: assessment.privacy,
            statistics: assessment.statistics,
            coverage: assessment.coverage,
            decision: assessment.decision,
            summary,
            report,
        })
    }

    pub fn check_with_policy_file(
        &self,
        source: &Path,
        published: &Path,
        policy_path: &Path,
        cancel: &CancellationHandle,
        on_progress: impl FnMut(ScanProgress),
    ) -> Result<CheckOutcome, SdkError> {
        let policy = self.load_policy(policy_path)?;
        let outcome = self.check(source, published, &policy, cancel, on_progress)?;
        policy.recheck(policy_path)?;
        Ok(outcome)
    }
}
