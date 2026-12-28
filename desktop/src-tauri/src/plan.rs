//! 只在本机展示统计口径和原表合计。预检不交付任何发布文件核验结论。
use crate::{
    fields::{Area, Choice},
    files::{Files, Keys, Side},
    results::Locale,
};
use serde::{Deserialize, Serialize};
use sheetproof_core::{
    engine::{Code, Diagnostic, Role, ScanControl},
    package::SelectedInput,
    policy::Policy,
    stats::{CountMode, Expected, Reading, Rules},
};
use std::{collections::BTreeSet, sync::Mutex};
use tauri::{State, WebviewWindow};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Draft {
    source: Area,
    fields: Vec<Choice>,
    statistics: Statistics,
}

#[derive(Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
enum Statistics {
    Skip {},
    Verify { published: Area, rules: Rules },
}

#[derive(Serialize)]
pub struct Summary {
    description: String,
    example: Option<String>,
}

fn example_for(totals: Expected, locale: Locale) -> String {
    match locale {
        Locale::Zh => {
            let mut parts = vec![
                format!("原表 {} 行", totals.audit.details),
                format!("{} 组", totals.groups.len()),
            ];
            let by_row = totals.global == Reading::NotRequested;
            for (name, value, unit) in [
                if by_row {
                    ("各组行数相加", totals.group_sum, "行")
                } else {
                    ("各组人数相加", totals.group_sum, "人")
                },
                ("全局去重", totals.global, "人"),
                ("金额合计", totals.amount, "元"),
            ] {
                match value {
                    Reading::NotRequested => (),
                    Reading::Value(n) if unit == "元" => {
                        let sign = if n < 0 { "-" } else { "" };
                        let cents = n.unsigned_abs();
                        parts.push(format!(
                            "{name} {sign}{}.{:02} 元",
                            cents / 100,
                            cents % 100
                        ));
                    }
                    Reading::Value(n) => parts.push(format!("{name} {n} {unit}")),
                    _ => parts.push(format!("{name}无法确认")),
                }
            }
            parts.join("，") + "。"
        }
        Locale::En => {
            let mut parts = vec![
                format!("Source: {} rows", totals.audit.details),
                format!("{} groups", totals.groups.len()),
            ];
            let by_row = totals.global == Reading::NotRequested;
            for (name, value, unit) in [
                if by_row {
                    ("Sum of group rows", totals.group_sum, "rows")
                } else {
                    ("Sum of group counts", totals.group_sum, "people")
                },
                ("Global distinct", totals.global, "people"),
                ("Amount total", totals.amount, "CNY"),
            ] {
                match value {
                    Reading::NotRequested => (),
                    Reading::Value(n) if unit == "CNY" => {
                        let sign = if n < 0 { "-" } else { "" };
                        let cents = n.unsigned_abs();
                        parts.push(format!(
                            "{name}: {sign}{}.{:02} CNY",
                            cents / 100,
                            cents % 100
                        ));
                    }
                    Reading::Value(n) => parts.push(format!("{name}: {n} {unit}")),
                    _ => parts.push(format!("{name}: unverifiable")),
                }
            }
            parts.join(", ") + "."
        }
    }
}

#[cfg(test)]
pub fn compile(
    source: &SelectedInput,
    published: &SelectedInput,
    draft: Draft,
) -> Result<(Policy, Summary), Code> {
    compile_localized(source, published, draft, Locale::Zh)
}

pub fn compile_localized(
    source: &SelectedInput,
    published: &SelectedInput,
    draft: Draft,
    locale: Locale,
) -> Result<(Policy, Summary), Code> {
    source.distinct_from(published)?;
    if draft.fields.is_empty() || draft.fields.len() > 16384 {
        return Err(Code::InvalidField);
    }
    let control = ScanControl::default();
    let mut columns: BTreeSet<_> = draft.fields.iter().map(|f| f.column).collect();
    let target = match draft.statistics {
        Statistics::Skip {} => None,
        Statistics::Verify {
            published: area,
            rules,
        } => {
            columns.insert(rules.source_group);
            let mut output = BTreeSet::from([rules.published_group]);
            if let Some(count) = rules.count {
                output.insert(count.published);
                if let CountMode::Distinct(key) = count.mode {
                    columns.insert(key);
                }
            }
            if let Some(money) = rules.money {
                columns.insert(money.source);
                output.insert(money.published);
            }
            let selection = area.selection(output.into_iter().collect())?;
            let binding = published
                .with_workbook(Role::Published, &control, |book, cat| {
                    book.bind_statistics(cat, selection)
                })
                .map_err(|e| e.code)?;
            Some((binding, rules))
        }
    };
    let selection = draft.source.selection(columns.into_iter().collect())?;
    let fields: Vec<_> = draft
        .fields
        .iter()
        .map(|f| (f.column, f.semantic))
        .collect();
    let err = |code| Diagnostic {
        role: Role::Source,
        code,
    };
    source
        .with_workbook(Role::Source, &control, |book, cat| {
            let binding = book.bind_range(cat, selection)?;
            let policy =
                Policy::from_bindings(&binding, &fields, target.as_ref().map(|(b, r)| (b, *r)))
                    .map_err(|_| err(Code::InvalidSelection))?;
            let plan = policy
                .plan(&binding, target.as_ref().map(|(b, _)| b))
                .map_err(|_| err(Code::InvalidSelection))?;
            let specs = policy.fields();
            let (example, index) = if policy.statistics_requested() {
                let (totals, index) = plan.expected_with_fields(book, cat, &specs)?;
                (Some(example_for(totals, locale)), index)
            } else {
                (None, book.source_fields(cat, &binding, &specs)?)
            };
            if !index.can_index() {
                return Err(err(Code::InvalidField));
            }
            let description = if locale == Locale::En {
                if policy.statistics_requested() {
                    format!(
                        "Statistics reconciliation enabled ({} restricted fields checked across the published workbook).",
                        specs.len()
                    )
                } else {
                    format!(
                        "Privacy-only check ({} restricted fields; statistics verification skipped).",
                        specs.len()
                    )
                }
            } else {
                plan.summary()
            };
            Ok((
                policy,
                Summary {
                    description,
                    example,
                },
            ))
        })
        .map_err(|e| e.code)
}

#[derive(Serialize)]
pub struct Confirmed {
    ticket: String,
    #[serde(flatten)]
    summary: Summary,
}

#[tauri::command]
pub async fn review_plan(
    window: WebviewWindow,
    state: State<'_, Mutex<Files>>,
    keys: Keys,
    draft: Draft,
    locale: Option<Locale>,
) -> Result<Confirmed, Code> {
    let locale = locale.unwrap_or_default();
    let (source, published, ticket) = {
        let mut files = state.lock().map_err(|_| Code::ReadFailed)?;
        (
            files.selected(window.label(), &keys, Side::Source)?,
            files.selected(window.label(), &keys, Side::Published)?,
            files.jobs.review()?,
        )
    };
    let (policy, summary) = tauri::async_runtime::spawn_blocking(move || {
        compile_localized(&source, &published, draft, locale)
    })
    .await
    .map_err(|_| Code::ReadFailed)??;
    let mut files = state.lock().map_err(|_| Code::ReadFailed)?;
    files.check(window.label(), &keys)?;
    files.jobs.approve(&ticket, policy)?;
    Ok(Confirmed { ticket, summary })
}

#[cfg(test)]
#[path = "plan_tests.rs"]
mod tests;
