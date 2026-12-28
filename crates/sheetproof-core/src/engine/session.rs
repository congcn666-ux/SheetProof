//! 一次性会话。只向调用方同步发送阶段变化，事件中没有路径或单元格内容。
use super::{Cancellation, Code, Diagnostic, ReadMeter, Role, ScanControl};
use crate::{
    package::{InputPair, Package, SelectedInput},
    policy::Policy,
    privacy::{FieldReview, PrivacyReport},
    stats::{Plan, StatReport},
};
use std::{
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

static NEXT: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Preflight,
    Source,
    Privacy,
    Statistics,
    Recheck,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Progress {
    pub id: u64,
    pub stage: Stage,
}

/// 本机结果保留统计组名，不持有原始禁发值、句柄或任务取消令牌。
pub struct CheckReport {
    pub id: u64,
    pub labels: crate::report::LocalLabels,
    pub(crate) source_range: crate::spreadsheet::Selection,
    pub(crate) published_range: Option<crate::spreadsheet::Selection>,
    pub fields: Vec<FieldReview>,
    pub privacy: PrivacyReport,
    /// None 只表示未请求。读取失败仍保留已核实的隐私发现。
    pub statistics: Result<Option<StatReport>, Diagnostic>,
}
pub struct Session<'p> {
    id: u64,
    policy: &'p Policy,
    cancel: Cancellation,
    meter: ReadMeter,
}
impl<'p> Session<'p> {
    pub fn new(policy: &'p Policy) -> Self {
        Self::with_controls(policy, Cancellation::default(), ReadMeter::default())
    }
    pub fn with_controls(policy: &'p Policy, cancel: Cancellation, meter: ReadMeter) -> Self {
        Self {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            policy,
            cancel,
            meter,
        }
    }
    pub fn id(&self) -> u64 {
        self.id
    }
    pub fn cancellation(&self) -> Cancellation {
        self.cancel.clone()
    }
    pub fn read_meter(&self) -> ReadMeter {
        self.meter.clone()
    }
    pub fn run_selected(
        self,
        source: &SelectedInput,
        published: &SelectedInput,
        progress: impl FnMut(Progress),
    ) -> Result<CheckReport, Diagnostic> {
        self.run_with(
            source.path(),
            published.path(),
            progress,
            |_, _, control| InputPair::from_selected(source, published, control),
        )
    }
    pub fn run(
        self,
        source: &Path,
        published: &Path,
        progress: impl FnMut(Progress),
    ) -> Result<CheckReport, Diagnostic> {
        self.run_with(source, published, progress, InputPair::open)
    }
    fn run_with(
        self,
        source: &Path,
        published: &Path,
        mut progress: impl FnMut(Progress),
        open: impl FnOnce(&Path, &Path, &ScanControl) -> Result<InputPair, Diagnostic>,
    ) -> Result<CheckReport, Diagnostic> {
        let policy = self.policy;
        let mut ctl = ScanControl::new(policy.budget());
        ctl.cancellation = self.cancel;
        ctl.meter = self.meter;
        let mut stage = |stage, role| {
            ctl.check(role)?;
            progress(Progress { id: self.id, stage });
            ctl.check(role)
        };
        stage(Stage::Preflight, Role::Source)?;
        let mut inputs = open(source, published, &ctl)?;
        let report = {
            let (a, b) = inputs.readers();
            let mut src = Package::open(a, source, Role::Source, &ctl)?.workbook()?;
            let mut dst = Package::open(b, published, Role::Published, &ctl)?.workbook()?;
            let sc = src.catalog()?;
            let pc = dst.catalog()?;
            let invalid = |role| Diagnostic {
                role,
                code: Code::InvalidSelection,
            };
            let s = policy.bind(&mut src, &sc)?.ok_or(invalid(Role::Source))?;
            let p = policy.bind(&mut dst, &pc)?;
            let plan = policy
                .plan(&s, p.as_ref())
                .map_err(|_| invalid(Role::Published))?;
            let labels =
                crate::report::LocalLabels::build(dst.sheet_map(&pc)?, policy, plan.summary());
            stage(Stage::Source, Role::Source)?;
            let specs = policy.fields();
            let (expected, fields) = match &plan {
                Plan::NotRequested => (None, src.source_fields(&sc, &s, &specs)?),
                Plan::Requested(m) => {
                    let (expected, fields) = plan.expected_with_fields(&mut src, &sc, &specs)?;
                    (Some((expected, m.rules)), fields)
                }
            };
            drop(src);
            drop(sc);
            stage(Stage::Privacy, Role::Published)?;
            let (privacy, published) = plan.scan_published(&mut dst, &pc, &fields)?;
            let fields = fields.into_reviews();
            let statistics = if let Some((expected, rules)) = expected {
                stage(Stage::Statistics, Role::Published)?;
                match published {
                    Ok(Some(published)) => Ok(Some(StatReport {
                        expected,
                        published,
                        rules,
                    })),
                    Ok(None) => return Err(invalid(Role::Published)),
                    Err(e) if matches!(e.code, Code::Cancelled | Code::InputChanged) => {
                        return Err(e)
                    }
                    Err(e) => Err(e),
                }
            } else {
                Ok(None)
            };
            CheckReport {
                id: self.id,
                labels,
                source_range: s.selection().clone(),
                published_range: p.map(|b| b.selection().clone()),
                fields,
                privacy,
                statistics,
            }
        };
        stage(Stage::Recheck, Role::Published)?;
        inputs.finish(report, &ctl)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs::{self, File},
        os::windows::fs::OpenOptionsExt,
    };
    #[test]
    fn identical_replacement_discards_session_and_releases_both_handles() {
        let tmp = tempfile::tempdir_in(".").unwrap();
        let a = tmp.path().join("source.xlsx");
        let b = tmp.path().join("output.xlsx");
        let old = tmp.path().join("old.xlsx");
        let data = include_bytes!("../../../../fixtures/synthetic/m3-05-exact.xlsx");
        fs::write(
            &a,
            include_bytes!("../../../../fixtures/synthetic/m0-02-source.xlsx"),
        )
        .unwrap();
        fs::write(&b, data).unwrap();
        let policy =
            Policy::parse(include_bytes!("../../../../fixtures/policies/t01.json")).unwrap();
        let failure = Session::new(&policy)
            .run_with(
                &a,
                &b,
                |event| {
                    if event.stage == Stage::Recheck {
                        fs::rename(&b, &old).unwrap();
                        fs::write(&b, data).unwrap();
                    }
                },
                |a, b, c| {
                    let mut pair = InputPair::open(a, b, c)?;
                    pair.allow_test_replacement();
                    Ok(pair)
                },
            )
            .err()
            .unwrap();
        assert_eq!(
            failure,
            Diagnostic {
                role: Role::Published,
                code: Code::InputChanged
            }
        );
        for path in [&a, &b, &old] {
            File::options().read(true).share_mode(0).open(path).unwrap();
        }
    }
}
