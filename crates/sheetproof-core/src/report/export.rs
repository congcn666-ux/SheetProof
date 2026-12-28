//! 同目录写完再提交。目标存在与否由 Windows 在重命名时原子判定。
use super::SafeReport;
use crate::{
    package::{local_path, SelectedInput},
    policy::Policy,
};
use std::{
    io::{self, Write},
    path::{Path, PathBuf},
};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ExportError {
    #[error("InvalidTarget")]
    InvalidTarget,
    #[error("TargetExists")]
    Exists,
    #[error("ReportWriteFailed")]
    Write,
}

fn target_path(target: &Path, inputs: &[&Path]) -> Result<PathBuf, ExportError> {
    use ExportError::InvalidTarget;
    let name = target
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or(InvalidTarget)?;
    let raw = target.to_str().ok_or(InvalidTarget)?;
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    let device = ["COM", "LPT"].iter().any(|prefix| {
        stem.strip_prefix(prefix).is_some_and(|n| {
            matches!(
                n,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    });
    if device
        || matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        )
        || !raw.ends_with(name)
        || name.ends_with([' ', '.'])
        || name.contains([':', '\0'])
    {
        return Err(InvalidTarget);
    }
    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let full = local_path(parent).map_err(|_| InvalidTarget)?.join(name);
    // 也保护读取失败后已不存在的输入路径。已有文件的所有别名由 persist_noclobber 保护。
    for path in inputs {
        let input = std::path::absolute(path).map_err(|_| InvalidTarget)?;
        if input.as_os_str().eq_ignore_ascii_case(full.as_os_str()) {
            return Err(ExportError::Exists);
        }
    }
    Ok(full)
}

fn save(
    target: &Path,
    write: impl FnOnce(&mut std::fs::File) -> io::Result<()>,
) -> Result<(), ExportError> {
    let parent = target.parent().ok_or(ExportError::InvalidTarget)?;
    let mut tmp = tempfile::Builder::new()
        .prefix(".sheetproof-")
        .suffix(".tmp")
        .tempfile_in(parent)
        .map_err(|_| ExportError::Write)?;
    write(tmp.as_file_mut())
        .and_then(|_| tmp.flush())
        .and_then(|_| tmp.as_file().sync_all())
        .map_err(|_| ExportError::Write)?;
    // 失败返回的临时文件对象由 Drop 清理，绝不按目标路径删除文件。
    tmp.persist_noclobber(target)
        .map_err(|e| match e.error.kind() {
            io::ErrorKind::AlreadyExists => ExportError::Exists,
            _ => ExportError::Write,
        })?;
    Ok(())
}

/// 仅能由核心的摘要或已验证规则创建。一次生成，预览与实际写入共享同一份字节。
pub struct ExportPreview(String);

impl ExportPreview {
    pub fn summary(report: &SafeReport) -> Result<Self, ExportError> {
        Self::from_json(report.to_json().map_err(|_| ExportError::Write)?)
    }
    pub fn policy(policy: &Policy) -> Result<Self, ExportError> {
        let bytes = policy.to_json().map_err(|_| ExportError::Write)?;
        Policy::parse(&bytes).map_err(|_| ExportError::Write)?;
        Self::from_json(bytes)
    }
    fn from_json(bytes: Vec<u8>) -> Result<Self, ExportError> {
        String::from_utf8(bytes)
            .map(Self)
            .map_err(|_| ExportError::Write)
    }
    pub fn json(&self) -> &str {
        &self.0
    }
    pub fn write_selected(
        &self,
        target: &Path,
        source: &SelectedInput,
        published: &SelectedInput,
    ) -> Result<(), ExportError> {
        self.write_new(target, &[source.path(), published.path()])
    }
    fn write_new(&self, target: &Path, inputs: &[&Path]) -> Result<(), ExportError> {
        let path = target_path(target, inputs)?;
        save(&path, |file| file.write_all(self.0.as_bytes()))
    }
}
impl SafeReport {
    pub fn write_new(&self, target: &Path, inputs: &[&Path]) -> Result<(), ExportError> {
        ExportPreview::summary(self)?.write_new(target, inputs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn policy_preview_is_reusable_and_cannot_overwrite() {
        let dir = tempfile::tempdir_in(".").unwrap();
        let path = dir.path().join("rules.json");
        let policy =
            Policy::parse(include_bytes!("../../../../fixtures/policies/t01.json")).unwrap();
        let preview = ExportPreview::policy(&policy).unwrap();
        assert!(matches!(
            preview.write_new(&path, &[&path]),
            Err(ExportError::Exists)
        ));
        assert!(!path.exists());
        preview.write_new(&path, &[]).unwrap();
        assert!(matches!(
            preview.write_new(&path, &[]),
            Err(ExportError::Exists)
        ));
        assert_eq!(fs::read(&path).unwrap(), preview.json().as_bytes());
        assert!(Policy::open(&path).unwrap().statistics_requested());
    }

    #[test]
    fn partial_write_and_late_collision_clean_only_this_temp_file() {
        let dir = tempfile::tempdir_in(".").unwrap();
        let target = dir.path().join("report.json");
        let result = save(&target, |file| {
            file.write_all(b"{\"exit_code\":0")?;
            Err(io::Error::from_raw_os_error(112)) // ERROR_DISK_FULL
        });
        assert!(matches!(result, Err(ExportError::Write)));
        assert!(!target.exists());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
        let result = save(&target, |file| {
            file.write_all(b"new")?;
            fs::write(&target, b"existing")
        });
        assert!(matches!(result, Err(ExportError::Exists)));
        assert_eq!(fs::read(&target).unwrap(), b"existing");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
