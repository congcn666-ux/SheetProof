#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod area;
mod detail;
mod fields;
mod files;
mod import;
mod jobs;
mod plan;
mod recheck;
mod results;
mod save;
mod template;

use tauri::{
    webview::{NewWindowResponse, PermissionResponse},
    WebviewUrl, WebviewWindowBuilder,
};

fn entry_only(url: &tauri::Url) -> bool {
    #[cfg(test)]
    if url.as_str() == "https://example.invalid/blocked" {
        tests::ATTEMPTED.store(true, std::sync::atomic::Ordering::SeqCst);
    }
    matches!(
        url.as_str(),
        "http://tauri.localhost/" | "http://tauri.localhost/index.html"
    )
}

fn desktop() -> tauri::Builder<tauri::Wry> {
    tauri::Builder::default()
        .manage(std::sync::Mutex::new(files::Files::default()))
        .invoke_handler(tauri::generate_handler![
            area::inspect_area,
            fields::review_fields,
            fields::field_examples,
            plan::review_plan,
            jobs::start_check,
            jobs::check_status,
            jobs::cancel_check,
            results::result_page,
            detail::issue_detail,
            save::preview_export,
            save::save_export,
            template::load_template,
            template::apply_template,
            template::undo_template,
            template::preview_approved_template,
            template::save_approved_template,
            recheck::recheck_state,
            recheck::prepare_recheck,
            import::inputs,
            import::change_inputs
        ])
        .on_window_event(import::window_event)
        .setup(|app| {
            let window = WebviewWindowBuilder::new(
                app,
                "main",
                WebviewUrl::App("index.html".into()),
            )
            .title("SheetProof · Excel 隐私核验")
            .inner_size(1120.0, 760.0)
            .min_inner_size(640.0, 480.0)
            .center()
            .devtools(false)
            .incognito(true)
            .browser_extensions_enabled(false)
            .additional_browser_args(
                "--disable-background-networking --disable-component-update --disable-sync \
                 --disable-breakpad --disable-features=msWebOOUI,msPdfOOUI,Translate",
            )
            .on_permission_request(|_, _| PermissionResponse::Deny)
            .on_download(|_, _| false)
            .on_navigation(entry_only)
            .on_new_window(|_, _| NewWindowResponse::Deny);
            #[cfg(test)]
            let window = window
                .initialization_script(tests::synthetic_drop(app))
                .initialization_script(include_str!("probe.js"))
                .on_document_title_changed(tests::report);
            window.build()?;
            Ok(())
        })
}

fn main() {
    if desktop().run(tauri::generate_context!()).is_err() {
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    pub(super) static ATTEMPTED: AtomicBool = AtomicBool::new(false);

    pub(super) fn synthetic_drop(app: &tauri::App) -> String {
        use tauri::Manager;
        let state = app.state::<std::sync::Mutex<files::Files>>();
        let ticket = state.lock().unwrap().offer(std::path::PathBuf::from(
            "../../fixtures/synthetic/m0-02-source.xlsx",
        ));
        format!("window.syntheticTicket = '{ticket}'")
    }

    pub(super) fn report(window: tauri::WebviewWindow, title: String) {
        use tauri::Manager;
        if let Some(result) = title.strip_prefix("SheetProofNativeProbe-") {
            let code = match result {
                "ok" if ATTEMPTED.load(Ordering::SeqCst) => 0,
                "ok" => 19,
                other => other.parse::<i32>().unwrap_or(20),
            };
            window.app_handle().exit(code);
        }
    }

    #[test]
    #[ignore = "run via desktop/tests/native_shell.py on an isolated Windows desktop"]
    fn offline_webview() {
        assert_eq!(
            std::env::var("SHEETPROOF_TEST_DESKTOP").as_deref(),
            Ok("isolated")
        );
        let app = desktop()
            .any_thread()
            .build(tauri::generate_context!())
            .unwrap();
        let status = app.run_return(|_, _| {});
        if status != 0 || !ATTEMPTED.load(Ordering::SeqCst) {
            std::process::exit(if status == 0 { 21 } else { status });
        }
    }

    #[test]
    fn only_bundled_entry_is_navigable() {
        for path in ["", "index.html"] {
            assert!(entry_only(
                &format!("http://tauri.localhost/{path}").parse().unwrap()
            ));
        }
        for url in [
            "http://tauri.localhost.evil.invalid/",
            "http://tauri.localhost:8080/",
            "http://tauri.localhost/index.html?arg=1",
            "http://tauri.localhost/assets/app.js",
            "file:///workbook.xlsx",
            "https://example.invalid/",
            "data:text/html,html",
        ] {
            assert!(!entry_only(&url.parse().unwrap()));
        }
    }
}
