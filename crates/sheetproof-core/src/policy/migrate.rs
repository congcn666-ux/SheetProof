//! 规则模板逐步版本迁移（X1-02）。
//! 始终只读解析输入，仅在内存生成已校验的规则副本与变更清单，绝不改写原输入文件。
use super::{Policy, PolicyError, MAX_BYTES};
use serde::Serialize;
use serde_json::{json, Map, Value};
use thiserror::Error;

pub const CURRENT_POLICY_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MigrationError {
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
    #[error("InvalidMigratedPolicy({0})")]
    InvalidMigratedPolicy(PolicyError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MigrationAction {
    UpgradedVersion,
    Renamed,
    AddedDefault,
    Normalized,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MigrationChange {
    pub step: String,
    pub path: String,
    pub action: MigrationAction,
    pub detail: String,
}

pub struct MigratedPolicy {
    pub from_version: u32,
    pub to_version: u32,
    pub changes: Vec<MigrationChange>,
    pub policy: Policy,
}

fn migrate_v0_to_v1(
    obj: &mut Map<String, Value>,
    changes: &mut Vec<MigrationChange>,
) -> Result<(), MigrationError> {
    const ALLOWED_V0_KEYS: &[&str] = &[
        "policy_version",
        "normalization_version",
        "source",
        "prohibited",
        "prohibited_fields",
        "statistics",
        "automation",
    ];
    if obj.keys().any(|k| !ALLOWED_V0_KEYS.contains(&k.as_str())) {
        return Err(MigrationError::Malformed);
    }
    obj.insert("policy_version".into(), json!(1));
    changes.push(MigrationChange {
        step: "v0->v1".into(),
        path: "policy_version".into(),
        action: MigrationAction::UpgradedVersion,
        detail: "升级规则主版本 0 -> 1".into(),
    });

    if !obj.contains_key("normalization_version") {
        obj.insert("normalization_version".into(), json!(1));
        changes.push(MigrationChange {
            step: "v0->v1".into(),
            path: "normalization_version".into(),
            action: MigrationAction::AddedDefault,
            detail: "补齐默认规范化版本 1".into(),
        });
    }

    if obj.contains_key("prohibited") && obj.contains_key("prohibited_fields") {
        return Err(MigrationError::Malformed);
    }
    if let Some(legacy_fields) = obj.remove("prohibited_fields") {
        obj.insert("prohibited".into(), legacy_fields);
        changes.push(MigrationChange {
            step: "v0->v1".into(),
            path: "prohibited".into(),
            action: MigrationAction::Renamed,
            detail: "旧键 prohibited_fields 重命名为 prohibited".into(),
        });
    }

    let Some(Value::Array(fields)) = obj.get_mut("prohibited") else {
        return Err(MigrationError::Malformed);
    };
    for (idx, item) in fields.iter_mut().enumerate() {
        let Some(fobj) = item.as_object_mut() else {
            return Err(MigrationError::Malformed);
        };
        const ALLOWED_FIELD_KEYS: &[&str] = &["column", "semantic", "matching", "exclude"];
        if fobj
            .keys()
            .any(|k| !ALLOWED_FIELD_KEYS.contains(&k.as_str()))
        {
            return Err(MigrationError::Malformed);
        }
        if !fobj.contains_key("matching") {
            fobj.insert("matching".into(), json!("semantic_v1"));
            changes.push(MigrationChange {
                step: "v0->v1".into(),
                path: format!("prohibited[{idx}].matching"),
                action: MigrationAction::AddedDefault,
                detail: "补齐默认匹配方式 semantic_v1".into(),
            });
        }
        if !fobj.contains_key("exclude") {
            fobj.insert("exclude".into(), json!([]));
            changes.push(MigrationChange {
                step: "v0->v1".into(),
                path: format!("prohibited[{idx}].exclude"),
                action: MigrationAction::AddedDefault,
                detail: "补齐空排除列表 []".into(),
            });
        }
    }

    match obj.get("statistics") {
        None | Some(Value::Null) | Some(Value::Bool(false)) => {
            obj.insert("statistics".into(), json!("off"));
            changes.push(MigrationChange {
                step: "v0->v1".into(),
                path: "statistics".into(),
                action: MigrationAction::Normalized,
                detail: "旧版关闭统计写法规范化为 \"off\"".into(),
            });
        }
        Some(Value::String(s)) if s == "off" => {}
        Some(Value::Object(_)) => {}
        _ => return Err(MigrationError::Malformed),
    }

    let stats_requested = matches!(obj.get("statistics"), Some(Value::Object(_)));
    if !obj.contains_key("automation") {
        obj.insert(
            "automation".into(),
            json!({
                "require_statistics": stats_requested,
                "privacy": "all_supported",
                "report": "safe_summary",
                "budget": { "version": 1 }
            }),
        );
        changes.push(MigrationChange {
            step: "v0->v1".into(),
            path: "automation".into(),
            action: MigrationAction::AddedDefault,
            detail: "补齐默认自动化边界与 v1 安全预算".into(),
        });
    } else if let Some(Value::Object(auto)) = obj.get_mut("automation") {
        if !auto.contains_key("budget") {
            auto.insert("budget".into(), json!({ "version": 1 }));
            changes.push(MigrationChange {
                step: "v0->v1".into(),
                path: "automation.budget".into(),
                action: MigrationAction::AddedDefault,
                detail: "补齐默认 v1 预算版本".into(),
            });
        }
    }
    Ok(())
}

/// 按版本逐步迁移内存中的规则字节，输出迁移副本与变更清单。
/// 未知主版本（如 >= 2）或缺失版本一律受控拒绝。
pub fn migrate_policy_bytes(bytes: &[u8]) -> Result<MigratedPolicy, MigrationError> {
    if bytes.len() > MAX_BYTES {
        return Err(MigrationError::TooLarge);
    }
    let mut root: Value = serde_json::from_slice(bytes).map_err(|_| MigrationError::Malformed)?;
    let Some(obj) = root.as_object_mut() else {
        return Err(MigrationError::Malformed);
    };
    let raw_version = obj
        .get("policy_version")
        .ok_or(MigrationError::MissingVersion)?;
    let from_version = raw_version
        .as_u64()
        .and_then(|v| u32::try_from(v).ok())
        .ok_or(MigrationError::MissingVersion)?;

    let mut changes = Vec::new();
    let mut current = from_version;
    if current > CURRENT_POLICY_VERSION {
        return Err(MigrationError::UnsupportedVersion(current));
    }
    while current < CURRENT_POLICY_VERSION {
        match current {
            0 => {
                migrate_v0_to_v1(obj, &mut changes)?;
                current = 1;
            }
            other => return Err(MigrationError::UnsupportedVersion(other)),
        }
    }

    let serialized = if from_version == CURRENT_POLICY_VERSION {
        bytes.to_vec()
    } else {
        serde_json::to_vec(&root).map_err(|_| MigrationError::Malformed)?
    };
    let policy = Policy::parse(&serialized).map_err(MigrationError::InvalidMigratedPolicy)?;
    Ok(MigratedPolicy {
        from_version,
        to_version: CURRENT_POLICY_VERSION,
        changes,
        policy,
    })
}

#[cfg(windows)]
pub fn migrate_policy_file(path: &std::path::Path) -> Result<MigratedPolicy, MigrationError> {
    let bytes = crate::package::read_policy(path, MAX_BYTES).map_err(|code| match code {
        crate::engine::Code::InputTooLarge => MigrationError::TooLarge,
        _ => MigrationError::Unreadable,
    })?;
    migrate_policy_bytes(&bytes)
}
