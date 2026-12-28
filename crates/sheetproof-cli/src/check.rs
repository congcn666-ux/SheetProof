use sheetproof_core::{
    engine::{Cancellation, Session},
    policy::Policy,
    report::{SafeReport, SummaryError},
};
use std::{
    io::{self, Write},
    path::Path,
    sync::OnceLock,
};
use windows_sys::Win32::System::Console::{SetConsoleCtrlHandler, CTRL_BREAK_EVENT, CTRL_C_EVENT};

// CLI 进程只运行一次 check。控制台处理器只设置取消位，不写日志或停止线程。
static CANCEL: OnceLock<Cancellation> = OnceLock::new();
unsafe extern "system" fn interrupt(event: u32) -> i32 {
    if matches!(event, CTRL_C_EVENT | CTRL_BREAK_EVENT) {
        if let Some(token) = CANCEL.get() {
            token.cancel();
            return 1;
        }
    }
    0
}

fn diagnose(error: impl std::fmt::Display) {
    let _ = writeln!(io::stderr().lock(), "{error}");
}
fn check(a: &Path, b: &Path, path: &Path) -> Result<SafeReport, SummaryError> {
    let policy = match Policy::open(path) {
        Ok(p) => p,
        Err(e) => {
            diagnose(e);
            return SafeReport::policy_error(e);
        }
    };
    let session = Session::new(&policy);
    let _ = CANCEL.set(session.cancellation());
    // SAFETY: 回调及取消位均在整个进程内有效。无控制台的流水线仍可运行。
    unsafe { SetConsoleCtrlHandler(Some(interrupt), 1) };
    match session.run(a, b, |_| {}) {
        Ok(check) => match policy.recheck(path) {
            Ok(()) => SafeReport::from_check(&check),
            Err(e) => {
                diagnose(e);
                SafeReport::policy_error(e)
            }
        },
        Err(d) => {
            diagnose(d);
            SafeReport::failed(d)
        }
    }
}

pub(super) fn run(a: &Path, b: &Path, path: &Path, target: Option<&Path>) -> u8 {
    let summary = match check(a, b, path) {
        Ok(s) => s,
        Err(e) => {
            diagnose(e);
            return 4;
        }
    };
    let exit = summary.exit_code();
    if let Some(target) = target.filter(|_| exit != 5) {
        if let Err(e) = summary.write_new(target, &[a, b, path]) {
            diagnose(e);
            return 4;
        }
    }
    let bytes = match summary.to_json() {
        Ok(v) => v,
        Err(e) => {
            diagnose(e);
            return 4;
        }
    };
    let mut out = io::stdout().lock();
    if out.write_all(&bytes).and_then(|_| out.flush()).is_err() {
        diagnose("OutputFailed");
        return 4;
    }
    exit
}
