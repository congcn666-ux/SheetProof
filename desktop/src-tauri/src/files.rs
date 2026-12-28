//! 只把当前窗口的显示名、表数和随机令牌交给界面。原生路径只来自选择框或拖放。
use serde::{Deserialize, Serialize};
use sheetproof_core::{
    engine::{Code, Role, ScanControl},
    package::SelectedInput,
};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use uuid::Uuid;

fn nonce() -> String {
    Uuid::new_v4().simple().to_string()
}

pub async fn read_selected<T: Send + 'static>(
    state: &Mutex<Files>,
    window: &str,
    keys: Keys,
    side: Side,
    read: impl FnOnce(&SelectedInput) -> Result<T, Code> + Send + 'static,
) -> Result<T, Code> {
    let input = state
        .lock()
        .map_err(|_| Code::ReadFailed)?
        .selected(window, &keys, side)?;
    let result = tauri::async_runtime::spawn_blocking(move || read(&input))
        .await
        .map_err(|_| Code::ReadFailed)??;
    state
        .lock()
        .map_err(|_| Code::ReadFailed)?
        .check(window, &keys)?;
    Ok(result)
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Source,
    Published,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Change {
    Pick { side: Side },
    Drop { side: Side, ticket: String },
    Clear { side: Side },
    Swap {},
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Keys {
    revision: String,
    source: Option<String>,
    published: Option<String>,
}

#[derive(Serialize)]
struct FileView {
    name: String,
    sheets: usize,
    token: String,
}

#[derive(Serialize)]
pub struct View {
    revision: String,
    source: Option<FileView>,
    published: Option<FileView>,
}

#[cfg(test)]
impl View {
    fn keys(&self) -> Keys {
        Keys {
            revision: self.revision.clone(),
            source: self.source.as_ref().map(|v| v.token.clone()),
            published: self.published.as_ref().map(|v| v.token.clone()),
        }
    }
}

pub struct Grant {
    input: Arc<SelectedInput>,
    name: String,
    token: String,
}

impl Grant {
    pub fn open(path: &Path, side: Side) -> Result<Self, Code> {
        let role = match side {
            Side::Source => Role::Source,
            Side::Published => Role::Published,
        };
        let input = SelectedInput::open(path, role, &ScanControl::default()).map_err(|e| e.code)?;
        let name = path
            .file_name()
            .ok_or(Code::UnsupportedPath)?
            .to_string_lossy()
            .into_owned();
        Ok(Self {
            input: Arc::new(input),
            name,
            token: nonce(),
        })
    }

    fn view(&self) -> FileView {
        FileView {
            name: self.name.clone(),
            sheets: self.input.sheet_count(),
            token: self.token.clone(),
        }
    }
}

struct Pending {
    ticket: String,
    path: PathBuf,
    at: Instant,
}

pub struct Files {
    pub(crate) jobs: crate::jobs::Jobs,
    pub(crate) baseline: Option<crate::recheck::SessionBaseline>,
    pub(crate) template: crate::template::TemplateSession,
    revision: String,
    source: Option<Grant>,
    published: Option<Grant>,
    pending: Option<Pending>,
}

impl Default for Files {
    fn default() -> Self {
        Self {
            jobs: Default::default(),
            baseline: None,
            template: Default::default(),
            revision: nonce(),
            source: None,
            published: None,
            pending: None,
        }
    }
}

impl Files {
    pub fn selected(
        &self,
        window: &str,
        keys: &Keys,
        side: Side,
    ) -> Result<Arc<SelectedInput>, Code> {
        self.check(window, keys)?;
        if self.jobs.busy() {
            return Err(Code::BindingChanged);
        }
        let file = match side {
            Side::Source => &self.source,
            Side::Published => &self.published,
        };
        file.as_ref()
            .map(|f| f.input.clone())
            .ok_or(Code::BindingChanged)
    }

    pub(crate) fn selected_name(&self, side: Side) -> Option<String> {
        match side {
            Side::Source => self.source.as_ref().map(|g| g.name.clone()),
            Side::Published => self.published.as_ref().map(|g| g.name.clone()),
        }
    }

    pub(crate) fn source_input(&self) -> Option<Arc<SelectedInput>> {
        self.source.as_ref().map(|g| g.input.clone())
    }

    pub(crate) fn published_input(&self) -> Option<Arc<SelectedInput>> {
        self.published.as_ref().map(|g| g.input.clone())
    }

    pub(crate) fn complete_run(
        &mut self,
        id: &str,
        result: Result<sheetproof_core::engine::CheckReport, Code>,
        captured: Option<(
            Arc<sheetproof_core::report::Baseline>,
            crate::results::Results,
        )>,
        source: Option<&SelectedInput>,
        published_name: String,
    ) -> bool {
        let policy = self.jobs.running_policy(id);
        let mut preserve_previous_baseline = false;
        let recheck = match (&self.baseline, source, &captured, &policy, &result) {
            (Some(prev), Some(src), Some((next_base, _)), Some(pol), Ok(_)) => {
                let compat = prev.baseline.compatibility(src, pol);
                let comparison = prev.baseline.compare(next_base, compat.clone());
                if compat.is_comparable()
                    && (comparison.uncomparable > 0 || !next_base.coverage().complete_privacy_parts)
                {
                    // 损坏或不完整版本未能确认旧问题状态时，保留原始基线供下一次完整修订版对照。
                    preserve_previous_baseline = true;
                }
                Some(crate::recheck::RecheckNote::from_comparison(
                    prev.published_name.clone(),
                    comparison,
                ))
            }
            _ => None,
        };
        let close = self.jobs.finish(id, result, recheck);
        if close {
            self.shutdown();
            return true;
        }
        if self.jobs.is_ready() && !preserve_previous_baseline {
            if let (Some((baseline, summary)), Some(policy)) = (captured, policy) {
                self.baseline = Some(crate::recheck::SessionBaseline {
                    baseline,
                    policy,
                    published_name,
                    summary,
                });
            }
        }
        false
    }

    pub fn shutdown(&mut self) {
        self.baseline = None;
        self.template.clear();
        self.source = None;
        self.published = None;
        self.pending = None;
        self.jobs = Default::default();
        self.revision = nonce();
    }

    pub fn view(&self) -> View {
        View {
            revision: self.revision.clone(),
            source: self.source.as_ref().map(Grant::view),
            published: self.published.as_ref().map(Grant::view),
        }
    }

    pub fn check(&self, window: &str, keys: &Keys) -> Result<(), Code> {
        if window != "main"
            || keys.revision != self.revision
            || keys.source.as_ref() != self.source.as_ref().map(|g| &g.token)
            || keys.published.as_ref() != self.published.as_ref().map(|g| &g.token)
        {
            return Err(Code::BindingChanged);
        }
        Ok(())
    }

    fn changed(&mut self) {
        self.jobs = Default::default();
        self.template.clear();
        self.revision = nonce();
        self.pending = None;
    }

    pub fn replace(&mut self, side: Side, new: Grant) -> Result<(), Code> {
        let (slot, other) = match side {
            Side::Source => (&mut self.source, &self.published),
            Side::Published => (&mut self.published, &self.source),
        };
        if let Some(existing) = other {
            new.input.distinct_from(&existing.input)?;
        }
        *slot = Some(new);
        self.changed();
        Ok(())
    }

    pub fn clear(&mut self, side: Side) {
        match side {
            Side::Source => self.source = None,
            Side::Published => self.published = None,
        }
        self.changed();
    }

    pub fn swap(&mut self) {
        std::mem::swap(&mut self.source, &mut self.published);
        for grant in [&mut self.source, &mut self.published]
            .into_iter()
            .flatten()
        {
            grant.token = nonce();
        }
        self.changed();
    }

    pub fn offer(&mut self, path: PathBuf) -> String {
        let ticket = nonce();
        self.pending = Some(Pending {
            ticket: ticket.clone(),
            path,
            at: Instant::now(),
        });
        ticket
    }

    pub fn take(&mut self, ticket: &str) -> Result<PathBuf, Code> {
        let pending = self.pending.as_ref().ok_or(Code::BindingChanged)?;
        if pending.ticket != ticket {
            return Err(Code::BindingChanged);
        }
        let entry = self.pending.take().ok_or(Code::BindingChanged)?;
        if entry.at.elapsed() > Duration::from_secs(10) {
            return Err(Code::BindingChanged);
        }
        Ok(entry.path)
    }
}

#[cfg(test)]
#[path = "files_tests.rs"]
mod tests;
