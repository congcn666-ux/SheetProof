//! v1 外发摘要。只从封闭枚举、受限编号及计数构造，绝不序列化会话对象或原值索引。
use super::{StatEvidence, StatIssue, StatLocation};
use crate::{
    engine::{Assessment, CheckReport, Code, Diagnostic, Role},
    policy::PolicyError,
    privacy::{PartState, Site},
    spreadsheet::Selection,
    stats::{State, Unit},
};
use serde_json::{json, Value};
use thiserror::Error;

const LIMIT: usize = 50;

#[derive(Debug, Error)]
pub enum SummaryError {
    #[error("RunIdUnavailable")]
    RunId,
    #[error("EncodingFailed")]
    Encoding,
}

pub struct SafeReport {
    json: Value,
    exit: u8,
}

fn area(s: &Selection) -> Value {
    let r = s.data;
    json!({"sheet":s.sheet_order,"header_row":s.header_row,"first_row":r.first_row,"last_row":r.last_row,
        "first_column":r.first_col,"last_column":r.last_col,"columns":s.columns})
}
fn page(total: usize, items: Vec<Value>) -> Value {
    json!({"total":total,"truncated":total>items.len(),"items":items})
}

fn statistic(issue: StatIssue<'_>) -> Value {
    let (location, ordinal) = match issue.location {
        StatLocation::Group { ordinal, .. } => ("group", Some(ordinal)),
        StatLocation::Declared => ("declared", None),
        StatLocation::Internal => ("internal", None),
        StatLocation::GroupSums => ("group_sums", None),
        StatLocation::Rows(Role::Source) => ("source_rows", None),
        StatLocation::Rows(Role::Published) => ("published_rows", None),
    };
    let (metric, kind, count) = match issue.evidence {
        StatEvidence::Group(status) => ("group", json!(status), 1),
        StatEvidence::Rows(problem, rows) => ("row", json!(problem), rows.count),
        StatEvidence::Metric(m) => {
            let metric = match m.unit {
                Unit::Rows => "rows",
                Unit::People => "people",
                Unit::Fen => "amount",
            };
            let kind = match m.state {
                State::Different(_) => "different",
                State::Observation(_) => "observation",
                _ => "unknown",
            };
            (metric, json!(kind), 1)
        }
    };
    json!({"rule":issue.rule,"location":location,"group":ordinal,"metric":metric,"kind":kind,"count":count})
}

fn findings(check: &CheckReport) -> Value {
    let view = check.privacy.local();
    let matches = view.findings(0, LIMIT);
    let privacy=matches.items.into_iter().map(|f|{
        let evidence=f.evidence.into_iter().map(|e|{
            // 只给出有限的工作表坐标，不传递值编号、公式、链接、字段名或缓存内容。
            let cells:Vec<_>=e.samples.iter().filter_map(|s|match s.site{
                Site::Cell(c)=>Some(json!({"sheet":c.sheet.map(|x|x.0),"row":c.position.row,"column":c.position.column})),
                _=>None,
            }).collect();
            json!({"part":e.part,"unit":e.unit,"positions":e.positions,"distinct":e.distinct,
                "lower_bound":e.lower_bound,"cells":cells,"truncated":e.samples_truncated})
        }).collect::<Vec<_>>();
        json!({"rule":f.rule.id(),"field":f.field,"location":f.location,"evidence":evidence})
    }).collect();
    let stats = match &check.statistics {
        Ok(Some(r)) => {
            let issues = r.issues(0, LIMIT);
            page(
                issues.total,
                issues.items.into_iter().map(statistic).collect(),
            )
        }
        _ => page(0, vec![]),
    };
    let gaps = check.privacy.coverage_issues(0, LIMIT);
    let coverage = gaps
        .items
        .into_iter()
        .map(|g| {
            let kind = g.part.and_then(|p| match p.state {
                PartState::Review(k) => Some(k),
                _ => None,
            });
            json!({"rule":g.rule,"part":g.part.map(|p|p.part),"field":g.field,"object":kind})
        })
        .collect();
    json!({"privacy":page(matches.total,privacy),"statistics":stats,"coverage":page(gaps.total,coverage)})
}

fn diagnostic(d: Diagnostic) -> Value {
    json!({"role":d.role,"code":d.code})
}

impl SafeReport {
    fn build(
        a: Assessment,
        exit: u8,
        check: Option<&CheckReport>,
        diagnostics: Vec<Value>,
    ) -> Result<Self, SummaryError> {
        let mut bytes = [0; 16];
        getrandom::fill(&mut bytes).map_err(|_| SummaryError::RunId)?;
        let id = format!("{:032x}", u128::from_be_bytes(bytes));
        let scope = check.map(|c| {
            let fields: Vec<_> = c
                .fields
                .iter()
                .map(|f| json!({"id":f.id,"column":f.column,"semantic":f.semantic}))
                .collect();
            json!({"source":area(&c.source_range),"published":c.published_range.as_ref().map(area),
                "privacy_scope":"all_supported","fields":fields})
        });
        let json = json!({
            "report_version":1,"engine_version":env!("CARGO_PKG_VERSION"),"policy_version":check.map(|_|1),
            "budget_version":check.map(|_|1),"run_id":id,"exit_code":exit,
            "execution":a.execution,"privacy":a.privacy,"statistics":a.statistics,"coverage":a.coverage,
            "decision":a.decision,"reasons":a.reasons,"diagnostics":diagnostics,
            "scope":scope,"findings":check.map(findings)
        });
        Ok(Self { json, exit })
    }
    pub fn from_check(check: &CheckReport) -> Result<Self, SummaryError> {
        let a = check.assessment();
        let exit = a.runtime_exit();
        let diagnostics = check
            .statistics
            .as_ref()
            .err()
            .map(|d| diagnostic(*d))
            .into_iter()
            .collect();
        Self::build(a, exit, Some(check), diagnostics)
    }
    pub fn failed(d: Diagnostic) -> Result<Self, SummaryError> {
        let a = Assessment::failed(d.code);
        let exit = match d.code {
            Code::SameFile
            | Code::SameContent
            | Code::NonLocal
            | Code::NeedsDownload
            | Code::UnsupportedPath
            | Code::UnsupportedExtension
            | Code::CompoundDocument
            | Code::UnknownContainer
            | Code::UnsupportedZip
            | Code::EncryptedEntry
            | Code::UnsupportedCompression
            | Code::WorkbookType
            | Code::StrictWorkbook
            | Code::MacroWorkbook
            | Code::InvalidHeader
            | Code::InvalidSelection
            | Code::InvalidField
            | Code::EmptySelection
            | Code::BindingChanged
            | Code::InvalidMerge => 2,
            _ => a.runtime_exit(),
        };
        Self::build(a, exit, None, vec![diagnostic(d)])
    }
    pub fn policy_error(e: PolicyError) -> Result<Self, SummaryError> {
        let (exit, code) = match e {
            PolicyError::InputChanged => (4, Code::InputChanged),
            PolicyError::Unreadable => (4, Code::ReadFailed),
            _ => (2, Code::InvalidSelection),
        };
        Self::build(
            Assessment::failed(code),
            exit,
            None,
            vec![json!({"role":"policy","code":e})],
        )
    }
    pub fn exit_code(&self) -> u8 {
        self.exit
    }
    pub fn to_json(&self) -> Result<Vec<u8>, SummaryError> {
        serde_json::to_vec(&self.json).map_err(|_| SummaryError::Encoding)
    }
}
