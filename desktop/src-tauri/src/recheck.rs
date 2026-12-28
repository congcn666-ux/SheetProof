//! 会话内复查基线管理。仅存活于当前进程内存，窗口关闭立即释放。
//! 绝不持久化到本地磁盘或前端存储，绝不暴露路径、原值或文件内容指纹。
use crate::{
    files::{Files, Keys, Side},
    results::{Locale, Results},
};
use serde::Serialize;
use sheetproof_core::{
    engine::{Code, Role, ScanControl},
    package::SelectedInput,
    policy::Policy,
    report::{Baseline, Compatibility, IncomparableReason, RecheckComparison},
};
use std::sync::{Arc, Mutex};
use tauri::{State, WebviewWindow};

pub(crate) struct SessionBaseline {
    pub(crate) baseline: Arc<Baseline>,
    pub(crate) policy: Arc<Policy>,
    pub(crate) published_name: String,
    pub(crate) summary: Results,
}

#[derive(Clone, Serialize)]
pub struct RecheckNote {
    pub previous_name: String,
    pub compatibility: Compatibility,
    pub summary: String,
    pub comparison: RecheckComparison,
}

impl RecheckNote {
    pub(crate) fn from_comparison(previous_name: String, comparison: RecheckComparison) -> Self {
        let compatibility = comparison.compatibility.clone();
        let summary = build_recheck_summary(&compatibility, &comparison, Locale::Zh);
        Self {
            previous_name,
            compatibility,
            summary,
            comparison,
        }
    }

    pub(crate) fn localized(mut self, locale: Locale) -> Self {
        if locale != Locale::Zh {
            self.summary = build_recheck_summary(&self.compatibility, &self.comparison, locale);
        }
        self
    }
}

fn build_recheck_summary(
    compatibility: &Compatibility,
    comparison: &RecheckComparison,
    locale: Locale,
) -> String {
    match locale {
        Locale::Zh => match compatibility {
            Compatibility::Incomparable { reason } => {
                format!("无法与上一版本比较：{}。", reason_text(*reason, locale))
            }
            Compatibility::Comparable | Compatibility::Expanded { .. } => {
                let mut parts = Vec::new();
                if comparison.still_present > 0 {
                    parts.push(format!("仍存在 {} 项", comparison.still_present));
                }
                if comparison.resolved > 0 {
                    parts.push(format!("已解决 {} 项", comparison.resolved));
                }
                if comparison.new_issues > 0 {
                    parts.push(format!("新增 {} 项", comparison.new_issues));
                }
                if comparison.scope_expanded > 0 {
                    parts.push(format!("范围变化 {} 项", comparison.scope_expanded));
                }
                if comparison.uncomparable > 0 {
                    parts.push(format!("无法比较 {} 项", comparison.uncomparable));
                }
                if parts.is_empty() {
                    "与上一版本一致，前后均未发现所选规则范围内的问题。".into()
                } else {
                    format!("复查对照：{}。", parts.join("，"))
                }
            }
        },
        Locale::En => match compatibility {
            Compatibility::Incomparable { reason } => {
                format!(
                    "Cannot compare with previous revision: {}.",
                    reason_text(*reason, locale)
                )
            }
            Compatibility::Comparable | Compatibility::Expanded { .. } => {
                let mut parts = Vec::new();
                if comparison.still_present > 0 {
                    parts.push(format!("{} still present", comparison.still_present));
                }
                if comparison.resolved > 0 {
                    parts.push(format!("{} resolved", comparison.resolved));
                }
                if comparison.new_issues > 0 {
                    parts.push(format!("{} new", comparison.new_issues));
                }
                if comparison.scope_expanded > 0 {
                    parts.push(format!("{} scope changed", comparison.scope_expanded));
                }
                if comparison.uncomparable > 0 {
                    parts.push(format!("{} uncomparable", comparison.uncomparable));
                }
                if parts.is_empty() {
                    "Matches previous revision: no issues found within selected scope in either run.".into()
                } else {
                    format!("Recheck summary: {}.", parts.join(", "))
                }
            }
        },
    }
}

pub(crate) fn reason_text(reason: IncomparableReason, locale: Locale) -> &'static str {
    match (locale, reason) {
        (Locale::Zh, IncomparableReason::SourceChanged) => "原表内容已变化",
        (Locale::Zh, IncomparableReason::SourceAreaChanged) => "原表工作表、表头行或数据范围已变化",
        (Locale::Zh, IncomparableReason::DetectorChanged) => "检测器或规则版本已变化",
        (Locale::Zh, IncomparableReason::FieldsChanged) => "禁发字段列表、语义或排除项已变化",
        (Locale::Zh, IncomparableReason::StatisticsChanged) => "统计口径已变化或已关闭",
        (Locale::Zh, IncomparableReason::BudgetNarrowed) => "扫描资源预算已收窄",
        (Locale::En, IncomparableReason::SourceChanged) => "source workbook changed",
        (Locale::En, IncomparableReason::SourceAreaChanged) => {
            "source worksheet, header row, or data range changed"
        }
        (Locale::En, IncomparableReason::DetectorChanged) => "detector or rule version changed",
        (Locale::En, IncomparableReason::FieldsChanged) => {
            "restricted fields, semantics, or exclusions changed"
        }
        (Locale::En, IncomparableReason::StatisticsChanged) => {
            "statistics rules changed or disabled"
        }
        (Locale::En, IncomparableReason::BudgetNarrowed) => "scan resource budget narrowed",
    }
}

#[derive(Serialize)]
pub struct RecheckBanner {
    pub previous_name: String,
    pub stale: bool,
    pub source_matches: bool,
    pub statistics_requested: bool,
    pub can_quick_recheck: bool,
    pub previous_results: Option<Results>,
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum RecheckPlan {
    Ready {
        ticket: String,
        statistics_requested: bool,
    },
    NeedPublishedScope,
    NeedConfigure {
        reason: IncomparableReason,
    },
}

fn verify_rebind(
    source: &SelectedInput,
    published: &SelectedInput,
    policy: &Policy,
) -> Result<(), Code> {
    source.distinct_from(published)?;
    let control = ScanControl::default();
    let src_binding = source
        .with_workbook(Role::Source, &control, |book, cat| policy.bind(book, cat))
        .map_err(|e| e.code)?
        .ok_or(Code::InvalidSelection)?;
    let pub_binding = published
        .with_workbook(Role::Published, &control, |book, cat| {
            policy.bind(book, cat)
        })
        .map_err(|e| e.code)?;
    policy
        .plan(&src_binding, pub_binding.as_ref())
        .map_err(|_| Code::InvalidSelection)?;
    Ok(())
}

pub(crate) fn banner(files: &Files) -> Option<RecheckBanner> {
    let base = files.baseline.as_ref()?;
    let stale = !files.jobs.is_ready();
    let source_matches = files.source_input().is_some_and(|src| {
        base.baseline
            .compatibility(&src, &base.policy)
            .is_comparable()
    });
    let has_both = files.source_input().is_some() && files.published_input().is_some();
    Some(RecheckBanner {
        previous_name: base.published_name.clone(),
        stale,
        source_matches,
        statistics_requested: base.baseline.statistics_requested(),
        can_quick_recheck: stale && has_both && source_matches && !files.jobs.busy(),
        previous_results: stale.then(|| base.summary.clone()),
    })
}

#[tauri::command]
pub fn recheck_state(
    window: WebviewWindow,
    state: State<'_, Mutex<Files>>,
    keys: Keys,
) -> Result<Option<RecheckBanner>, Code> {
    let files = state.lock().map_err(|_| Code::ReadFailed)?;
    files.check(window.label(), &keys)?;
    Ok(banner(&files))
}

#[tauri::command]
pub async fn prepare_recheck(
    window: WebviewWindow,
    state: State<'_, Mutex<Files>>,
    keys: Keys,
) -> Result<RecheckPlan, Code> {
    let (source, published, baseline, policy, ticket) = {
        let mut files = state.lock().map_err(|_| Code::ReadFailed)?;
        files.check(window.label(), &keys)?;
        let Some(base) = files.baseline.as_ref() else {
            return Err(Code::BindingChanged);
        };
        let baseline = base.baseline.clone();
        let policy = base.policy.clone();
        let source = files.selected(window.label(), &keys, Side::Source)?;
        let published = files.selected(window.label(), &keys, Side::Published)?;
        if let Compatibility::Incomparable { reason } = baseline.compatibility(&source, &policy) {
            return Ok(RecheckPlan::NeedConfigure { reason });
        }
        let ticket = files.jobs.review()?;
        (source, published, baseline, policy, ticket)
    };
    let check_policy = policy.clone();
    let rebind = tauri::async_runtime::spawn_blocking(move || {
        verify_rebind(&source, &published, &check_policy)
    })
    .await
    .map_err(|_| Code::ReadFailed)?;
    let mut files = state.lock().map_err(|_| Code::ReadFailed)?;
    files.check(window.label(), &keys)?;
    match rebind {
        Ok(()) => {
            files.jobs.approve_arc(&ticket, policy)?;
            Ok(RecheckPlan::Ready {
                ticket,
                statistics_requested: baseline.statistics_requested(),
            })
        }
        Err(
            Code::BindingChanged
            | Code::InvalidSelection
            | Code::EmptySelection
            | Code::InvalidHeader
            | Code::InvalidMerge,
        ) => {
            files.jobs.reset_review(&ticket);
            Ok(RecheckPlan::NeedPublishedScope)
        }
        Err(code) => {
            files.jobs.reset_review(&ticket);
            Err(code)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::Grant;
    use sheetproof_core::engine::Session;
    use std::path::Path;

    fn open_grant(name: &str, side: Side) -> Grant {
        Grant::open(&Path::new("../../fixtures/synthetic").join(name), side).unwrap()
    }

    fn t01_policy(skip_stats: bool) -> Arc<Policy> {
        let mut doc: serde_json::Value =
            serde_json::from_slice(include_bytes!("../../../fixtures/policies/t01.json")).unwrap();
        if skip_stats {
            doc["statistics"] = serde_json::json!("off");
            doc["automation"]["require_statistics"] = serde_json::json!(false);
        }
        Arc::new(Policy::parse(&serde_json::to_vec(&doc).unwrap()).unwrap())
    }

    #[test]
    fn replacing_published_marks_previous_stale_and_rebinds_for_full_rescan() {
        let mut files = Files::default();
        files
            .replace(Side::Source, open_grant("m0-02-source.xlsx", Side::Source))
            .unwrap();
        files
            .replace(
                Side::Published,
                open_grant("m0-03-pivot-hidden.xlsx", Side::Published),
            )
            .unwrap();
        let policy = t01_policy(true);
        let source = files.source_input().unwrap();
        let published = files.published_input().unwrap();
        let report = Session::new(&policy)
            .run_selected(&source, &published, |_| {})
            .unwrap();
        let captured = Arc::new(Baseline::capture(&source, &policy, &report));
        let summary = crate::results::render(&report, [0; 3], None);
        let ticket = files.jobs.review().unwrap();
        files.jobs.approve_arc(&ticket, policy.clone()).unwrap();
        let run = files.jobs.begin(&ticket).unwrap();
        let _ = files.complete_run(
            &run.id,
            Ok(report),
            Some((captured, summary)),
            Some(&source),
            "m0-03-pivot-hidden.xlsx".into(),
        );
        assert!(!banner(&files).unwrap().stale);

        // 换入干净新版但尚未重跑 -> 旧结果标旧版，允许快捷复查
        files
            .replace(
                Side::Published,
                open_grant("m3-05-exact.xlsx", Side::Published),
            )
            .unwrap();
        let state = banner(&files).unwrap();
        assert!(state.stale);
        assert!(state.source_matches);
        assert!(state.can_quick_recheck);
        assert_eq!(state.previous_name, "m0-03-pivot-hidden.xlsx");
        assert!(state.previous_results.is_some());

        // 对新发布版重新绑定并全量扫描
        let new_pub = files.published_input().unwrap();
        verify_rebind(&source, &new_pub, &policy).unwrap();
        let next_report = Session::new(&policy)
            .run_selected(&source, &new_pub, |_| {})
            .unwrap();
        assert_eq!(next_report.privacy.summary().exact_groups, 0);
        assert_eq!(next_report.privacy.summary().review_groups, 0);

        // 窗口关闭彻底清除基线和文件句柄
        files.shutdown();
        assert!(banner(&files).is_none());
        assert!(files.source_input().is_none());
        assert!(files.published_input().is_none());
    }

    #[test]
    fn changed_source_or_incompatible_published_scope_blocks_blind_recheck() {
        let mut files = Files::default();
        files
            .replace(Side::Source, open_grant("m0-02-source.xlsx", Side::Source))
            .unwrap();
        files
            .replace(
                Side::Published,
                open_grant("m3-05-exact.xlsx", Side::Published),
            )
            .unwrap();
        let policy = t01_policy(false);
        let source = files.source_input().unwrap();
        let published = files.published_input().unwrap();
        let report = Session::new(&policy)
            .run_selected(&source, &published, |_| {})
            .unwrap();
        files.baseline = Some(SessionBaseline {
            baseline: Arc::new(Baseline::capture(&source, &policy, &report)),
            policy: policy.clone(),
            published_name: "m3-05-exact.xlsx".into(),
            summary: crate::results::render(&report, [0; 3], None),
        });

        // 换入表结构不同的发布文件（无公示统计表）-> 统计绑定必须失效
        files
            .replace(
                Side::Published,
                open_grant("m0-03-pivot-hidden.xlsx", Side::Published),
            )
            .unwrap();
        let broken_pub = files.published_input().unwrap();
        assert!(verify_rebind(&source, &broken_pub, &policy).is_err());

        // 换原表 -> 标不可比，不能快捷复用旧规则
        files
            .replace(
                Side::Source,
                open_grant("m0-02-published.xlsx", Side::Source),
            )
            .unwrap();
        let state = banner(&files).unwrap();
        assert!(state.stale);
        assert!(!state.source_matches);
        assert!(!state.can_quick_recheck);
        let new_src = files.source_input().unwrap();
        assert_eq!(
            files
                .baseline
                .as_ref()
                .unwrap()
                .baseline
                .compatibility(&new_src, &policy),
            Compatibility::Incomparable {
                reason: IncomparableReason::SourceChanged
            }
        );
    }

    #[test]
    fn t14_session_preserves_leak_baseline_across_broken_revision_until_clean() {
        let mut files = Files::default();
        files
            .replace(Side::Source, open_grant("m0-02-source.xlsx", Side::Source))
            .unwrap();
        let policy = t01_policy(true);
        let source = files.source_input().unwrap();

        let run_path = |files: &mut Files, path: &Path, name: &str| {
            files
                .replace(Side::Published, Grant::open(path, Side::Published).unwrap())
                .unwrap();
            let pub_input = files.published_input().unwrap();
            let ticket = files.jobs.review().unwrap();
            files.jobs.approve_arc(&ticket, policy.clone()).unwrap();
            let run = files.jobs.begin(&ticket).unwrap();
            let report = Session::new(&policy)
                .run_selected(&source, &pub_input, |_| {})
                .unwrap();
            let captured = Arc::new(Baseline::capture(&source, &policy, &report));
            let summary = crate::results::render(&report, [0; 3], None);
            let id = run.id.clone();
            assert!(!files.complete_run(
                &id,
                Ok(report),
                Some((captured, summary)),
                Some(&source),
                name.into(),
            ));
            files.jobs.recheck(&id).unwrap()
        };

        let root = Path::new("../../fixtures/synthetic");
        let dir = tempfile::tempdir_in(".").unwrap();
        let corrupted = dir.path().join("corrupted.xlsx");
        // 合法工作簿框架 + 截断损坏工作表 XML（零依赖 stored ZIP）：0 命中但读取失败，必须报无法比较
        {
            fn crc32(bytes: &[u8]) -> u32 {
                let mut crc = !0u32;
                for &b in bytes {
                    crc ^= u32::from(b);
                    for _ in 0..8 {
                        crc = (crc >> 1) ^ (0xEDB8_8320 & (0u32.wrapping_sub(crc & 1)));
                    }
                }
                !crc
            }
            let entries: &[(&str, &[u8])] = &[
                (
                    "[Content_Types].xml",
                    br#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#,
                ),
                (
                    "_rels/.rels",
                    br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#,
                ),
                (
                    "xl/workbook.xml",
                    r#"<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="公示" sheetId="1" r:id="rId1"/></sheets></workbook>"#.as_bytes(),
                ),
                (
                    "xl/_rels/workbook.xml.rels",
                    br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#,
                ),
                ("xl/worksheets/sheet1.xml", b"<worksheet><broken"),
            ];
            let mut out = Vec::new();
            let mut central = Vec::new();
            for &(name, data) in entries {
                let offset = out.len() as u32;
                let crc = crc32(data);
                let nlen = name.len() as u16;
                let dlen = data.len() as u32;
                out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
                out.extend_from_slice(&20u16.to_le_bytes());
                out.extend_from_slice(&0u16.to_le_bytes());
                out.extend_from_slice(&0u16.to_le_bytes());
                out.extend_from_slice(&0u32.to_le_bytes());
                out.extend_from_slice(&crc.to_le_bytes());
                out.extend_from_slice(&dlen.to_le_bytes());
                out.extend_from_slice(&dlen.to_le_bytes());
                out.extend_from_slice(&nlen.to_le_bytes());
                out.extend_from_slice(&0u16.to_le_bytes());
                out.extend_from_slice(name.as_bytes());
                out.extend_from_slice(data);

                central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
                central.extend_from_slice(&20u16.to_le_bytes());
                central.extend_from_slice(&20u16.to_le_bytes());
                central.extend_from_slice(&0u16.to_le_bytes());
                central.extend_from_slice(&0u16.to_le_bytes());
                central.extend_from_slice(&0u32.to_le_bytes());
                central.extend_from_slice(&crc.to_le_bytes());
                central.extend_from_slice(&dlen.to_le_bytes());
                central.extend_from_slice(&dlen.to_le_bytes());
                central.extend_from_slice(&nlen.to_le_bytes());
                central.extend_from_slice(&0u16.to_le_bytes());
                central.extend_from_slice(&0u16.to_le_bytes());
                central.extend_from_slice(&0u16.to_le_bytes());
                central.extend_from_slice(&0u16.to_le_bytes());
                central.extend_from_slice(&0u32.to_le_bytes());
                central.extend_from_slice(&offset.to_le_bytes());
                central.extend_from_slice(name.as_bytes());
            }
            let cd_offset = out.len() as u32;
            let cd_len = central.len() as u32;
            out.extend_from_slice(&central);
            out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
            out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
            out.extend_from_slice(&cd_len.to_le_bytes());
            out.extend_from_slice(&cd_offset.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            std::fs::write(&corrupted, out).unwrap();
        }

        // 1. 泄露版：建立基线
        assert!(run_path(
            &mut files,
            &root.join("m0-03-pivot-hidden.xlsx"),
            "m0-03-pivot-hidden.xlsx"
        )
        .is_none());
        // 2. 修订但损坏版：不报解决，报无法比较，保留泄露基线
        let broken_note = run_path(&mut files, &corrupted, "corrupted.xlsx").unwrap();
        assert_eq!(broken_note.comparison.resolved, 0);
        assert_eq!(broken_note.comparison.still_present, 0);
        assert!(broken_note.comparison.uncomparable >= 1);
        assert_eq!(
            files.baseline.as_ref().unwrap().published_name,
            "m0-03-pivot-hidden.xlsx"
        );
        // 3. 完整干净版：对照泄露基线确认已解决
        let clean_note = run_path(
            &mut files,
            &root.join("m3-05-exact.xlsx"),
            "m3-05-exact.xlsx",
        )
        .unwrap();
        assert_eq!(clean_note.previous_name, "m0-03-pivot-hidden.xlsx");
        assert!(clean_note.comparison.resolved >= 1);
        assert_eq!(clean_note.comparison.still_present, 0);
        assert_eq!(clean_note.comparison.uncomparable, 0);
    }
}
