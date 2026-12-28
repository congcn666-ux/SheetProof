//! 报告兼容读取与明确拒绝边界（X1-02）。
//! 支持当前 v1 安全摘要与旧版 v0 摘要受控读取；未知主版本、缺版本号或矛盾契约一律拒绝。
use crate::engine::{Cause, Coverage, Decision, Execution, Privacy, Statistics};
use serde::Serialize;
use serde_json::{Map, Value};
use std::collections::BTreeSet;
use thiserror::Error;

pub const CURRENT_REPORT_VERSION: u32 = 1;
const MAX_REPORT_BYTES: usize = 1 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportReadError {
    #[error("Unreadable")]
    Unreadable,
    #[error("TooLarge")]
    TooLarge,
    #[error("Malformed")]
    Malformed,
    #[error("MissingVersion")]
    MissingVersion,
    #[error("UnsupportedVersion({0})")]
    UnsupportedVersion(u32),
    #[error("InvalidContract")]
    InvalidContract,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CompatibleReport {
    pub original_version: u32,
    pub migrated: bool,
    pub notes: Vec<String>,
    pub engine_version: String,
    pub policy_version: Option<u32>,
    pub budget_version: Option<u32>,
    pub run_id: String,
    pub exit_code: u8,
    pub execution: Execution,
    pub privacy: Privacy,
    pub statistics: Statistics,
    pub coverage: Coverage,
    pub decision: Decision,
    pub reasons: BTreeSet<Cause>,
}

fn parse_enum<T: serde::de::DeserializeOwned>(
    obj: &Map<String, Value>,
    key: &str,
) -> Result<T, ReportReadError> {
    let val = obj.get(key).ok_or(ReportReadError::InvalidContract)?;
    serde_json::from_value(val.clone()).map_err(|_| ReportReadError::InvalidContract)
}

fn valid_run_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn validate_contract(r: &CompatibleReport) -> Result<(), ReportReadError> {
    if r.exit_code > 5 || r.engine_version.is_empty() || r.engine_version.len() > 32 {
        return Err(ReportReadError::InvalidContract);
    }
    if r.original_version == 1 && !valid_run_id(&r.run_id) {
        return Err(ReportReadError::InvalidContract);
    }
    if r.original_version == 0 && r.run_id.is_empty() {
        return Err(ReportReadError::InvalidContract);
    }
    match r.exit_code {
        0 => {
            if r.execution != Execution::Complete
                || r.privacy != Privacy::NoMatch
                || r.coverage != Coverage::Checked
                || !r.reasons.is_empty()
                || !matches!(
                    (r.decision, r.statistics),
                    (Decision::Clear, Statistics::Equal)
                        | (Decision::PrivacyOnly, Statistics::NotRequested)
                )
            {
                return Err(ReportReadError::InvalidContract);
            }
        }
        1 => {
            if r.decision != Decision::Fix
                || (r.privacy != Privacy::Matched && r.statistics != Statistics::Different)
            {
                return Err(ReportReadError::InvalidContract);
            }
        }
        2 => {
            if r.execution != Execution::Failed {
                return Err(ReportReadError::InvalidContract);
            }
        }
        3 => {
            if r.decision != Decision::Review {
                return Err(ReportReadError::InvalidContract);
            }
        }
        4 => {
            if !matches!(r.execution, Execution::Failed | Execution::Partial) {
                return Err(ReportReadError::InvalidContract);
            }
        }
        5 => {
            if r.execution != Execution::Cancelled {
                return Err(ReportReadError::InvalidContract);
            }
        }
        _ => return Err(ReportReadError::InvalidContract),
    }
    Ok(())
}

fn parse_optional_u32(obj: &Map<String, Value>, key: &str) -> Result<Option<u32>, ReportReadError> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => n
            .as_u64()
            .and_then(|v| u32::try_from(v).ok())
            .map(Some)
            .ok_or(ReportReadError::InvalidContract),
        _ => Err(ReportReadError::InvalidContract),
    }
}

pub fn read_compatible_report(bytes: &[u8]) -> Result<CompatibleReport, ReportReadError> {
    if bytes.len() > MAX_REPORT_BYTES {
        return Err(ReportReadError::TooLarge);
    }
    let root: Value = serde_json::from_slice(bytes).map_err(|_| ReportReadError::Malformed)?;
    let Some(obj) = root.as_object() else {
        return Err(ReportReadError::Malformed);
    };
    let original_version = obj
        .get("report_version")
        .and_then(|v| v.as_u64())
        .and_then(|v| u32::try_from(v).ok())
        .ok_or(ReportReadError::MissingVersion)?;

    let mut notes = Vec::new();
    match original_version {
        1 => {
            const ALLOWED_V1: &[&str] = &[
                "report_version",
                "engine_version",
                "policy_version",
                "budget_version",
                "run_id",
                "exit_code",
                "execution",
                "privacy",
                "statistics",
                "coverage",
                "decision",
                "reasons",
                "diagnostics",
                "scope",
                "findings",
            ];
            if obj.keys().any(|k| !ALLOWED_V1.contains(&k.as_str())) {
                return Err(ReportReadError::InvalidContract);
            }
        }
        0 => {
            const ALLOWED_V0: &[&str] = &[
                "report_version",
                "engine_version",
                "policy_version",
                "budget_version",
                "run_id",
                "exit_code",
                "execution",
                "privacy",
                "statistics",
                "coverage",
                "decision",
                "verdict",
                "reasons",
                "diagnostics",
                "scope",
                "findings",
            ];
            if obj.keys().any(|k| !ALLOWED_V0.contains(&k.as_str())) {
                return Err(ReportReadError::InvalidContract);
            }
            notes.push("已按 v0 兼容格式读取旧版报告，未修改原文件。".into());
        }
        other => return Err(ReportReadError::UnsupportedVersion(other)),
    }

    let engine_version = obj
        .get("engine_version")
        .and_then(Value::as_str)
        .ok_or(ReportReadError::InvalidContract)?
        .to_owned();
    let run_id = obj
        .get("run_id")
        .and_then(Value::as_str)
        .ok_or(ReportReadError::InvalidContract)?
        .to_owned();
    let exit_code = obj
        .get("exit_code")
        .and_then(Value::as_u64)
        .and_then(|v| u8::try_from(v).ok())
        .ok_or(ReportReadError::InvalidContract)?;
    let execution: Execution = parse_enum(obj, "execution")?;
    let privacy: Privacy = parse_enum(obj, "privacy")?;
    let statistics: Statistics = parse_enum(obj, "statistics")?;
    let coverage: Coverage = parse_enum(obj, "coverage")?;
    let decision: Decision = if obj.contains_key("decision") {
        parse_enum(obj, "decision")?
    } else if original_version == 0 && obj.contains_key("verdict") {
        notes.push("旧字段 verdict 已映射为 decision。".into());
        parse_enum(obj, "verdict")?
    } else {
        return Err(ReportReadError::InvalidContract);
    };
    let reasons: BTreeSet<Cause> = match obj.get("reasons") {
        Some(v) => {
            serde_json::from_value(v.clone()).map_err(|_| ReportReadError::InvalidContract)?
        }
        None if original_version == 0 => BTreeSet::new(),
        None => return Err(ReportReadError::InvalidContract),
    };
    let report = CompatibleReport {
        original_version,
        migrated: original_version < CURRENT_REPORT_VERSION,
        notes,
        engine_version,
        policy_version: parse_optional_u32(obj, "policy_version")?,
        budget_version: parse_optional_u32(obj, "budget_version")?,
        run_id,
        exit_code,
        execution,
        privacy,
        statistics,
        coverage,
        decision,
        reasons,
    };
    validate_contract(&report)?;
    Ok(report)
}

#[cfg(windows)]
pub fn read_compatible_report_file(
    path: &std::path::Path,
) -> Result<CompatibleReport, ReportReadError> {
    let bytes = crate::package::read_policy(path, MAX_REPORT_BYTES).map_err(|code| match code {
        crate::engine::Code::InputTooLarge => ReportReadError::TooLarge,
        _ => ReportReadError::Unreadable,
    })?;
    read_compatible_report(&bytes)
}
