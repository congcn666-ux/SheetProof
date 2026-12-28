use crate::files::{Change, Files, Grant, Keys, Side, View};
use sheetproof_core::engine::Code;
use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf, sync::Mutex};
use tauri::{DragDropEvent, Manager, State, WebviewWindow, WindowEvent};
use windows_sys::Win32::UI::Controls::Dialogs::*;

type Registry = Mutex<Files>;

fn pick(window: &WebviewWindow, side: Side) -> Result<Option<PathBuf>, Code> {
    let mut buffer = vec![0u16; 32768];
    let filter: Vec<_> = "Excel (*.xlsx)\0*.xlsx\0\0".encode_utf16().collect();
    let title: Vec<_> = match side {
        Side::Source => "选择内部原表\0",
        Side::Published => "选择准备发出的版本\0",
    }
    .encode_utf16()
    .collect();
    let mut request = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: window.hwnd().map_err(|_| Code::ReadFailed)?.0,
        lpstrTitle: title.as_ptr(),
        lpstrFile: buffer.as_mut_ptr(),
        nMaxFile: buffer.len() as u32,
        lpstrFilter: filter.as_ptr(),
        nFilterIndex: 1,
        Flags: OFN_EXPLORER
            | OFN_FILEMUSTEXIST
            | OFN_DONTADDTORECENT
            | OFN_NOCHANGEDIR
            | OFN_NODEREFERENCELINKS
            | OFN_HIDEREADONLY
            | OFN_NONETWORKBUTTON
            | OFN_PATHMUSTEXIST,
        ..Default::default()
    };
    // SAFETY: 标题和筛选器以 NUL 终止，独占缓冲区在同步调用期间有效。
    if unsafe { GetOpenFileNameW(&mut request) } == 0 {
        // SAFETY: 在调用对话框的同一线程立即获取扩展错误。
        return if unsafe { CommDlgExtendedError() } == 0 {
            Ok(None)
        } else {
            Err(Code::ReadFailed)
        };
    }
    let end = buffer
        .iter()
        .position(|c| *c == 0)
        .ok_or(Code::UnsupportedPath)?;
    Ok(Some(OsString::from_wide(&buffer[..end]).into()))
}

#[tauri::command]
pub fn inputs(window: WebviewWindow, state: State<'_, Registry>) -> Result<View, Code> {
    if window.label() != "main" {
        return Err(Code::BindingChanged);
    }
    Ok(state.lock().map_err(|_| Code::ReadFailed)?.view())
}

#[tauri::command]
pub async fn change_inputs(
    window: WebviewWindow,
    state: State<'_, Registry>,
    keys: Keys,
    change: Change,
) -> Result<View, Code> {
    let (side, dropped) = {
        let mut files = state.lock().map_err(|_| Code::ReadFailed)?;
        files.check(window.label(), &keys)?;
        if files.jobs.busy() {
            return Err(Code::BindingChanged);
        }
        match change {
            Change::Swap {} => {
                files.swap();
                return Ok(files.view());
            }
            Change::Clear { side } => {
                files.clear(side);
                return Ok(files.view());
            }
            Change::Drop { side, ticket } => (side, Some(files.take(&ticket)?)),
            Change::Pick { side } => (side, None),
        }
    };
    // 原生框和预检均不占用 UI 线程或持锁。返回时重验整个绑定，拒绝迟到的请求。
    let owner = window.clone();
    let grant = tauri::async_runtime::spawn_blocking(move || {
        let path = match dropped {
            Some(path) => Some(path),
            None => pick(&owner, side)?,
        };
        path.map(|p| Grant::open(&p, side)).transpose()
    })
    .await
    .map_err(|_| Code::ReadFailed)??;
    let mut files = state.lock().map_err(|_| Code::ReadFailed)?;
    files.check(window.label(), &keys)?;
    if files.jobs.busy() {
        return Err(Code::BindingChanged);
    }
    if let Some(new) = grant {
        files.replace(side, new)?;
    }
    Ok(files.view())
}

pub fn window_event(window: &tauri::Window, event: &WindowEvent) {
    if window.label() != "main" {
        return;
    }
    if let WindowEvent::CloseRequested { api, .. } = event {
        api.prevent_close();
        let busy = window.state::<Registry>().lock().is_ok_and(|mut files| {
            if files.jobs.close() {
                true
            } else {
                files.shutdown();
                false
            }
        });
        if !busy {
            window.app_handle().exit(0);
        }
        return;
    }
    if matches!(event, WindowEvent::Destroyed) {
        if let Ok(mut files) = window.state::<Registry>().lock() {
            files.shutdown();
        }
        return;
    }
    let WindowEvent::DragDrop(DragDropEvent::Drop { paths, position }) = event else {
        return;
    };
    let Some(webview) = window.get_webview_window("main") else {
        return;
    };
    let ticket = if let [path] = paths.as_slice() {
        let state = window.state::<Registry>();
        let Ok(mut files) = state.lock() else { return };
        if files.jobs.busy() {
            return;
        }
        files.offer(path.clone())
    } else {
        String::new()
    };
    // 仅传物理坐标与本机生成的十六进制票据。不开通可监听原始路径事件的前端权限。
    let _ = webview.eval(format!(
        "window.dispatchEvent(new CustomEvent('sheetproof-drop',{{detail:{{ticket:'{}',x:{},y:{}}}}}))",
        ticket, position.x, position.y
    ));
}
