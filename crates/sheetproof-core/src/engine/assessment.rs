//! 首页优先展示明确发现。自动化优先阻止未完成的核验，保留全部原因。
use super::{Code, Diagnostic};
use crate::{
    privacy::{PartState, PrivacyGap, PrivacyReport, RecordCoverage, TextIssue},
    stats::{GroupStatus, Reading, StatReport, State},
};
use std::collections::BTreeSet;

#[derive(Debug, Copy, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Execution {
    Complete,
    Partial,
    Failed,
    Cancelled,
}
#[derive(Debug, Copy, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Privacy {
    Matched,
    Suspected,
    NoMatch,
    Unknown,
}
#[derive(Debug, Copy, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Statistics {
    Different,
    Equal,
    Incomplete,
    NotRequested,
}
#[derive(Debug, Copy, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Coverage {
    Checked,
    Partial,
    Unsupported,
    ReadFailed,
    NotApplicable,
}
#[derive(Debug, Copy, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Retry,
    Fix,
    Review,
    Clear,
    PrivacyOnly,
}
#[derive(
    Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Cause {
    Cancelled,
    InputChanged,
    Failure,
    Matched,
    Suspected,
    Unsupported,
    FieldGap,
    CacheGap,
    PartGap,
    ReadFailure,
    Difference,
    MetricGap,
    Observation,
}
#[derive(Debug)]
pub struct Assessment {
    pub execution: Execution,
    pub privacy: Privacy,
    pub statistics: Statistics,
    pub coverage: Coverage,
    pub decision: Decision,
    pub reasons: BTreeSet<Cause>,
}
#[cfg(windows)]
impl super::CheckReport {
    pub fn assessment(&self) -> Assessment {
        Assessment::evaluate(
            &self.privacy,
            self.statistics.as_ref().map(Option::as_ref).map_err(|e| *e),
        )
    }
}

fn stats(r: &StatReport, reasons: &mut BTreeSet<Cause>) -> Statistics {
    let mut difference = false;
    let mut gap = !r.expected.audit.problems.is_empty()
        || !r.published.audit.problems.is_empty()
        || r.expected.audit.details == 0
        || r.published.audit.details == 0;
    let mut observation = false;
    let totals = r.totals();
    for g in r.groups() {
        difference |= g.code().is_some();
        gap |= g.status == GroupStatus::Unresolved;
        for metric in [g.count, g.amount] {
            difference |= metric.code().is_some();
            gap |= g.status == GroupStatus::Paired && metric.state == State::Unknown;
            observation |= matches!(metric.state, State::Observation(_));
        }
        // 重复或多余行也可能同时含有无法读取的指标。
        for row in g.published {
            for v in [row.count, row.amount] {
                gap |= matches!(v, Reading::Invalid(_));
                observation |= matches!(v, Reading::Observed(_));
            }
        }
    }
    for metrics in [totals.sums, totals.declared, totals.internal] {
        for metric in [metrics.count, metrics.amount] {
            difference |= metric.code().is_some();
            gap |= metric.state == State::Unknown;
            observation |= matches!(metric.state, State::Observation(_));
        }
    }
    if gap {
        reasons.insert(Cause::MetricGap);
    }
    if observation {
        reasons.insert(Cause::Observation);
    }
    if difference {
        reasons.insert(Cause::Difference);
        Statistics::Different
    } else if gap || observation {
        Statistics::Incomplete
    } else {
        Statistics::Equal
    }
}

fn coverage(p: &PrivacyReport, reasons: &mut BTreeSet<Cause>) -> Coverage {
    let mut read = false;
    let mut unsupported = false;
    let mut partial = false;
    let review = |n: usize| {
        n.checked_sub(1)
            .and_then(|i| p.objects.parts.get(i))
            .is_some_and(|x| matches!(x.state, PartState::Review(_)))
    };
    for part in &p.objects.parts {
        match part.state {
            PartState::Failed(_) => read = true,
            PartState::Review(_) => unsupported = true,
            PartState::Partial | PartState::Pending => partial = true,
            _ => {}
        }
    }
    for c in &p.caches {
        if !matches!(
            c.coverage,
            RecordCoverage::Complete | RecordCoverage::NotSaved
        ) {
            reasons.insert(Cause::CacheGap);
            read |= matches!(c.coverage, RecordCoverage::Unreadable(_));
        }
    }
    for gap in &p.gaps {
        match gap {
            PrivacyGap::SourceField(_) => {
                reasons.insert(Cause::FieldGap);
            }
            PrivacyGap::Read(..) => read = true,
            PrivacyGap::Cache(..) => {
                reasons.insert(Cause::CacheGap);
            }
            PrivacyGap::Package(n) if review(*n) => unsupported = true,
            PrivacyGap::Text(
                _,
                TextIssue::Threaded | TextIssue::Unsupported | TextIssue::DynamicFormula,
            ) => unsupported = true,
            _ => partial = true,
        }
    }
    if unsupported {
        reasons.insert(Cause::Unsupported);
    }
    if partial {
        reasons.insert(Cause::PartGap);
    }
    if read {
        reasons.insert(Cause::ReadFailure);
        Coverage::ReadFailed
    } else if partial || reasons.contains(&Cause::FieldGap) || reasons.contains(&Cause::CacheGap) {
        Coverage::Partial
    } else if unsupported {
        Coverage::Unsupported
    } else {
        Coverage::Checked
    }
}

impl Assessment {
    pub fn failed(code: Code) -> Self {
        let (execution, cause) = match code {
            Code::Cancelled => (Execution::Cancelled, Cause::Cancelled),
            Code::InputChanged => (Execution::Failed, Cause::InputChanged),
            _ => (Execution::Failed, Cause::Failure),
        };
        Self {
            execution,
            privacy: Privacy::Unknown,
            statistics: Statistics::Incomplete,
            coverage: Coverage::NotApplicable,
            decision: Decision::Retry,
            reasons: BTreeSet::from([cause]),
        }
    }

    pub fn evaluate(p: &PrivacyReport, result: Result<Option<&StatReport>, Diagnostic>) -> Self {
        let mut reasons = BTreeSet::new();
        let statistics = match result {
            Ok(None) => Statistics::NotRequested,
            Ok(Some(r)) => stats(r, &mut reasons),
            Err(e) if matches!(e.code, Code::Cancelled | Code::InputChanged) => {
                return Self::failed(e.code)
            }
            Err(_) => {
                reasons.insert(Cause::MetricGap);
                Statistics::Incomplete
            }
        };
        let coverage = coverage(p, &mut reasons);
        let summary = p.summary();
        if summary.review_groups != 0 {
            reasons.insert(Cause::Suspected);
        }
        let privacy = if summary.exact_groups != 0 {
            reasons.insert(Cause::Matched);
            Privacy::Matched
        } else if summary.review_groups != 0 {
            Privacy::Suspected
        } else if matches!(coverage, Coverage::Partial | Coverage::ReadFailed) {
            Privacy::Unknown
        } else {
            Privacy::NoMatch
        };
        let incomplete = coverage != Coverage::Checked
            || reasons.contains(&Cause::MetricGap)
            || reasons.contains(&Cause::Observation);
        let execution = if incomplete {
            Execution::Partial
        } else {
            Execution::Complete
        };
        let decision = if privacy == Privacy::Matched || statistics == Statistics::Different {
            Decision::Fix
        } else if incomplete || privacy == Privacy::Suspected {
            Decision::Review
        } else if statistics == Statistics::NotRequested {
            Decision::PrivacyOnly
        } else {
            Decision::Clear
        };
        Self {
            execution,
            privacy,
            statistics,
            coverage,
            decision,
            reasons,
        }
    }

    pub fn message(&self) -> &'static str {
        match self.decision {
            Decision::Retry => "未完成，请重新检查",
            Decision::Fix if self.execution == Execution::Partial => {
                "建议修改后再发布，仍有内容未核验"
            }
            Decision::Fix => "建议修改后再发布",
            Decision::Review => "需要人工复核",
            Decision::Clear => "所选范围内未发现问题",
            Decision::PrivacyOnly => "所选禁发字段未发现匹配，统计未核对",
        }
    }

    /// 仅适用于运行阶段。参数或预检拒绝由入口映射到 2。
    pub fn runtime_exit(&self) -> u8 {
        if self.execution == Execution::Cancelled {
            return 5;
        }
        if self.execution == Execution::Failed
            || matches!(self.coverage, Coverage::Partial | Coverage::ReadFailed)
            || self.reasons.contains(&Cause::MetricGap)
            || self.reasons.contains(&Cause::Observation)
        {
            return 4;
        }
        match self.decision {
            Decision::Retry => 4,
            Decision::Fix => 1,
            Decision::Review => 3,
            Decision::Clear | Decision::PrivacyOnly => 0,
        }
    }
}
