//! 明细对明细连接预检（X2-02）。
//! - 检查双表稳定连接键的缺失、重复、类型冲突与可连接范围；
//! - 重复或缺键绝不静默 1:1 配对；无键时仅报告集合观察，不产生个人级断言；
//! - 所有对外结构体与序列化结果均不含连接键原值，仅报告受控行号与计数。
use crate::{
    engine::{Code, Diagnostic, Role},
    package::{Catalog, Workbook},
    spreadsheet::{Binding, Cell, Scalar, Styles},
};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Read, Seek},
};

const SAMPLE_LIMIT: usize = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyType {
    Text,
    Number,
    Boolean,
    Invalid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum JoinStatus {
    Trusted,
    Blocked,
    SetObservationOnly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JoinKeySpec {
    pub source_key: Option<u16>,
    pub published_key: Option<u16>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct SideKeyAudit {
    pub total_rows: u32,
    pub valid_key_rows: u32,
    pub missing_key_count: u32,
    pub missing_key_rows: Vec<u32>,
    pub duplicate_key_groups: u32,
    pub duplicate_key_rows: Vec<u32>,
    pub invalid_key_count: u32,
    pub invalid_key_rows: Vec<u32>,
    pub detected_types: BTreeSet<KeyType>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SetObservation {
    pub source_row_count: u32,
    pub published_row_count: u32,
    pub row_delta: i64,
    pub person_level_assertions_allowed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct JoinPreflight {
    pub status: JoinStatus,
    pub source: SideKeyAudit,
    pub published: SideKeyAudit,
    pub type_compatible: bool,
    pub joinable_matched_pairs: u32,
    pub source_only_rows: u32,
    pub published_only_rows: u32,
    pub set_observation: SetObservation,
}

/// 仅当预检结果为 `JoinStatus::Trusted` 时由核心构造的可信行映射（原值不对外导出）。
pub struct TrustedJoin {
    pub(crate) pairs: Vec<(u32, u32)>,
    pub(crate) source_only: Vec<u32>,
    pub(crate) published_only: Vec<u32>,
}

impl TrustedJoin {
    pub fn matched_pairs(&self) -> &[(u32, u32)] {
        &self.pairs
    }
    pub fn source_only_rows(&self) -> &[u32] {
        &self.source_only
    }
    pub fn published_only_rows(&self) -> &[u32] {
        &self.published_only
    }
}

pub struct PreflightOutcome {
    pub report: JoinPreflight,
    pub trusted: Option<TrustedJoin>,
}

pub struct JoinTable<'a, 'b, R: Read + Seek> {
    pub workbook: &'a mut Workbook<'b, R>,
    pub catalog: &'a Catalog,
    pub binding: &'a Binding,
}

fn push_sample(list: &mut Vec<u32>, row: u32) {
    if list.len() < SAMPLE_LIMIT {
        list.push(row);
    }
}

pub(crate) fn decode_cell(cell: &Cell<'_>, styles: &Styles) -> Option<(KeyType, String)> {
    match cell.scalar(styles) {
        Scalar::Blank => None,
        Scalar::Text(s) if s.trim().is_empty() => None,
        Scalar::Text(s) => Some((KeyType::Text, s.to_owned())),
        Scalar::Number(s) => Some((KeyType::Number, s.trim().to_owned())),
        Scalar::Boolean(b) => Some((KeyType::Boolean, if b { "true" } else { "false" }.into())),
        _ => Some((KeyType::Invalid, String::new())),
    }
}

struct SideExtract {
    audit: SideKeyAudit,
    key_to_row: BTreeMap<(KeyType, String), u32>,
}

fn extract_side<R: Read + Seek>(
    table: &mut JoinTable<'_, '_, R>,
    key_col: Option<u16>,
) -> Result<SideExtract, Diagnostic> {
    let role = table.workbook.role();
    let err = |code| Diagnostic { role, code };
    let rebind = if role == Role::Source {
        table.workbook.rebind(table.catalog, table.binding)?
    } else {
        table
            .workbook
            .rebind_statistics(table.catalog, table.binding)?
    };
    let part = table
        .workbook
        .sheet_map(table.catalog)?
        .sheets
        .into_iter()
        .find(|s| s.order == rebind.selection().sheet_order)
        .and_then(|s| s.part)
        .ok_or(err(Code::InvalidSelection))?;
    let styles = table.workbook.styles(table.catalog)?;
    let strings = table.workbook.string_table(table.catalog)?;
    let range = rebind.selection().data;

    let mut row_keys: BTreeMap<u32, (KeyType, String)> = BTreeMap::new();
    let mut all_present_rows: BTreeSet<u32> = BTreeSet::new();
    table
        .workbook
        .read_cells(part, &strings, |cell| {
            let p = cell.position;
            if !(range.first_row..=range.last_row).contains(&p.row)
                || !(range.first_col..=range.last_col).contains(&p.column)
            {
                return Ok(());
            }
            if let Some((kt, val)) = decode_cell(&cell, &styles) {
                all_present_rows.insert(p.row);
                if key_col == Some(p.column) {
                    row_keys.insert(p.row, (kt, val));
                }
            }
            Ok(())
        })
        .map_err(|e| err(e.code))?;

    let mut audit = SideKeyAudit {
        total_rows: all_present_rows.len() as u32,
        ..SideKeyAudit::default()
    };
    let mut key_occurrences: BTreeMap<(KeyType, String), Vec<u32>> = BTreeMap::new();

    for row in all_present_rows {
        if key_col.is_some() {
            match row_keys.remove(&row) {
                None => {
                    audit.missing_key_count += 1;
                    push_sample(&mut audit.missing_key_rows, row);
                }
                Some((KeyType::Invalid, _)) => {
                    audit.invalid_key_count += 1;
                    audit.detected_types.insert(KeyType::Invalid);
                    push_sample(&mut audit.invalid_key_rows, row);
                }
                Some((kt, val)) => {
                    audit.valid_key_rows += 1;
                    audit.detected_types.insert(kt);
                    key_occurrences.entry((kt, val)).or_default().push(row);
                }
            }
        }
    }

    let mut key_to_row = BTreeMap::new();
    for (k, rows) in key_occurrences {
        if rows.len() > 1 {
            audit.duplicate_key_groups += 1;
            for r in rows {
                push_sample(&mut audit.duplicate_key_rows, r);
            }
        } else if let Some(&only_row) = rows.first() {
            key_to_row.insert(k, only_row);
        }
    }

    Ok(SideExtract { audit, key_to_row })
}

/// 执行明细连接预检：检查双表连接键缺失、重复、非法值与类型兼容。
pub fn preflight_detail_join<RS: Read + Seek, RP: Read + Seek>(
    source: &mut JoinTable<'_, '_, RS>,
    published: &mut JoinTable<'_, '_, RP>,
    spec: JoinKeySpec,
) -> Result<PreflightOutcome, Diagnostic> {
    let src = extract_side(source, spec.source_key)?;
    let dst = extract_side(published, spec.published_key)?;

    let row_delta = i64::from(dst.audit.total_rows) - i64::from(src.audit.total_rows);
    if spec.source_key.is_none() || spec.published_key.is_none() {
        let src_rows = src.audit.total_rows;
        let dst_rows = dst.audit.total_rows;
        return Ok(PreflightOutcome {
            report: JoinPreflight {
                status: JoinStatus::SetObservationOnly,
                source: src.audit,
                published: dst.audit,
                type_compatible: false,
                joinable_matched_pairs: 0,
                source_only_rows: 0,
                published_only_rows: 0,
                set_observation: SetObservation {
                    source_row_count: src_rows,
                    published_row_count: dst_rows,
                    row_delta,
                    person_level_assertions_allowed: false,
                },
            },
            trusted: None,
        });
    }

    let type_compatible = src.audit.detected_types.len() == 1
        && dst.audit.detected_types.len() == 1
        && src.audit.detected_types == dst.audit.detected_types
        && !src.audit.detected_types.contains(&KeyType::Invalid);

    let has_blocker = !type_compatible
        || src.audit.missing_key_count > 0
        || dst.audit.missing_key_count > 0
        || src.audit.duplicate_key_groups > 0
        || dst.audit.duplicate_key_groups > 0
        || src.audit.invalid_key_count > 0
        || dst.audit.invalid_key_count > 0
        || src.audit.total_rows == 0
        || dst.audit.total_rows == 0;

    let mut pairs = Vec::new();
    let mut source_only = Vec::new();
    let mut published_only = Vec::new();
    if type_compatible {
        for (k, &s_row) in &src.key_to_row {
            if let Some(&p_row) = dst.key_to_row.get(k) {
                pairs.push((s_row, p_row));
            } else {
                source_only.push(s_row);
            }
        }
        for (k, &p_row) in &dst.key_to_row {
            if !src.key_to_row.contains_key(k) {
                published_only.push(p_row);
            }
        }
    }

    let status = if has_blocker {
        JoinStatus::Blocked
    } else {
        JoinStatus::Trusted
    };
    let src_rows = src.audit.total_rows;
    let dst_rows = dst.audit.total_rows;
    let report = JoinPreflight {
        status,
        source: src.audit,
        published: dst.audit,
        type_compatible,
        joinable_matched_pairs: pairs.len() as u32,
        source_only_rows: source_only.len() as u32,
        published_only_rows: published_only.len() as u32,
        set_observation: SetObservation {
            source_row_count: src_rows,
            published_row_count: dst_rows,
            row_delta,
            person_level_assertions_allowed: status == JoinStatus::Trusted,
        },
    };
    let trusted = (status == JoinStatus::Trusted).then_some(TrustedJoin {
        pairs,
        source_only,
        published_only,
    });
    Ok(PreflightOutcome { report, trusted })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColumnPair {
    pub source_column: u16,
    pub published_column: u16,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ColumnSubstitutionIssues {
    pub source_column: u16,
    pub published_column: u16,
    pub unchanged_count: u32,
    pub unchanged_pairs: Vec<(u32, u32)>,
    pub multi_substitution_groups: u32,
    pub multi_substitution_rows: Vec<(u32, u32)>,
    pub collision_groups: u32,
    pub collision_rows: Vec<(u32, u32)>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SubstitutionReport {
    pub matched_pair_count: u32,
    pub deleted_row_count: u32,
    pub deleted_source_rows: Vec<u32>,
    pub added_row_count: u32,
    pub added_published_rows: Vec<u32>,
    pub columns: Vec<ColumnSubstitutionIssues>,
    pub consistent: bool,
}

fn read_column_values<R: Read + Seek>(
    table: &mut JoinTable<'_, '_, R>,
    cols: &BTreeSet<u16>,
) -> Result<BTreeMap<u32, BTreeMap<u16, String>>, Diagnostic> {
    let role = table.workbook.role();
    let err = |code| Diagnostic { role, code };
    let rebind = if role == Role::Source {
        table.workbook.rebind(table.catalog, table.binding)?
    } else {
        table
            .workbook
            .rebind_statistics(table.catalog, table.binding)?
    };
    let part = table
        .workbook
        .sheet_map(table.catalog)?
        .sheets
        .into_iter()
        .find(|s| s.order == rebind.selection().sheet_order)
        .and_then(|s| s.part)
        .ok_or(err(Code::InvalidSelection))?;
    let styles = table.workbook.styles(table.catalog)?;
    let strings = table.workbook.string_table(table.catalog)?;
    let range = rebind.selection().data;
    let mut rows: BTreeMap<u32, BTreeMap<u16, String>> = BTreeMap::new();
    table
        .workbook
        .read_cells(part, &strings, |cell| {
            let p = cell.position;
            if !(range.first_row..=range.last_row).contains(&p.row) || !cols.contains(&p.column) {
                return Ok(());
            }
            if let Some((_, val)) = decode_cell(&cell, &styles) {
                rows.entry(p.row).or_default().insert(p.column, val);
            }
            Ok(())
        })
        .map_err(|e| err(e.code))?;
    Ok(rows)
}

/// 在已通过预检的 `TrustedJoin` 上检查五类明细替换一致性问题（X2-03）：
/// 删行、增行、未变原值、同值多替换与不同值碰撞。
///
/// 结论完全不受行顺序影响，且对外仅输出受控行号与计数，绝不含键或字段原值。
pub fn check_substitution_consistency<RS: Read + Seek, RP: Read + Seek>(
    trusted: &TrustedJoin,
    source: &mut JoinTable<'_, '_, RS>,
    published: &mut JoinTable<'_, '_, RP>,
    columns: &[ColumnPair],
) -> Result<SubstitutionReport, Diagnostic> {
    let src_cols: BTreeSet<u16> = columns.iter().map(|c| c.source_column).collect();
    let dst_cols: BTreeSet<u16> = columns.iter().map(|c| c.published_column).collect();
    let src_vals = read_column_values(source, &src_cols)?;
    let dst_vals = read_column_values(published, &dst_cols)?;

    let mut deleted_source_rows = trusted.source_only.clone();
    deleted_source_rows.sort_unstable();
    let deleted_row_count = deleted_source_rows.len() as u32;
    deleted_source_rows.truncate(SAMPLE_LIMIT);

    let mut added_published_rows = trusted.published_only.clone();
    added_published_rows.sort_unstable();
    let added_row_count = added_published_rows.len() as u32;
    added_published_rows.truncate(SAMPLE_LIMIT);

    let mut col_reports = Vec::with_capacity(columns.len());
    let mut any_col_issue = false;

    for pair in columns {
        let mut issue = ColumnSubstitutionIssues {
            source_column: pair.source_column,
            published_column: pair.published_column,
            ..ColumnSubstitutionIssues::default()
        };
        type ValueMap<'a> = BTreeMap<&'a str, (BTreeSet<&'a str>, Vec<(u32, u32)>)>;
        let mut src_to_dst: ValueMap<'_> = BTreeMap::new();
        let mut dst_to_src: ValueMap<'_> = BTreeMap::new();

        for &(s_row, p_row) in &trusted.pairs {
            let s_val = src_vals
                .get(&s_row)
                .and_then(|m| m.get(&pair.source_column))
                .map(String::as_str);
            let p_val = dst_vals
                .get(&p_row)
                .and_then(|m| m.get(&pair.published_column))
                .map(String::as_str);
            let (Some(sv), Some(pv)) = (s_val, p_val) else {
                continue;
            };
            if sv == pv {
                issue.unchanged_count += 1;
                if issue.unchanged_pairs.len() < SAMPLE_LIMIT {
                    issue.unchanged_pairs.push((s_row, p_row));
                }
            }
            let forward = src_to_dst.entry(sv).or_default();
            forward.0.insert(pv);
            forward.1.push((s_row, p_row));

            let reverse = dst_to_src.entry(pv).or_default();
            reverse.0.insert(sv);
            reverse.1.push((s_row, p_row));
        }

        for (_, (targets, rows)) in src_to_dst {
            if targets.len() > 1 {
                issue.multi_substitution_groups += 1;
                for r in rows {
                    if issue.multi_substitution_rows.len() < SAMPLE_LIMIT {
                        issue.multi_substitution_rows.push(r);
                    }
                }
            }
        }
        for (_, (sources, rows)) in dst_to_src {
            if sources.len() > 1 {
                issue.collision_groups += 1;
                for r in rows {
                    if issue.collision_rows.len() < SAMPLE_LIMIT {
                        issue.collision_rows.push(r);
                    }
                }
            }
        }

        if issue.unchanged_count > 0
            || issue.multi_substitution_groups > 0
            || issue.collision_groups > 0
        {
            any_col_issue = true;
        }
        col_reports.push(issue);
    }

    let consistent = deleted_row_count == 0 && added_row_count == 0 && !any_col_issue;
    Ok(SubstitutionReport {
        matched_pair_count: trusted.pairs.len() as u32,
        deleted_row_count,
        deleted_source_rows,
        added_row_count,
        added_published_rows,
        columns: col_reports,
        consistent,
    })
}
