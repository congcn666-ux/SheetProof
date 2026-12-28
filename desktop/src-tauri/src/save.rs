//! 文件名、目的路径和写入内容均由原生层控制。仅消费一次当前核验的预览票据。
use crate::{
    files::{Files, Keys, Side},
    jobs::Jobs,
};
use serde::{Deserialize, Serialize};
use sheetproof_core::report::{ExportError, ExportPreview, SafeReport};
use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf, sync::Mutex};
use tauri::{State, WebviewWindow};
use windows_sys::Win32::UI::Controls::Dialogs::*;

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Summary,
    Policy,
}
#[derive(Serialize, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Error {
    Stale,
    Exists,
    Target,
    Failed,
}
#[derive(Serialize)]
pub struct Preview {
    ticket: String,
    json: String,
}
pub(crate) struct Pending {
    ticket: String,
    kind: Kind,
    content: ExportPreview,
}

impl Pending {
    fn create(kind: Kind, content: ExportPreview) -> Self {
        Self {
            ticket: uuid::Uuid::new_v4().simple().to_string(),
            kind,
            content,
        }
    }
    fn take(jobs: &mut Jobs, id: &str, ticket: &str) -> Result<Self, Error> {
        match jobs {
            Jobs::Ready {
                id: current,
                preview,
                ..
            } if current == id && preview.as_ref().is_some_and(|p| p.ticket == ticket) => {
                preview.take().ok_or(Error::Stale)
            }
            _ => Err(Error::Stale),
        }
    }
}

pub(crate) fn destination(window: &WebviewWindow, kind: Kind) -> Result<Option<PathBuf>, Error> {
    let (title, name) = match kind {
        Kind::Summary => ("保存核验摘要（仅新建）\0", "sheetproof-report.json"),
        Kind::Policy => ("保存本地规则（仅新建）\0", "sheetproof-policy.json"),
    };
    let mut file = vec![0u16; 32768];
    for (slot, c) in file.iter_mut().zip(name.encode_utf16()) {
        *slot = c
    }
    let filter: Vec<_> = "JSON (*.json)\0*.json\0\0".encode_utf16().collect();
    let ext: Vec<_> = "json\0".encode_utf16().collect();
    let title: Vec<_> = title.encode_utf16().collect();
    let mut request = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: window.hwnd().map_err(|_| Error::Failed)?.0,
        lpstrTitle: title.as_ptr(),
        lpstrFile: file.as_mut_ptr(),
        nMaxFile: file.len() as u32,
        lpstrFilter: filter.as_ptr(),
        nFilterIndex: 1,
        lpstrDefExt: ext.as_ptr(),
        Flags: OFN_EXPLORER
            | OFN_DONTADDTORECENT
            | OFN_NOCHANGEDIR
            | OFN_NODEREFERENCELINKS
            | OFN_HIDEREADONLY
            | OFN_NONETWORKBUTTON
            | OFN_PATHMUSTEXIST
            | OFN_NOTESTFILECREATE,
        ..Default::default()
    };
    // SAFETY: 同步调用期间所有缓冲有效且字符串以零结尾。取消时不创建试写文件。
    if unsafe { GetSaveFileNameW(&mut request) } == 0 {
        // SAFETY: 在同一线程立即读取错误码，零表示取消。
        return if unsafe { CommDlgExtendedError() } == 0 {
            Ok(None)
        } else {
            Err(Error::Failed)
        };
    }
    let end = file.iter().position(|c| *c == 0).ok_or(Error::Target)?;
    let path = PathBuf::from(OsString::from_wide(&file[..end]));
    if !path
        .extension()
        .is_some_and(|x| x.eq_ignore_ascii_case("json"))
    {
        return Err(Error::Target);
    }
    Ok(Some(path))
}

#[tauri::command]
pub async fn preview_export(
    window: WebviewWindow,
    state: State<'_, Mutex<Files>>,
    keys: Keys,
    id: String,
    kind: Kind,
) -> Result<Preview, Error> {
    let (report, policy) = {
        let files = state.lock().map_err(|_| Error::Failed)?;
        files
            .check(window.label(), &keys)
            .map_err(|_| Error::Stale)?;
        let Jobs::Ready {
            report,
            policy,
            id: current,
            ..
        } = &files.jobs
        else {
            return Err(Error::Stale);
        };
        if current != &id {
            return Err(Error::Stale);
        }
        (report.clone(), policy.clone())
    };
    let content = tauri::async_runtime::spawn_blocking(move || match kind {
        Kind::Summary => SafeReport::from_check(&report)
            .ok()
            .and_then(|s| ExportPreview::summary(&s).ok()),
        Kind::Policy => ExportPreview::policy(&policy).ok(),
    })
    .await
    .map_err(|_| Error::Failed)?
    .ok_or(Error::Failed)?;
    let pending = Pending::create(kind, content);
    let reply = Preview {
        ticket: pending.ticket.clone(),
        json: pending.content.json().to_owned(),
    };
    let mut files = state.lock().map_err(|_| Error::Failed)?;
    files
        .check(window.label(), &keys)
        .map_err(|_| Error::Stale)?;
    match &mut files.jobs {
        Jobs::Ready {
            id: current,
            preview,
            ..
        } if current == &id => {
            *preview = Some(pending);
            Ok(reply)
        }
        _ => Err(Error::Stale),
    }
}

#[tauri::command]
pub async fn save_export(
    window: WebviewWindow,
    state: State<'_, Mutex<Files>>,
    keys: Keys,
    id: String,
    ticket: String,
) -> Result<bool, Error> {
    let pending = {
        let mut files = state.lock().map_err(|_| Error::Failed)?;
        files
            .check(window.label(), &keys)
            .map_err(|_| Error::Stale)?;
        Pending::take(&mut files.jobs, &id, &ticket)?
    };
    let owner = window.clone();
    let kind = pending.kind;
    let Some(path) = tauri::async_runtime::spawn_blocking(move || destination(&owner, kind))
        .await
        .map_err(|_| Error::Failed)??
    else {
        return Ok(false);
    };
    let (source, published) = {
        let files = state.lock().map_err(|_| Error::Failed)?;
        files.jobs.report(&id).map_err(|_| Error::Stale)?;
        let get = |side| {
            files
                .selected(window.label(), &keys, side)
                .map_err(|_| Error::Stale)
        };
        (get(Side::Source)?, get(Side::Published)?)
    };
    tauri::async_runtime::spawn_blocking(move || {
        pending.content.write_selected(&path, &source, &published)
    })
    .await
    .map_err(|_| Error::Failed)?
    .map_err(|e| match e {
        ExportError::InvalidTarget => Error::Target,
        ExportError::Exists => Error::Exists,
        ExportError::Write => Error::Failed,
    })?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sheetproof_core::{engine::Session, policy::Policy};
    use std::{path::Path, sync::Arc};
    #[test]
    fn single_use_bound_to_ready_job() {
        let policy =
            Arc::new(Policy::parse(include_bytes!("../../../fixtures/policies/t01.json")).unwrap());
        let root = Path::new("../../fixtures/synthetic");
        let report = Session::new(&policy)
            .run(
                &root.join("m0-02-source.xlsx"),
                &root.join("m3-05-exact.xlsx"),
                |_| {},
            )
            .unwrap();
        let pending = Pending::create(Kind::Policy, ExportPreview::policy(&policy).unwrap());
        let key = pending.ticket.clone();
        let mut jobs = Jobs::Ready {
            id: "ok".into(),
            policy,
            report: Arc::new(report),
            preview: Some(pending),
            recheck: None,
        };
        assert!(Pending::take(&mut jobs, "old", &key).is_err());
        assert!(Pending::take(&mut jobs, "ok", "forged").is_err());
        assert!(Pending::take(&mut jobs, "ok", &key).is_ok());
        assert!(Pending::take(&mut jobs, "ok", &key).is_err());
    }
}
