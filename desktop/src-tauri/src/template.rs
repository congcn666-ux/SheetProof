//! 桌面规则模板管理：显式保存、载入、预览、确认重绑与撤销（X1-01）。
//! 无效模板或冲突绝不影响当前已选文件、已确认口径或运行中任务。
use crate::{
    files::{Files, Keys, Side},
    save::{self, Error as SaveError, Kind as SaveKind},
};
use serde::Serialize;
use sheetproof_core::{
    policy::{
        Policy, PolicyError, TemplateConflict, TemplateEvaluation, TemplatePreview, TemplateRebind,
        TemplateShift,
    },
    report::{ExportError, ExportPreview},
};
use std::{
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tauri::{State, WebviewWindow};
use windows_sys::Win32::UI::Controls::Dialogs::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TemplateError {
    Stale,
    Busy,
    InvalidTemplate,
    VersionUnsupported,
    TooLarge,
    Unreadable,
    ConfirmationRequired,
    NoUndo,
    Exists,
    Target,
    Failed,
}

impl From<PolicyError> for TemplateError {
    fn from(value: PolicyError) -> Self {
        match value {
            PolicyError::Version => Self::VersionUnsupported,
            PolicyError::TooLarge => Self::TooLarge,
            PolicyError::Unreadable | PolicyError::InputChanged => Self::Unreadable,
            _ => Self::InvalidTemplate,
        }
    }
}

enum PendingTarget {
    Exact(Policy),
    Rebind(TemplateRebind),
}

struct PendingLoad {
    token: String,
    target: PendingTarget,
    description: String,
}

struct UndoSnapshot {
    previous_approved: Option<(String, Arc<Policy>)>,
    applied_ticket: String,
}

struct PendingSave {
    save_ticket: String,
    plan_ticket: String,
    content: ExportPreview,
}

#[derive(Default)]
pub(crate) struct TemplateSession {
    pending: Option<PendingLoad>,
    undo: Option<UndoSnapshot>,
    save: Option<PendingSave>,
}

impl TemplateSession {
    pub(crate) fn clear(&mut self) {
        self.pending = None;
        self.undo = None;
        self.save = None;
    }

    pub(crate) fn has_undo(&self) -> bool {
        self.undo.is_some()
    }
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LoadStatus {
    Exact,
    NeedsConfirmation,
    Conflict,
}

#[derive(Serialize)]
pub struct TemplateLoadResult {
    pub status: LoadStatus,
    pub token: Option<String>,
    pub preview: TemplatePreview,
    pub shifts: Vec<TemplateShift>,
    pub conflicts: Vec<TemplateConflict>,
}

#[derive(Serialize)]
pub struct AppliedTemplate {
    pub ticket: String,
    pub description: String,
    pub can_undo: bool,
    pub rebound: bool,
}

#[derive(Serialize)]
pub struct UndoResult {
    pub restored_ticket: Option<String>,
}

#[derive(Serialize)]
pub struct TemplateSavePreview {
    pub save_ticket: String,
    pub json: String,
}

fn describe_policy(preview: &TemplatePreview) -> String {
    let field_names: Vec<&str> = preview.fields.iter().map(|f| f.title.as_str()).collect();
    let base = format!(
        "原表「{}」{}，禁发字段：{}",
        preview.source.sheet_name,
        preview.source.data,
        field_names.join("、")
    );
    match &preview.published {
        Some(pub_area) => format!(
            "{base}；同时核对发布表「{}」{} 的统计口径。",
            pub_area.sheet_name, pub_area.data
        ),
        None => format!("{base}；仅核验隐私，跳过统计。"),
    }
}

fn pick_template(window: &WebviewWindow) -> Result<Option<PathBuf>, TemplateError> {
    let mut file = vec![0u16; 32768];
    let filter: Vec<_> = "SheetProof 规则模板 (*.json)\0*.json\0\0"
        .encode_utf16()
        .collect();
    let title: Vec<_> = "选择规则模板（.json）\0".encode_utf16().collect();
    let mut request = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: window.hwnd().map_err(|_| TemplateError::Failed)?.0,
        lpstrTitle: title.as_ptr(),
        lpstrFile: file.as_mut_ptr(),
        nMaxFile: file.len() as u32,
        lpstrFilter: filter.as_ptr(),
        nFilterIndex: 1,
        Flags: OFN_EXPLORER
            | OFN_DONTADDTORECENT
            | OFN_NOCHANGEDIR
            | OFN_NODEREFERENCELINKS
            | OFN_FILEMUSTEXIST
            | OFN_HIDEREADONLY
            | OFN_NONETWORKBUTTON,
        ..Default::default()
    };
    // SAFETY: 同步对话框期间缓冲有效且以零结尾。
    if unsafe { GetOpenFileNameW(&mut request) } == 0 {
        // SAFETY: 立即在同一线程读取扩展错误码，0 表示取消。
        return if unsafe { CommDlgExtendedError() } == 0 {
            Ok(None)
        } else {
            Err(TemplateError::Failed)
        };
    }
    let end = file
        .iter()
        .position(|c| *c == 0)
        .ok_or(TemplateError::Target)?;
    let path = PathBuf::from(OsString::from_wide(&file[..end]));
    if !path
        .extension()
        .is_some_and(|x| x.eq_ignore_ascii_case("json"))
    {
        return Err(TemplateError::Target);
    }
    Ok(Some(path))
}

fn evaluate_from_path(
    path: &Path,
    source: &sheetproof_core::package::SelectedInput,
    published: &sheetproof_core::package::SelectedInput,
) -> Result<(TemplateLoadResult, Option<PendingLoad>), TemplateError> {
    let policy = Policy::open(path)?;
    let original_preview = policy.template_preview()?;
    let eval = policy
        .evaluate_selected(source, published)
        .map_err(|_| TemplateError::Failed)?;
    match eval {
        TemplateEvaluation::Exact(exact) => {
            let preview = exact.template_preview()?;
            let description = describe_policy(&preview);
            let token = uuid::Uuid::new_v4().simple().to_string();
            let pending = PendingLoad {
                token: token.clone(),
                target: PendingTarget::Exact(exact),
                description,
            };
            Ok((
                TemplateLoadResult {
                    status: LoadStatus::Exact,
                    token: Some(token),
                    preview,
                    shifts: Vec::new(),
                    conflicts: Vec::new(),
                },
                Some(pending),
            ))
        }
        TemplateEvaluation::NeedsConfirmation(rebind) => {
            let preview = rebind.preview().clone();
            let shifts = rebind.shifts().to_vec();
            let description = describe_policy(&preview);
            let token = uuid::Uuid::new_v4().simple().to_string();
            let pending = PendingLoad {
                token: token.clone(),
                target: PendingTarget::Rebind(rebind),
                description,
            };
            Ok((
                TemplateLoadResult {
                    status: LoadStatus::NeedsConfirmation,
                    token: Some(token),
                    preview,
                    shifts,
                    conflicts: Vec::new(),
                },
                Some(pending),
            ))
        }
        TemplateEvaluation::Conflict(conflicts) => Ok((
            TemplateLoadResult {
                status: LoadStatus::Conflict,
                token: None,
                preview: original_preview,
                shifts: Vec::new(),
                conflicts,
            },
            None,
        )),
    }
}

fn apply_pending(
    files: &mut Files,
    token: &str,
    confirm_rebind: bool,
) -> Result<AppliedTemplate, TemplateError> {
    if files.jobs.busy() {
        return Err(TemplateError::Busy);
    }
    let pending = files.template.pending.take().ok_or(TemplateError::Stale)?;
    if pending.token != token {
        files.template.pending = Some(pending);
        return Err(TemplateError::Stale);
    }
    let (policy, rebound) = match pending.target {
        PendingTarget::Exact(p) => (p, false),
        PendingTarget::Rebind(rebind) => {
            if !confirm_rebind {
                files.template.pending = Some(PendingLoad {
                    token: pending.token,
                    target: PendingTarget::Rebind(rebind),
                    description: pending.description,
                });
                return Err(TemplateError::ConfirmationRequired);
            }
            (rebind.confirm()?, true)
        }
    };
    let previous_approved = files.jobs.snapshot_approved();
    let ticket = files.jobs.review().map_err(|_| TemplateError::Busy)?;
    files
        .jobs
        .approve(&ticket, policy)
        .map_err(|_| TemplateError::Failed)?;
    files.template.save = None;
    files.template.undo = Some(UndoSnapshot {
        previous_approved,
        applied_ticket: ticket.clone(),
    });
    Ok(AppliedTemplate {
        ticket,
        description: pending.description,
        can_undo: files.template.has_undo(),
        rebound,
    })
}

fn undo_applied(files: &mut Files) -> Result<UndoResult, TemplateError> {
    if files.jobs.busy() {
        return Err(TemplateError::Busy);
    }
    let snapshot = files.template.undo.take().ok_or(TemplateError::NoUndo)?;
    // 仅当当前仍停留在刚应用的模板计划时才允许恢复，避免覆盖新操作。
    if files
        .jobs
        .approved_policy(&snapshot.applied_ticket)
        .is_err()
    {
        return Err(TemplateError::Stale);
    }
    files.template.save = None;
    let restored_ticket = files
        .jobs
        .restore_approved(snapshot.previous_approved)
        .map_err(|_| TemplateError::Busy)?;
    Ok(UndoResult { restored_ticket })
}

#[tauri::command]
pub async fn load_template(
    window: WebviewWindow,
    state: State<'_, Mutex<Files>>,
    keys: Keys,
) -> Result<Option<TemplateLoadResult>, TemplateError> {
    let (source, published) = {
        let files = state.lock().map_err(|_| TemplateError::Failed)?;
        if files.jobs.busy() {
            return Err(TemplateError::Busy);
        }
        (
            files
                .selected(window.label(), &keys, Side::Source)
                .map_err(|_| TemplateError::Stale)?,
            files
                .selected(window.label(), &keys, Side::Published)
                .map_err(|_| TemplateError::Stale)?,
        )
    };
    let owner = window.clone();
    let Some(path) = tauri::async_runtime::spawn_blocking(move || pick_template(&owner))
        .await
        .map_err(|_| TemplateError::Failed)??
    else {
        return Ok(None);
    };
    let (result, pending) = tauri::async_runtime::spawn_blocking(move || {
        evaluate_from_path(&path, &source, &published)
    })
    .await
    .map_err(|_| TemplateError::Failed)??;
    let mut files = state.lock().map_err(|_| TemplateError::Failed)?;
    files
        .check(window.label(), &keys)
        .map_err(|_| TemplateError::Stale)?;
    if files.jobs.busy() {
        return Err(TemplateError::Busy);
    }
    // 冲突时不覆盖先前的任何已确认计划；仅在有合法待应用模板时存入 pending。
    files.template.pending = pending;
    Ok(Some(result))
}

#[tauri::command]
pub fn apply_template(
    window: WebviewWindow,
    state: State<'_, Mutex<Files>>,
    keys: Keys,
    token: String,
    confirm_rebind: bool,
) -> Result<AppliedTemplate, TemplateError> {
    let mut files = state.lock().map_err(|_| TemplateError::Failed)?;
    files
        .check(window.label(), &keys)
        .map_err(|_| TemplateError::Stale)?;
    apply_pending(&mut files, &token, confirm_rebind)
}

#[tauri::command]
pub fn undo_template(
    window: WebviewWindow,
    state: State<'_, Mutex<Files>>,
    keys: Keys,
) -> Result<UndoResult, TemplateError> {
    let mut files = state.lock().map_err(|_| TemplateError::Failed)?;
    files
        .check(window.label(), &keys)
        .map_err(|_| TemplateError::Stale)?;
    undo_applied(&mut files)
}

#[tauri::command]
pub fn preview_approved_template(
    window: WebviewWindow,
    state: State<'_, Mutex<Files>>,
    keys: Keys,
    ticket: String,
) -> Result<TemplateSavePreview, TemplateError> {
    let mut files = state.lock().map_err(|_| TemplateError::Failed)?;
    files
        .check(window.label(), &keys)
        .map_err(|_| TemplateError::Stale)?;
    let policy = files
        .jobs
        .approved_policy(&ticket)
        .map_err(|_| TemplateError::Stale)?;
    let content = ExportPreview::policy(&policy).map_err(|_| TemplateError::Failed)?;
    let save_ticket = uuid::Uuid::new_v4().simple().to_string();
    let json = content.json().to_owned();
    files.template.save = Some(PendingSave {
        save_ticket: save_ticket.clone(),
        plan_ticket: ticket,
        content,
    });
    Ok(TemplateSavePreview { save_ticket, json })
}

#[tauri::command]
pub async fn save_approved_template(
    window: WebviewWindow,
    state: State<'_, Mutex<Files>>,
    keys: Keys,
    ticket: String,
    save_ticket: String,
) -> Result<bool, TemplateError> {
    let pending = {
        let mut files = state.lock().map_err(|_| TemplateError::Failed)?;
        files
            .check(window.label(), &keys)
            .map_err(|_| TemplateError::Stale)?;
        let item = files.template.save.take().ok_or(TemplateError::Stale)?;
        if item.plan_ticket != ticket || item.save_ticket != save_ticket {
            return Err(TemplateError::Stale);
        }
        item
    };
    let owner = window.clone();
    let Some(path) =
        tauri::async_runtime::spawn_blocking(move || save::destination(&owner, SaveKind::Policy))
            .await
            .map_err(|_| TemplateError::Failed)?
            .map_err(|e| match e {
                SaveError::Target => TemplateError::Target,
                _ => TemplateError::Failed,
            })?
    else {
        return Ok(false);
    };
    let (source, published) = {
        let files = state.lock().map_err(|_| TemplateError::Failed)?;
        files
            .jobs
            .approved_policy(&ticket)
            .map_err(|_| TemplateError::Stale)?;
        (
            files
                .selected(window.label(), &keys, Side::Source)
                .map_err(|_| TemplateError::Stale)?,
            files
                .selected(window.label(), &keys, Side::Published)
                .map_err(|_| TemplateError::Stale)?,
        )
    };
    tauri::async_runtime::spawn_blocking(move || {
        pending.content.write_selected(&path, &source, &published)
    })
    .await
    .map_err(|_| TemplateError::Failed)?
    .map_err(|e| match e {
        ExportError::InvalidTarget => TemplateError::Target,
        ExportError::Exists => TemplateError::Exists,
        ExportError::Write => TemplateError::Failed,
    })?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::Grant;
    use std::fs;

    fn sample_files(source_path: &Path, published_path: &Path) -> Files {
        let mut files = Files::default();
        files
            .replace(
                Side::Source,
                Grant::open(source_path, Side::Source).unwrap(),
            )
            .unwrap();
        files
            .replace(
                Side::Published,
                Grant::open(published_path, Side::Published).unwrap(),
            )
            .unwrap();
        files
    }

    #[test]
    fn exact_load_apply_and_undo_restores_previous_approved_plan() {
        let root = Path::new("../../fixtures/synthetic");
        let mut files = sample_files(
            &root.join("m0-02-source.xlsx"),
            &root.join("m3-05-exact.xlsx"),
        );
        // 预先存在一个已确认计划
        let prior_policy =
            Policy::parse(include_bytes!("../../../fixtures/policies/t01.json")).unwrap();
        let prior_ticket = files.jobs.review().unwrap();
        files.jobs.approve(&prior_ticket, prior_policy).unwrap();

        let dir = tempfile::tempdir_in(".").unwrap();
        let tpl = dir.path().join("t01.json");
        fs::write(&tpl, include_bytes!("../../../fixtures/policies/t01.json")).unwrap();

        let src = files.source_input().unwrap();
        let dst = files.published_input().unwrap();
        let (loaded, pending) = evaluate_from_path(&tpl, &src, &dst).unwrap();
        assert!(matches!(loaded.status, LoadStatus::Exact));
        let tok = loaded.token.unwrap();
        files.template.pending = pending;

        let applied = apply_pending(&mut files, &tok, false).unwrap();
        assert!(applied.can_undo);
        assert!(!applied.rebound);
        assert_ne!(applied.ticket, prior_ticket);
        assert!(files.jobs.approved_policy(&applied.ticket).is_ok());

        // 撤销后精确恢复到原已确认票据
        let undone = undo_applied(&mut files).unwrap();
        assert_eq!(
            undone.restored_ticket.as_deref(),
            Some(prior_ticket.as_str())
        );
        assert!(files.jobs.approved_policy(&prior_ticket).is_ok());
        assert!(undo_applied(&mut files).is_err());
    }

    #[test]
    fn invalid_template_preserves_existing_approved_plan() {
        let root = Path::new("../../fixtures/synthetic");
        let mut files = sample_files(
            &root.join("m0-02-source.xlsx"),
            &root.join("m3-05-exact.xlsx"),
        );
        let prior_policy =
            Policy::parse(include_bytes!("../../../fixtures/policies/t01.json")).unwrap();
        let prior_ticket = files.jobs.review().unwrap();
        files.jobs.approve(&prior_ticket, prior_policy).unwrap();

        let dir = tempfile::tempdir_in(".").unwrap();
        let bad = dir.path().join("bad.json");
        fs::write(&bad, b"{\"source_path\":\"C:\\\\leak.xlsx\"}").unwrap();
        let src = files.source_input().unwrap();
        let dst = files.published_input().unwrap();
        assert_eq!(
            evaluate_from_path(&bad, &src, &dst).err(),
            Some(TemplateError::InvalidTemplate)
        );
        // 现有已确认计划完好无损
        assert!(files.jobs.approved_policy(&prior_ticket).is_ok());
    }

    fn crc32(data: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &b in data {
            crc ^= u32::from(b);
            for _ in 0..8 {
                crc = if crc & 1 != 0 {
                    (crc >> 1) ^ 0xEDB8_8320
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    }

    fn build_store_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for &(name, data) in entries {
            let offset = out.len() as u32;
            let crc = crc32(data);
            let len = data.len() as u32;
            let name_bytes = name.as_bytes();
            let nlen = name_bytes.len() as u16;
            out.extend_from_slice(&0x0403_4B50u32.to_le_bytes());
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(&nlen.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name_bytes);
            out.extend_from_slice(data);

            central.extend_from_slice(&0x0201_4B50u32.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&crc.to_le_bytes());
            central.extend_from_slice(&len.to_le_bytes());
            central.extend_from_slice(&len.to_le_bytes());
            central.extend_from_slice(&nlen.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(name_bytes);
        }
        let cd_offset = out.len() as u32;
        let cd_size = central.len() as u32;
        let count = entries.len() as u16;
        out.extend_from_slice(&central);
        out.extend_from_slice(&0x0605_4B50u32.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    #[test]
    fn moved_column_requires_explicit_confirm_rebind_flag() {
        let dir = tempfile::tempdir_in(".").unwrap();
        let src_path = dir.path().join("shifted.xlsx");
        let sheet = r#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <sheetData>
    <row r="1"><c r="A1" t="inlineStr"><is><t>序号</t></is></c><c r="B1" t="inlineStr"><is><t>学院</t></is></c><c r="C1" t="inlineStr"><is><t>学号</t></is></c><c r="D1" t="inlineStr"><is><t>金额</t></is></c></row>
    <row r="2"><c r="A2"><v>1</v></c><c r="B2" t="inlineStr"><is><t>甲院</t></is></c><c r="C2" t="inlineStr"><is><t>S001</t></is></c><c r="D2"><v>50.1</v></c></row>
    <row r="3"><c r="A3"><v>2</v></c><c r="B3" t="inlineStr"><is><t>甲院</t></is></c><c r="C3" t="inlineStr"><is><t>S001</t></is></c><c r="D3"><v>20.2</v></c></row>
    <row r="4"><c r="A4"><v>3</v></c><c r="B4" t="inlineStr"><is><t>甲院</t></is></c><c r="C4" t="inlineStr"><is><t>S002</t></is></c><c r="D4"><v>30</v></c></row>
    <row r="5"><c r="A5"><v>4</v></c><c r="B5" t="inlineStr"><is><t>乙院</t></is></c><c r="C5" t="inlineStr"><is><t>S001</t></is></c><c r="D5"><v>50</v></c></row>
  </sheetData>
</worksheet>"#;
        let bytes = build_store_zip(&[
            ("[Content_Types].xml", br#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#),
            ("_rels/.rels", br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#),
            ("xl/workbook.xml", r#"<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="获奖明细" sheetId="1" r:id="rId1"/></sheets></workbook>"#.as_bytes()),
            ("xl/_rels/workbook.xml.rels", br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#),
            ("xl/worksheets/sheet1.xml", sheet.as_bytes()),
        ]);
        fs::write(&src_path, bytes).unwrap();
        let tpl = dir.path().join("t01.json");
        fs::write(&tpl, include_bytes!("../../../fixtures/policies/t01.json")).unwrap();
        let mut files = sample_files(
            &src_path,
            Path::new("../../fixtures/synthetic/m3-05-exact.xlsx"),
        );
        let src = files.source_input().unwrap();
        let dst = files.published_input().unwrap();
        let (loaded, pending) = evaluate_from_path(&tpl, &src, &dst).unwrap();
        assert!(matches!(loaded.status, LoadStatus::NeedsConfirmation));
        assert!(!loaded.shifts.is_empty());
        let tok = loaded.token.unwrap();
        files.template.pending = pending;

        // 未确认重绑必须拒绝
        assert_eq!(
            apply_pending(&mut files, &tok, false).err(),
            Some(TemplateError::ConfirmationRequired)
        );
        // 显式确认后成功应用
        let applied = apply_pending(&mut files, &tok, true).unwrap();
        assert!(applied.rebound);
        assert!(files.jobs.approved_policy(&applied.ticket).is_ok());
    }
}
