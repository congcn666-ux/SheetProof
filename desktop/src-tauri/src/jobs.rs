//! 仅在工作线程已退出后交付结论。前端只能轮询自己的任务。
use crate::{
    files::{Files, Keys, Side},
    recheck::RecheckNote,
};
use serde::Serialize;
use sheetproof_core::{
    engine::{Cancellation, CheckReport, Code, Execution, ReadMeter, Session, Stage},
    package::SelectedInput,
    policy::Policy,
    report::Baseline,
};
use std::sync::{Arc, Mutex};
use tauri::{Manager, State, WebviewWindow};

fn token() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

#[derive(Clone)]
pub(crate) struct Run {
    pub(crate) id: String,
    policy: Arc<Policy>,
    meter: ReadMeter,
    cancel: Cancellation,
    stage: Arc<Mutex<Stage>>,
}

impl Run {
    fn execute(
        &self,
        source: &SelectedInput,
        published: &SelectedInput,
    ) -> Result<CheckReport, Code> {
        // 仅隔离窗口测试的首轮留出点击取消的时间，重试按实际速度运行。
        #[cfg(test)]
        {
            static FIRST: std::sync::Once = std::sync::Once::new();
            if std::env::var_os("SHEETPROOF_TEST_DESKTOP").is_some() {
                FIRST.call_once(|| std::thread::sleep(std::time::Duration::from_millis(1500)));
            }
        }
        Session::with_controls(&self.policy, self.cancel.clone(), self.meter.clone())
            .run_selected(source, published, |event| {
                if let Ok(mut stage) = self.stage.lock() {
                    *stage = event.stage;
                }
            })
            .map_err(|e| e.code)
    }
}

#[derive(Default)]
pub(crate) enum Jobs {
    #[default]
    Idle,
    Reviewing(String),
    Approved {
        ticket: String,
        policy: Arc<Policy>,
    },
    Running {
        run: Run,
        cancelling: bool,
        closing: bool,
    },
    Stopped {
        id: String,
        code: Code,
        retry: String,
        policy: Arc<Policy>,
    },
    Ready {
        id: String,
        report: Arc<CheckReport>,
        policy: Arc<Policy>,
        preview: Option<crate::save::Pending>,
        recheck: Option<Box<RecheckNote>>,
    },
}

#[derive(Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Status {
    Running {
        stage: Stage,
        expanded_bytes: u64,
        cancelling: bool,
    },
    Stopped {
        code: Code,
        retry: String,
    },
    Ready {
        execution: Execution,
    },
}

impl Jobs {
    pub fn busy(&self) -> bool {
        matches!(self, Self::Running { .. })
    }
    pub fn is_ready(&self) -> bool {
        matches!(self, Self::Ready { .. })
    }
    pub fn review(&mut self) -> Result<String, Code> {
        if self.busy() {
            return Err(Code::BindingChanged);
        }
        let key = token();
        *self = Self::Reviewing(key.clone());
        Ok(key)
    }
    pub fn reset_review(&mut self, ticket: &str) {
        if matches!(self, Self::Reviewing(key) if key == ticket) {
            *self = Self::Idle;
        }
    }
    pub fn approve(&mut self, ticket: &str, policy: Policy) -> Result<(), Code> {
        self.approve_arc(ticket, Arc::new(policy))
    }
    pub fn approve_arc(&mut self, ticket: &str, policy: Arc<Policy>) -> Result<(), Code> {
        if !matches!(self, Self::Reviewing(key) if key == ticket) {
            return Err(Code::BindingChanged);
        }
        *self = Self::Approved {
            ticket: ticket.into(),
            policy,
        };
        Ok(())
    }
    pub(crate) fn snapshot_approved(&self) -> Option<(String, Arc<Policy>)> {
        match self {
            Self::Approved { ticket, policy } => Some((ticket.clone(), policy.clone())),
            _ => None,
        }
    }
    pub(crate) fn restore_approved(
        &mut self,
        previous: Option<(String, Arc<Policy>)>,
    ) -> Result<Option<String>, Code> {
        if self.busy() {
            return Err(Code::BindingChanged);
        }
        *self = match previous {
            Some((ticket, policy)) => {
                let restored = ticket.clone();
                *self = Self::Approved { ticket, policy };
                return Ok(Some(restored));
            }
            None => Self::Idle,
        };
        Ok(None)
    }
    pub(crate) fn approved_policy(&self, key: &str) -> Result<Arc<Policy>, Code> {
        match self {
            Self::Approved { ticket, policy } if ticket == key => Ok(policy.clone()),
            _ => Err(Code::BindingChanged),
        }
    }
    pub(crate) fn begin(&mut self, key: &str) -> Result<Run, Code> {
        let policy = match self {
            Self::Approved { ticket, policy } if ticket == key => policy.clone(),
            Self::Stopped { retry, policy, .. } if retry == key => policy.clone(),
            _ => return Err(Code::BindingChanged),
        };
        let run = Run {
            id: token(),
            policy,
            meter: ReadMeter::default(),
            cancel: Cancellation::default(),
            stage: Arc::new(Mutex::new(Stage::Preflight)),
        };
        *self = Self::Running {
            run: run.clone(),
            cancelling: false,
            closing: false,
        };
        Ok(run)
    }
    fn cancel(&mut self, key: &str) -> Result<(), Code> {
        let Self::Running {
            run, cancelling, ..
        } = self
        else {
            return Err(Code::BindingChanged);
        };
        if run.id != key {
            return Err(Code::BindingChanged);
        }
        *cancelling = true;
        run.cancel.cancel();
        Ok(())
    }
    pub fn close(&mut self) -> bool {
        let Self::Running {
            run,
            cancelling,
            closing,
        } = self
        else {
            return false;
        };
        *closing = true;
        *cancelling = true;
        run.cancel.cancel();
        true
    }
    pub(crate) fn running_policy(&self, key: &str) -> Option<Arc<Policy>> {
        match self {
            Self::Running { run, .. } if run.id == key => Some(run.policy.clone()),
            _ => None,
        }
    }
    pub(crate) fn finish(
        &mut self,
        key: &str,
        result: Result<CheckReport, Code>,
        recheck: Option<RecheckNote>,
    ) -> bool {
        let Self::Running {
            run,
            cancelling,
            closing,
        } = self
        else {
            return false;
        };
        if run.id != key {
            return false;
        }
        let close = *closing;
        let outcome = if *cancelling {
            Err(Code::Cancelled)
        } else {
            result
        };
        *self = match outcome {
            Ok(report) => Self::Ready {
                id: key.into(),
                report: Arc::new(report),
                policy: run.policy.clone(),
                preview: None,
                recheck: recheck.map(Box::new),
            },
            Err(code) => Self::Stopped {
                id: key.into(),
                code,
                retry: token(),
                policy: run.policy.clone(),
            },
        };
        close
    }
    pub fn report(&self, key: &str) -> Result<Arc<CheckReport>, Code> {
        match self {
            Self::Ready { id, report, .. } if id == key => Ok(report.clone()),
            _ => Err(Code::BindingChanged),
        }
    }
    pub fn recheck(&self, key: &str) -> Result<Option<RecheckNote>, Code> {
        match self {
            Self::Ready { id, recheck, .. } if id == key => Ok(recheck.as_deref().cloned()),
            _ => Err(Code::BindingChanged),
        }
    }
    fn status(&self, key: &str) -> Result<Status, Code> {
        match self {
            Self::Running {
                run, cancelling, ..
            } if run.id == key => Ok(Status::Running {
                stage: *run.stage.lock().map_err(|_| Code::ReadFailed)?,
                expanded_bytes: run.meter.expanded_bytes(),
                cancelling: *cancelling,
            }),
            Self::Stopped {
                id, code, retry, ..
            } if id == key => Ok(Status::Stopped {
                code: *code,
                retry: retry.clone(),
            }),
            Self::Ready { id, report, .. } if id == key => Ok(Status::Ready {
                execution: report.assessment().execution,
            }),
            _ => Err(Code::BindingChanged),
        }
    }
}

#[tauri::command]
pub fn start_check(
    window: WebviewWindow,
    state: State<'_, Mutex<Files>>,
    keys: Keys,
    ticket: String,
) -> Result<String, Code> {
    let (source, published, published_name, run) = {
        let mut files = state.lock().map_err(|_| Code::ReadFailed)?;
        let source = files.selected(window.label(), &keys, Side::Source)?;
        let published = files.selected(window.label(), &keys, Side::Published)?;
        let published_name = files
            .selected_name(Side::Published)
            .ok_or(Code::BindingChanged)?;
        let run = files.jobs.begin(&ticket)?;
        (source, published, published_name, run)
    };
    let id = run.id.clone();
    tauri::async_runtime::spawn(async move {
        let key = run.id.clone();
        let src_for_capture = source.clone();
        let policy_for_capture = run.policy.clone();
        let outcome = tauri::async_runtime::spawn_blocking(move || {
            let result = run.execute(&source, &published);
            let captured = result.as_ref().ok().map(|report| {
                (
                    Arc::new(Baseline::capture(
                        &src_for_capture,
                        &policy_for_capture,
                        report,
                    )),
                    crate::results::render(report, [0; 3], None),
                )
            });
            (result, captured, src_for_capture)
        })
        .await;
        let close = match outcome {
            Ok((result, captured, src)) => {
                window
                    .state::<Mutex<Files>>()
                    .lock()
                    .is_ok_and(|mut files| {
                        files.complete_run(&key, result, captured, Some(&src), published_name)
                    })
            }
            Err(_) => window
                .state::<Mutex<Files>>()
                .lock()
                .is_ok_and(|mut files| {
                    files.complete_run(&key, Err(Code::ReadFailed), None, None, published_name)
                }),
        };
        if close {
            window.app_handle().exit(0);
        }
    });
    Ok(id)
}
#[tauri::command]
pub fn check_status(
    window: WebviewWindow,
    state: State<'_, Mutex<Files>>,
    keys: Keys,
    id: String,
) -> Result<Status, Code> {
    let files = state.lock().map_err(|_| Code::ReadFailed)?;
    files.check(window.label(), &keys)?;
    files.jobs.status(&id)
}
#[tauri::command]
pub fn cancel_check(
    window: WebviewWindow,
    state: State<'_, Mutex<Files>>,
    keys: Keys,
    id: String,
) -> Result<(), Code> {
    let mut files = state.lock().map_err(|_| Code::ReadFailed)?;
    files.check(window.label(), &keys)?;
    files.jobs.cancel(&id)
}

#[cfg(test)]
#[path = "jobs_tests.rs"]
mod tests;
