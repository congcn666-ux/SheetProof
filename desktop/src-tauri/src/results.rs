//! 当前窗口的本地结果。工作表和组名只作文本展示，不用于摘要导出。
use crate::{
    files::{Files, Keys},
    recheck::RecheckNote,
};
use serde::{Deserialize, Serialize};
use sheetproof_core::{
    engine::{CheckReport, Code, Coverage, Decision, Execution, Privacy, Role, Statistics},
    privacy::{ObjectKind, PartState, PrivacyRule, Unit as PrivacyUnit},
    report::{Page, StatEvidence, StatLocation},
    stats::{Comparison, GroupStatus, Reading, State, Unit},
};
use std::sync::{Arc, Mutex};
use tauri::WebviewWindow;

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Locale {
    #[default]
    Zh,
    En,
}

#[derive(Clone, Serialize)]
pub struct Results {
    message: &'static str,
    decision: Decision,
    execution: Execution,
    privacy: Privacy,
    statistics: Statistics,
    coverage: Coverage,
    scope: String,
    totals: Vec<String>,
    matches: Section,
    differences: Section,
    gaps: Section,
    recheck: Option<RecheckNote>,
}
#[derive(Clone, Serialize)]
struct Section {
    total: usize,
    items: Vec<Item>,
}
#[derive(Clone, Serialize)]
struct Item {
    kind: &'static str,
    name: String,
    lines: Vec<String>,
    advice: &'static str,
}
fn section<T>(page: Page<T>, f: impl Fn(T) -> Item) -> Section {
    Section {
        total: page.total,
        items: page.items.into_iter().map(f).collect(),
    }
}

#[cfg(test)]
fn reading(r: Option<Reading>, unit: Unit) -> String {
    reading_for(r, unit, Locale::Zh)
}
fn reading_for(r: Option<Reading>, unit: Unit, locale: Locale) -> String {
    let Some(Reading::Value(n) | Reading::Observed(n)) = r else {
        return match locale {
            Locale::Zh => "无法确认".into(),
            Locale::En => "Unverifiable".into(),
        };
    };
    match (locale, unit) {
        (Locale::Zh, Unit::People) => format!("{n} 人"),
        (Locale::Zh, Unit::Rows) => format!("{n} 行"),
        (Locale::Zh, Unit::Fen) => {
            let sign = if n < 0 { "−" } else { "" };
            let v = n.unsigned_abs();
            format!("{sign}{}.{:02} 元", v / 100, v % 100)
        }
        (Locale::En, Unit::People) => {
            if n == 1 {
                "1 person".into()
            } else {
                format!("{n} people")
            }
        }
        (Locale::En, Unit::Rows) => {
            if n == 1 {
                "1 row".into()
            } else {
                format!("{n} rows")
            }
        }
        (Locale::En, Unit::Fen) => {
            let sign = if n < 0 { "−" } else { "" };
            let v = n.unsigned_abs();
            format!("{sign}{}.{:02} CNY", v / 100, v % 100)
        }
    }
}
fn metric_for(m: Comparison, internal: bool, locale: Locale) -> String {
    match locale {
        Locale::Zh => {
            let (from, to) = if internal {
                ("发布表各组之和", "总计行")
            } else {
                ("原表", "发布表")
            };
            let delta = m
                .signed_delta()
                .map(|d| format!("，差额 {d}"))
                .unwrap_or_default();
            format!(
                "{from} {}，{to} {}{delta}",
                reading_for(m.expected, m.unit, locale),
                reading_for(m.actual, m.unit, locale)
            )
        }
        Locale::En => {
            let (from, to) = if internal {
                ("Sum of published groups", "Declared total")
            } else {
                ("Source", "Published")
            };
            let delta = m
                .signed_delta()
                .map(|d| format!(", delta {d}"))
                .unwrap_or_default();
            format!(
                "{from}: {}, {to}: {}{delta}",
                reading_for(m.expected, m.unit, locale),
                reading_for(m.actual, m.unit, locale)
            )
        }
    }
}
#[cfg(test)]
fn object(k: ObjectKind) -> &'static str {
    object_for(k, Locale::Zh)
}
fn object_for(k: ObjectKind, locale: Locale) -> &'static str {
    match (locale, k) {
        (Locale::Zh, ObjectKind::Image) => "图片文字未检查",
        (Locale::Zh, ObjectKind::Drawing) => "绘图对象",
        (Locale::Zh, ObjectKind::Chart) => "图表",
        (Locale::Zh, ObjectKind::ThreadedComment) => "新式批注",
        (Locale::Zh, ObjectKind::Person) => "人员信息",
        (Locale::Zh, ObjectKind::Connection) => "数据连接",
        (Locale::Zh, ObjectKind::ExternalLink) => "外部链接",
        (Locale::Zh, ObjectKind::Model) => "数据模型",
        (Locale::Zh, ObjectKind::Embedding) => "嵌入对象",
        (Locale::Zh, ObjectKind::CustomXml) => "自定义 XML",
        (Locale::Zh, ObjectKind::Extension) => "扩展内容",
        (Locale::Zh, ObjectKind::Unknown) => "未知对象",
        (Locale::En, ObjectKind::Image) => "Image text not scanned",
        (Locale::En, ObjectKind::Drawing) => "Drawing object",
        (Locale::En, ObjectKind::Chart) => "Chart",
        (Locale::En, ObjectKind::ThreadedComment) => "Threaded comment",
        (Locale::En, ObjectKind::Person) => "Person metadata",
        (Locale::En, ObjectKind::Connection) => "Data connection",
        (Locale::En, ObjectKind::ExternalLink) => "External link",
        (Locale::En, ObjectKind::Model) => "Data model",
        (Locale::En, ObjectKind::Embedding) => "Embedded object",
        (Locale::En, ObjectKind::CustomXml) => "Custom XML",
        (Locale::En, ObjectKind::Extension) => "Extension part",
        (Locale::En, ObjectKind::Unknown) => "Unknown object",
    }
}

fn privacy_unit_label(u: PrivacyUnit, locale: Locale) -> &'static str {
    match locale {
        Locale::Zh => u.label(),
        Locale::En => match u {
            PrivacyUnit::Cell => "cells",
            PrivacyUnit::UnusedString => "unused shared strings",
            PrivacyUnit::UnknownString => "strings with unknown reference state",
            PrivacyUnit::DictionaryItem => "dictionary items",
            PrivacyUnit::Record => "cache records",
            PrivacyUnit::Text => "text locations",
        },
    }
}

fn decision_message(decision: Decision, execution: Execution, locale: Locale) -> &'static str {
    match locale {
        Locale::Zh => match decision {
            Decision::Retry => "未完成，请重新检查",
            Decision::Fix if execution == Execution::Partial => "建议修改后再发布，仍有内容未核验",
            Decision::Fix => "建议修改后再发布",
            Decision::Review => "需要人工复核",
            Decision::Clear => "所选范围内未发现问题",
            Decision::PrivacyOnly => "所选禁发字段未发现匹配，统计未核对",
        },
        Locale::En => match decision {
            Decision::Retry => "Verification incomplete — please retry",
            Decision::Fix if execution == Execution::Partial => {
                "Fix before publishing (some content remains unverified)"
            }
            Decision::Fix => "Issues found — fix before publishing",
            Decision::Review => "Manual review required",
            Decision::Clear => "No issues found within selected scope",
            Decision::PrivacyOnly => "No privacy matches found (statistics skipped)",
        },
    }
}

pub(crate) fn translate_advice(advice: &'static str, locale: Locale) -> &'static str {
    if locale == Locale::Zh {
        return advice;
    }
    match advice {
        "检查对应工作表和隐藏行列，仅保留获准公开的内容，另存后复查。" => {
            "Inspect the worksheet and hidden rows/columns, keep only approved public data, save a clean copy, and re-verify."
        }
        "在空白工作簿重建需要的内容，复查未引用的共享字符串。" => {
            "Rebuild the public tables in a fresh blank workbook to drop unreferenced shared strings, then re-verify."
        }
        "在空白工作簿仅粘贴汇总值，避免复制透视对象和数据源。" => {
            "Paste values only into a fresh blank workbook without copying pivot tables or source caches."
        }
        "核对标注的文本位置，在副本中清理后复查。" => {
            "Review the flagged text locations, remove sensitive content in a clean copy, and re-verify."
        }
        "对照可信业务记录核实匹配原因，不能仅凭同值认定人员身份。" => {
            "Cross-check against trusted records to confirm why values match; identical short or normalized values alone do not prove identity."
        }
        "核对明细范围、分组键和总计行位置，拆分合并的关键单元格。" => {
            "Verify detail range, group keys, and total row placement; unmerge any key cells."
        }
        "核对分组键和范围，确认公示区每组恰好一行。" => {
            "Check group keys and range to ensure each group appears on exactly one published row."
        }
        "复核人数口径、去重列和隐藏行的纳入规则。" => {
            "Review headcount mode, deduplication key column, and hidden-row inclusion rules."
        }
        "复核金额单位和每条获奖记录，按分重新累加。" => {
            "Check currency units and each source record, recalculating exact totals in minor units."
        }
        "分别核对原表重算值、公示分组合计和总计行。" => {
            "Compare recalculated source totals, sum of published groups, and the declared total row."
        }
        "保存值仅供观察。请在可信环境核实公式重算和透视刷新状态。" => {
            "Cached values are observation-only. Recalculate formulas and refresh pivot tables in a trusted environment."
        }
        "核对空值、合并区域、金额精度及缓存是否缺失。" => {
            "Check blank values, merged ranges, numeric precision, and missing cached values."
        }
        "检查原表字段质量、数值精度与公式保存值。" => {
            "Check source column quality, numeric precision risk, and formula cached values."
        }
        "请在可信环境人工检查对象及其关联内容。" => {
            "Manually inspect this object and its linked content in a trusted environment."
        }
        "核对部件读取和引用关系，重建可读取的副本后复查。" => {
            "Inspect unreadable parts or broken links, rebuild a clean readable copy, and re-verify."
        }
        other => other,
    }
}

const SIZE: usize = 10;
pub fn render(check: &CheckReport, offsets: [usize; 3], recheck: Option<RecheckNote>) -> Results {
    render_localized(check, offsets, recheck, Locale::Zh)
}
pub fn render_localized(
    check: &CheckReport,
    [privacy, stats, gaps]: [usize; 3],
    recheck: Option<RecheckNote>,
    locale: Locale,
) -> Results {
    let a = check.assessment();
    let field = |id| match locale {
        Locale::Zh => format!("字段 {id} · {}", check.labels.field(id).unwrap_or("未命名")),
        Locale::En => format!(
            "Field {id} · {}",
            check.labels.field(id).unwrap_or("Untitled")
        ),
    };
    let matches = section(check.privacy.local().findings(privacy, SIZE), |f| {
        let kind = match (locale, f.rule) {
            (Locale::Zh, PrivacyRule::Cell) => "高风险 · 工作表",
            (Locale::Zh, PrivacyRule::Pivot) => "高风险 · 透视缓存",
            (Locale::Zh, PrivacyRule::Strings) => "高风险 · 共享字符串",
            (Locale::Zh, PrivacyRule::Text) => "高风险 · 文本",
            (Locale::Zh, PrivacyRule::Review) => "疑似匹配 · 需复核",
            (Locale::En, PrivacyRule::Cell) => "High Risk · Worksheet",
            (Locale::En, PrivacyRule::Pivot) => "High Risk · Pivot Cache",
            (Locale::En, PrivacyRule::Strings) => "High Risk · Shared Strings",
            (Locale::En, PrivacyRule::Text) => "High Risk · Embedded Text",
            (Locale::En, PrivacyRule::Review) => "Suspected Match · Review",
        };
        let lines = f
            .evidence
            .iter()
            .map(|e| match locale {
                Locale::Zh => {
                    let at_least = if e.lower_bound { "至少 " } else { "" };
                    format!(
                        "{at_least}{} 个{}，{at_least}{} 个不同值",
                        e.positions,
                        e.unit.label(),
                        e.distinct
                    )
                }
                Locale::En => {
                    let at_least = if e.lower_bound { "At least " } else { "" };
                    format!(
                        "{at_least}{} {}, {at_least}{} distinct values",
                        e.positions,
                        privacy_unit_label(e.unit, locale),
                        e.distinct
                    )
                }
            })
            .collect();
        Item {
            kind,
            name: field(f.field),
            lines,
            advice: translate_advice(f.advice, locale),
        }
    });
    let mut totals = Vec::new();
    let differences = if let Ok(Some(r)) = &check.statistics {
        let t = r.totals();
        let total_pairs = match locale {
            Locale::Zh => [("分组合计", t.sums), ("总计行", t.declared)],
            Locale::En => [("Group sums", t.sums), ("Declared total", t.declared)],
        };
        for (label, pair) in total_pairs {
            for m in [pair.count, pair.amount] {
                if m.state == State::Equal {
                    match locale {
                        Locale::Zh => totals.push(format!(
                            "{label}一致 · {}",
                            reading_for(m.actual, m.unit, locale)
                        )),
                        Locale::En => totals.push(format!(
                            "{label} matched · {}",
                            reading_for(m.actual, m.unit, locale)
                        )),
                    }
                }
            }
        }
        section(r.issues(stats, SIZE), |issue| {
            let name = match (locale, issue.location) {
                (Locale::Zh, StatLocation::Group { ordinal, name }) => {
                    format!("第 {ordinal} 组 · {name}")
                }
                (Locale::Zh, StatLocation::GroupSums) => "分组合计".into(),
                (Locale::Zh, StatLocation::Declared) => "总计行".into(),
                (Locale::Zh, StatLocation::Internal) => "发布表内部合计".into(),
                (Locale::Zh, StatLocation::Rows(Role::Source)) => "原表明细".into(),
                (Locale::Zh, StatLocation::Rows(Role::Published)) => "发布表明细".into(),
                (Locale::En, StatLocation::Group { ordinal, name }) => {
                    format!("Group #{ordinal} · {name}")
                }
                (Locale::En, StatLocation::GroupSums) => "Group Sums".into(),
                (Locale::En, StatLocation::Declared) => "Declared Total Row".into(),
                (Locale::En, StatLocation::Internal) => "Published Internal Sum".into(),
                (Locale::En, StatLocation::Rows(Role::Source)) => "Source Rows".into(),
                (Locale::En, StatLocation::Rows(Role::Published)) => "Published Rows".into(),
            };
            let (kind, line) = match issue.evidence {
                StatEvidence::Metric(m) => (
                    match (locale, m.state) {
                        (Locale::Zh, State::Different(_)) => "统计差异",
                        (Locale::Zh, State::Observation(_)) => "仅供观察 · 保存值",
                        (Locale::Zh, _) => "无法核验",
                        (Locale::En, State::Different(_)) => "Statistical Difference",
                        (Locale::En, State::Observation(_)) => "Observation Only · Cached",
                        (Locale::En, _) => "Unverifiable",
                    },
                    metric_for(m, matches!(issue.location, StatLocation::Internal), locale),
                ),
                StatEvidence::Group(status) => match locale {
                    Locale::Zh => (
                        "分组异常",
                        match status {
                            GroupStatus::Extra => "发布表多出该组".into(),
                            GroupStatus::Missing => "发布表缺少该组".into(),
                            GroupStatus::Duplicate => {
                                format!("发布表重复出现，共 {} 行", issue.published_row_count)
                            }
                            _ => "分组无法确认".into(),
                        },
                    ),
                    Locale::En => (
                        "Group Issue",
                        match status {
                            GroupStatus::Extra => "Unexpected extra group in published file".into(),
                            GroupStatus::Missing => "Group missing from published file".into(),
                            GroupStatus::Duplicate => format!(
                                "Duplicate group in published file ({} rows)",
                                issue.published_row_count
                            ),
                            _ => "Group cannot be verified".into(),
                        },
                    ),
                },
                StatEvidence::Rows(_, p) => match locale {
                    Locale::Zh => ("无法核验", format!("涉及 {} 行", p.count)),
                    Locale::En => ("Unverifiable", format!("Affects {} rows", p.count)),
                },
            };
            Item {
                kind,
                name,
                lines: vec![line],
                advice: translate_advice(issue.advice, locale),
            }
        })
    } else {
        Section {
            total: 0,
            items: vec![],
        }
    };
    let gaps = section(check.privacy.coverage_issues(gaps, SIZE), |g| {
        let kind = match (locale, g.part.map(|p| p.state)) {
            (_, Some(PartState::Review(k))) => object_for(k, locale),
            (Locale::Zh, Some(PartState::Failed(_))) => "读取失败",
            (Locale::Zh, _) => "未完整核验",
            (Locale::En, Some(PartState::Failed(_))) => "Read Failed",
            (Locale::En, _) => "Incomplete Verification",
        };
        let name = match (g.field, g.part) {
            (Some(id), _) => field(id),
            (_, Some(p)) => {
                let sheet = p
                    .sheet
                    .and_then(|s| check.labels.sheet(s))
                    .or_else(|| check.labels.sheet(p.part));
                match locale {
                    Locale::Zh => format!(
                        "{} · 部件 {}",
                        sheet.map_or("发布文件", |s| s.name.as_str()),
                        p.part
                    ),
                    Locale::En => format!(
                        "{} · Part {}",
                        sheet.map_or("Published file", |s| s.name.as_str()),
                        p.part
                    ),
                }
            }
            _ => match locale {
                Locale::Zh => "发布文件".into(),
                Locale::En => "Published file".into(),
            },
        };
        Item {
            kind,
            name,
            lines: vec![],
            advice: translate_advice(g.advice, locale),
        }
    });
    let scope = if locale == Locale::En && check.labels.statistics == "统计未请求" {
        "Statistics verification skipped".into()
    } else {
        check.labels.statistics.clone()
    };
    Results {
        message: decision_message(a.decision, a.execution, locale),
        decision: a.decision,
        execution: a.execution,
        privacy: a.privacy,
        statistics: a.statistics,
        coverage: a.coverage,
        scope,
        totals,
        matches,
        differences,
        gaps,
        recheck: recheck.map(|note| note.localized(locale)),
    }
}

pub async fn read<T: Send + 'static>(
    state: &Mutex<Files>,
    window: &str,
    keys: Keys,
    id: String,
    build: impl FnOnce(&CheckReport) -> Result<T, Code> + Send + 'static,
) -> Result<T, Code> {
    let current = || -> Result<Arc<CheckReport>, Code> {
        let files = state.lock().map_err(|_| Code::ReadFailed)?;
        files.check(window, &keys)?;
        files.jobs.report(&id)
    };
    let report = current()?;
    let result = tauri::async_runtime::spawn_blocking(move || build(&report))
        .await
        .map_err(|_| Code::ReadFailed)??;
    current()?;
    Ok(result)
}

#[tauri::command]
pub async fn result_page(
    window: WebviewWindow,
    state: tauri::State<'_, Mutex<Files>>,
    keys: Keys,
    id: String,
    offsets: [usize; 3],
    locale: Option<Locale>,
) -> Result<Results, Code> {
    let locale = locale.unwrap_or_default();
    let recheck = {
        let files = state.lock().map_err(|_| Code::ReadFailed)?;
        files.check(window.label(), &keys)?;
        files.jobs.recheck(&id)?
    };
    read(&state, window.label(), keys, id, move |r| {
        Ok(render_localized(r, offsets, recheck, locale))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_decimals_and_unknown_values() {
        assert_eq!(reading(Some(Reading::Value(-1)), Unit::Fen), "−0.01 元");
        assert_eq!(
            reading(Some(Reading::Value(9007199254740993)), Unit::Fen),
            "90071992547409.93 元"
        );
        assert_eq!(reading(None, Unit::People), "无法确认");
        assert_eq!(object(ObjectKind::Image), "图片文字未检查");
        assert_eq!(
            reading_for(Some(Reading::Value(15030)), Unit::Fen, Locale::En),
            "150.30 CNY"
        );
        assert_eq!(
            reading_for(Some(Reading::Value(2)), Unit::People, Locale::En),
            "2 people"
        );
        assert_eq!(
            object_for(ObjectKind::Image, Locale::En),
            "Image text not scanned"
        );
    }
}
