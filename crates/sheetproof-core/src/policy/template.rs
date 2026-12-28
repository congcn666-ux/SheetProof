//! 规则模板预览、往返校验与受控列重绑（X1-01）。
//! 模板仅基于已校验的 Policy 构造，绝不保存原表单元格值或本机文件路径。
use super::{Area, Document, Field, Policy, PolicyError, Statistics, Verification};
use crate::{
    engine::{Code, Diagnostic, Role, ScanControl},
    package::{Catalog, Workbook},
    privacy::Semantic,
    spreadsheet::{column_letter, Binding, CellRange, Selection},
    stats::{Count, CountMode, Money},
};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Read, Seek},
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TemplateAreaSummary {
    pub sheet_order: u32,
    pub sheet_name: String,
    pub header_row: u32,
    pub data: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TemplateFieldSummary {
    pub column: u16,
    pub letter: String,
    pub title: String,
    pub semantic: Semantic,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TemplatePreview {
    pub policy_version: u32,
    pub normalization_version: u32,
    pub source: TemplateAreaSummary,
    pub fields: Vec<TemplateFieldSummary>,
    pub statistics_requested: bool,
    pub published: Option<TemplateAreaSummary>,
    pub json: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ShiftKind {
    ColumnMoved,
    SheetMoved,
    RangeChanged,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TemplateShift {
    pub role: Role,
    pub kind: ShiftKind,
    pub title: Option<String>,
    pub from_column: Option<u16>,
    pub to_column: Option<u16>,
    pub from_letter: Option<String>,
    pub to_letter: Option<String>,
    pub from_range: Option<String>,
    pub to_range: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictKind {
    SheetMissing,
    HeaderMissing,
    HeaderAmbiguous,
    EmptyField,
    InvalidMerge,
    RangeInvalid,
    StatisticsInvalid,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TemplateConflict {
    pub role: Role,
    pub code: ConflictKind,
    pub title: Option<String>,
}

/// 发生列移动或范围变更时的候选重绑方案，必须显式调用 `confirm()` 才可生效。
pub struct TemplateRebind {
    shifts: Vec<TemplateShift>,
    preview: TemplatePreview,
    candidate: Policy,
}

impl TemplateRebind {
    pub fn shifts(&self) -> &[TemplateShift] {
        &self.shifts
    }

    pub fn preview(&self) -> &TemplatePreview {
        &self.preview
    }

    pub fn confirm(self) -> Result<Policy, PolicyError> {
        let bytes = self.candidate.to_json()?;
        Policy::parse(&bytes)
    }
}

pub enum TemplateEvaluation {
    Exact(Policy),
    NeedsConfirmation(TemplateRebind),
    Conflict(Vec<TemplateConflict>),
}

fn summarize_area(area: &Area) -> TemplateAreaSummary {
    TemplateAreaSummary {
        sheet_order: area.sheet_order,
        sheet_name: area.sheet_name.clone(),
        header_row: area.header_row,
        data: area.data.clone(),
    }
}

struct RemappedArea {
    binding: Binding,
    col_map: BTreeMap<u16, u16>,
    shifts: Vec<TemplateShift>,
}

fn remap_area<R: Read + Seek>(
    wb: &mut Workbook<'_, R>,
    cat: &Catalog,
    template_area: &Area,
    required_cols: &[u16],
    statistics: bool,
) -> Result<Result<RemappedArea, Vec<TemplateConflict>>, Diagnostic> {
    let role = wb.role();
    let sheets = wb.sheet_map(cat)?;
    let matched_sheet = sheets
        .sheets
        .iter()
        .find(|s| s.sheet_id == template_area.sheet_id && s.name == template_area.sheet_name)
        .or_else(|| {
            let by_name: Vec<_> = sheets
                .sheets
                .iter()
                .filter(|s| s.name == template_area.sheet_name)
                .collect();
            (by_name.len() == 1).then(|| by_name[0])
        });
    let Some(sheet) = matched_sheet else {
        return Ok(Err(vec![TemplateConflict {
            role,
            code: ConflictKind::SheetMissing,
            title: Some(template_area.sheet_name.clone()),
        }]));
    };
    let Some(part) = sheet.part else {
        return Ok(Err(vec![TemplateConflict {
            role,
            code: ConflictKind::SheetMissing,
            title: Some(template_area.sheet_name.clone()),
        }]));
    };
    let strings = wb.string_table(cat)?;
    let probe = match wb.probe_headers(part, &strings, Some(template_area.header_row)) {
        Ok(p) => p,
        Err(e) if matches!(e.code, Code::Cancelled | Code::Timeout | Code::InputChanged) => {
            return Err(Diagnostic { role, code: e.code });
        }
        Err(_) => {
            return Ok(Err(vec![TemplateConflict {
                role,
                code: ConflictKind::HeaderMissing,
                title: None,
            }]));
        }
    };
    let Some(candidate) = probe
        .candidates
        .iter()
        .find(|c| c.row == template_area.header_row)
    else {
        return Ok(Err(vec![TemplateConflict {
            role,
            code: ConflictKind::HeaderMissing,
            title: None,
        }]));
    };
    let expected_titles: BTreeMap<u16, &str> = template_area
        .headers
        .iter()
        .map(|h| (h.column, h.title.as_str()))
        .collect();
    let mut conflicts = Vec::new();
    let mut col_map = BTreeMap::new();
    let mut shifts = Vec::new();
    for &old_col in required_cols {
        let Some(&expected_title) = expected_titles.get(&old_col) else {
            conflicts.push(TemplateConflict {
                role,
                code: ConflictKind::HeaderMissing,
                title: None,
            });
            continue;
        };
        let hits: Vec<u16> = candidate
            .columns
            .iter()
            .filter(|c| c.title.as_deref() == Some(expected_title))
            .map(|c| c.index)
            .collect();
        match hits.as_slice() {
            [] => conflicts.push(TemplateConflict {
                role,
                code: ConflictKind::HeaderMissing,
                title: Some(expected_title.to_owned()),
            }),
            [new_col] => {
                col_map.insert(old_col, *new_col);
                if *new_col != old_col {
                    shifts.push(TemplateShift {
                        role,
                        kind: ShiftKind::ColumnMoved,
                        title: Some(expected_title.to_owned()),
                        from_column: Some(old_col),
                        to_column: Some(*new_col),
                        from_letter: column_letter(old_col),
                        to_letter: column_letter(*new_col),
                        from_range: None,
                        to_range: None,
                    });
                }
            }
            _ => conflicts.push(TemplateConflict {
                role,
                code: ConflictKind::HeaderAmbiguous,
                title: Some(expected_title.to_owned()),
            }),
        }
    }
    if !conflicts.is_empty() {
        return Ok(Err(conflicts));
    }
    let old_range = match template_area.range() {
        Ok(r) => r,
        Err(_) => {
            return Ok(Err(vec![TemplateConflict {
                role,
                code: ConflictKind::RangeInvalid,
                title: None,
            }]));
        }
    };
    let mapped_cols: Vec<u16> = col_map.values().copied().collect();
    let min_col = mapped_cols
        .iter()
        .copied()
        .min()
        .unwrap_or(old_range.first_col);
    let max_col = mapped_cols
        .iter()
        .copied()
        .max()
        .unwrap_or(old_range.last_col);
    let (bounds_first, bounds_last) = probe
        .summary
        .bounds
        .map(|b| (b.first_col, b.last_col))
        .unwrap_or((old_range.first_col, old_range.last_col));
    let new_range = CellRange {
        first_row: old_range.first_row,
        last_row: old_range.last_row,
        first_col: old_range.first_col.min(min_col).min(bounds_first),
        last_col: old_range.last_col.max(max_col).max(bounds_last),
    };
    let new_data_text = format!(
        "{}{}:{}{}",
        column_letter(new_range.first_col).unwrap_or_default(),
        new_range.first_row,
        column_letter(new_range.last_col).unwrap_or_default(),
        new_range.last_row
    );
    if sheet.order != template_area.sheet_order {
        shifts.push(TemplateShift {
            role,
            kind: ShiftKind::SheetMoved,
            title: Some(sheet.name.clone()),
            from_column: None,
            to_column: None,
            from_letter: None,
            to_letter: None,
            from_range: Some(format!("sheet#{}", template_area.sheet_order)),
            to_range: Some(format!("sheet#{}", sheet.order)),
        });
    }
    if new_data_text != template_area.data {
        shifts.push(TemplateShift {
            role,
            kind: ShiftKind::RangeChanged,
            title: Some(sheet.name.clone()),
            from_column: None,
            to_column: None,
            from_letter: None,
            to_letter: None,
            from_range: Some(template_area.data.clone()),
            to_range: Some(new_data_text),
        });
    }
    let selection = Selection {
        sheet_order: sheet.order,
        header_row: template_area.header_row,
        data: new_range,
        columns: col_map
            .values()
            .copied()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect(),
    };
    let bind_res = if statistics {
        wb.bind_statistics(cat, selection)
    } else {
        wb.bind_range(cat, selection)
    };
    let binding = match bind_res {
        Ok(b) => b,
        Err(e) if matches!(e.code, Code::Cancelled | Code::Timeout | Code::InputChanged) => {
            return Err(e);
        }
        Err(e) => {
            let code = match e.code {
                Code::InvalidMerge => ConflictKind::InvalidMerge,
                Code::InvalidHeader => ConflictKind::HeaderMissing,
                _ => ConflictKind::RangeInvalid,
            };
            return Ok(Err(vec![TemplateConflict {
                role,
                code,
                title: None,
            }]));
        }
    };
    Ok(Ok(RemappedArea {
        binding,
        col_map,
        shifts,
    }))
}

impl Policy {
    /// 生成仅供预览的模板结构摘要（绝不含原表单元格值与本机路径）。
    pub fn template_preview(&self) -> Result<TemplatePreview, PolicyError> {
        let bytes = self.to_json()?;
        let json = String::from_utf8(bytes).map_err(|_| PolicyError::Malformed)?;
        let by_col: BTreeMap<u16, &str> = self
            .doc
            .source
            .headers
            .iter()
            .map(|h| (h.column, h.title.as_str()))
            .collect();
        let fields = self
            .doc
            .prohibited
            .iter()
            .map(|f| TemplateFieldSummary {
                column: f.column,
                letter: column_letter(f.column).unwrap_or_default(),
                title: by_col
                    .get(&f.column)
                    .copied()
                    .unwrap_or_default()
                    .to_owned(),
                semantic: f.semantic,
            })
            .collect();
        let published = match &self.doc.statistics {
            Statistics::Off => None,
            Statistics::Verify(v) => Some(summarize_area(&v.published)),
        };
        Ok(TemplatePreview {
            policy_version: self.doc.policy_version,
            normalization_version: self.doc.normalization_version,
            source: summarize_area(&self.doc.source),
            fields,
            statistics_requested: self.statistics_requested(),
            published,
            json,
        })
    }

    /// 评估模板与目标工作簿对的匹配程度：
    /// - 完全一致返回 `Exact`（往返行为一致）；
    /// - 发生列移动或表/范围调整且列名可唯一对齐时返回 `NeedsConfirmation`（必须显式确认）；
    /// - 缺表、缺列、重复列名歧义或口径冲突返回 `Conflict`。
    pub fn evaluate_workbooks<RS: Read + Seek, RP: Read + Seek>(
        &self,
        source: &mut Workbook<'_, RS>,
        source_cat: &Catalog,
        published: &mut Workbook<'_, RP>,
        published_cat: &Catalog,
    ) -> Result<TemplateEvaluation, Diagnostic> {
        let exact_attempt = (|| -> Result<Option<Policy>, Diagnostic> {
            let src_b = match self.bind(source, source_cat) {
                Ok(Some(b)) => b,
                Ok(None) => return Ok(None),
                Err(e)
                    if matches!(e.code, Code::Cancelled | Code::Timeout | Code::InputChanged) =>
                {
                    return Err(e);
                }
                Err(_) => return Ok(None),
            };
            let dst_b = match self.bind(published, published_cat) {
                Ok(b) => b,
                Err(e)
                    if matches!(e.code, Code::Cancelled | Code::Timeout | Code::InputChanged) =>
                {
                    return Err(e);
                }
                Err(_) => return Ok(None),
            };
            if self.plan(&src_b, dst_b.as_ref()).is_err() {
                return Ok(None);
            }
            let specs = self.fields();
            let index = source.source_fields(source_cat, &src_b, &specs)?;
            if !index.can_index() {
                return Ok(None);
            }
            let cloned = self
                .to_json()
                .and_then(|b| Policy::parse(&b))
                .map_err(|_| Diagnostic {
                    role: Role::Source,
                    code: Code::InvalidSelection,
                })?;
            Ok(Some(cloned))
        })()?;
        if let Some(exact) = exact_attempt {
            return Ok(TemplateEvaluation::Exact(exact));
        }

        let mut source_cols = BTreeSet::new();
        source_cols.extend(self.doc.prohibited.iter().map(|f| f.column));
        if let Statistics::Verify(v) = &self.doc.statistics {
            source_cols.insert(v.source_group);
            if let Some(CountMode::Distinct(k)) = v.count.map(|c| c.mode) {
                source_cols.insert(k);
            }
            if let Some(m) = v.money {
                source_cols.insert(m.source);
            }
        }
        let src_req: Vec<u16> = source_cols.into_iter().collect();
        let src_remapped = match remap_area(source, source_cat, &self.doc.source, &src_req, false)?
        {
            Ok(ok) => ok,
            Err(conflicts) => return Ok(TemplateEvaluation::Conflict(conflicts)),
        };

        // 复核禁发列在重绑后非空且无合并冲突
        let new_prohibited: Vec<Field> = self
            .doc
            .prohibited
            .iter()
            .map(|f| Field {
                column: src_remapped.col_map[&f.column],
                semantic: f.semantic,
                matching: f.matching,
                exclude: f.exclude.clone(),
            })
            .collect();
        let protected: BTreeSet<u16> = new_prohibited.iter().map(|f| f.column).collect();
        let empty_conflicts: Vec<TemplateConflict> = src_remapped
            .binding
            .selected()
            .iter()
            .filter(|c| protected.contains(&c.column) && c.nonempty == 0)
            .map(|c| TemplateConflict {
                role: Role::Source,
                code: ConflictKind::EmptyField,
                title: Some(c.title.clone()),
            })
            .collect();
        if !empty_conflicts.is_empty() {
            return Ok(TemplateEvaluation::Conflict(empty_conflicts));
        }

        let mut shifts = src_remapped.shifts;
        let (new_stats, dst_binding) = match &self.doc.statistics {
            Statistics::Off => (Statistics::Off, None),
            Statistics::Verify(v) => {
                let mut dst_cols = BTreeSet::from([v.published_group]);
                if let Some(c) = v.count {
                    dst_cols.insert(c.published);
                }
                if let Some(m) = v.money {
                    dst_cols.insert(m.published);
                }
                let dst_req: Vec<u16> = dst_cols.into_iter().collect();
                let dst_remapped =
                    match remap_area(published, published_cat, &v.published, &dst_req, true)? {
                        Ok(ok) => ok,
                        Err(conflicts) => return Ok(TemplateEvaluation::Conflict(conflicts)),
                    };
                shifts.extend(dst_remapped.shifts);
                let new_pub_area = match Area::from_binding(&dst_remapped.binding) {
                    Ok(a) => a,
                    Err(_) => {
                        return Ok(TemplateEvaluation::Conflict(vec![TemplateConflict {
                            role: Role::Published,
                            code: ConflictKind::RangeInvalid,
                            title: None,
                        }]));
                    }
                };
                let new_count = v.count.map(|c| Count {
                    mode: match c.mode {
                        CountMode::Rows => CountMode::Rows,
                        CountMode::Distinct(k) => CountMode::Distinct(src_remapped.col_map[&k]),
                    },
                    published: dst_remapped.col_map[&c.published],
                });
                let new_money = v.money.map(|m| Money {
                    source: src_remapped.col_map[&m.source],
                    published: dst_remapped.col_map[&m.published],
                    source_unit: m.source_unit,
                    published_unit: m.published_unit,
                });
                (
                    Statistics::Verify(Verification {
                        published: new_pub_area,
                        source_group: src_remapped.col_map[&v.source_group],
                        published_group: dst_remapped.col_map[&v.published_group],
                        group_mode: v.group_mode,
                        exclude_hidden: v.exclude_hidden,
                        count: new_count,
                        money: new_money,
                        total: v.total,
                    }),
                    Some(dst_remapped.binding),
                )
            }
        };

        let new_src_area = match Area::from_binding(&src_remapped.binding) {
            Ok(a) => a,
            Err(_) => {
                return Ok(TemplateEvaluation::Conflict(vec![TemplateConflict {
                    role: Role::Source,
                    code: ConflictKind::RangeInvalid,
                    title: None,
                }]));
            }
        };
        let doc = Document {
            policy_version: self.doc.policy_version,
            normalization_version: self.doc.normalization_version,
            source: new_src_area,
            prohibited: new_prohibited,
            statistics: new_stats,
            automation: super::Automation {
                require_statistics: self.doc.automation.require_statistics,
                privacy: super::Privacy::AllSupported,
                report: super::Report::SafeSummary,
                budget: super::Limits {
                    version: self.doc.automation.budget.version,
                    input_bytes: self.doc.automation.budget.input_bytes,
                    entries: self.doc.automation.budget.entries,
                    part_bytes: self.doc.automation.budget.part_bytes,
                    expanded_bytes: self.doc.automation.budget.expanded_bytes,
                    work_bytes: self.doc.automation.budget.work_bytes,
                    xml_depth: self.doc.automation.budget.xml_depth,
                    text_bytes: self.doc.automation.budget.text_bytes,
                    match_candidates: self.doc.automation.budget.match_candidates,
                    event_bytes: self.doc.automation.budget.event_bytes,
                    xml_events: self.doc.automation.budget.xml_events,
                    index_bytes: self.doc.automation.budget.index_bytes,
                    timeout_seconds: self.doc.automation.budget.timeout_seconds,
                },
            },
        };
        let bytes = match serde_json::to_vec(&doc) {
            Ok(b) => b,
            Err(_) => {
                return Ok(TemplateEvaluation::Conflict(vec![TemplateConflict {
                    role: Role::Source,
                    code: ConflictKind::RangeInvalid,
                    title: None,
                }]));
            }
        };
        let candidate = match Policy::parse(&bytes) {
            Ok(p) => p,
            Err(_) => {
                return Ok(TemplateEvaluation::Conflict(vec![TemplateConflict {
                    role: Role::Published,
                    code: ConflictKind::StatisticsInvalid,
                    title: None,
                }]));
            }
        };
        if candidate
            .plan(&src_remapped.binding, dst_binding.as_ref())
            .is_err()
        {
            return Ok(TemplateEvaluation::Conflict(vec![TemplateConflict {
                role: Role::Published,
                code: ConflictKind::StatisticsInvalid,
                title: None,
            }]));
        }
        let specs = candidate.fields();
        let index = source.source_fields(source_cat, &src_remapped.binding, &specs)?;
        if !index.can_index() {
            return Ok(TemplateEvaluation::Conflict(vec![TemplateConflict {
                role: Role::Source,
                code: ConflictKind::EmptyField,
                title: None,
            }]));
        }
        if shifts.is_empty() {
            // 非精确匹配但必需列号未变（例如新增了无关列、工作表内部 ID 或隐藏状态变更），仍须显式确认。
            shifts.push(TemplateShift {
                role: Role::Source,
                kind: ShiftKind::RangeChanged,
                title: Some(candidate.doc.source.sheet_name.clone()),
                from_column: None,
                to_column: None,
                from_letter: None,
                to_letter: None,
                from_range: Some(self.doc.source.data.clone()),
                to_range: Some(candidate.doc.source.data.clone()),
            });
        }
        let preview = candidate.template_preview().map_err(|_| Diagnostic {
            role: Role::Source,
            code: Code::InvalidSelection,
        })?;
        Ok(TemplateEvaluation::NeedsConfirmation(TemplateRebind {
            shifts,
            preview,
            candidate,
        }))
    }

    #[cfg(windows)]
    pub fn evaluate_selected(
        &self,
        source: &crate::package::SelectedInput,
        published: &crate::package::SelectedInput,
    ) -> Result<TemplateEvaluation, Diagnostic> {
        let control = ScanControl::new(self.budget());
        let mut pair = crate::package::InputPair::from_selected(source, published, &control)?;
        let (a, b) = pair.readers();
        let mut src_wb =
            crate::package::Package::open(a, source.path(), Role::Source, &control)?.workbook()?;
        let mut dst_wb =
            crate::package::Package::open(b, published.path(), Role::Published, &control)?
                .workbook()?;
        let src_cat = src_wb.catalog()?;
        let dst_cat = dst_wb.catalog()?;
        let evaluation = self.evaluate_workbooks(&mut src_wb, &src_cat, &mut dst_wb, &dst_cat)?;
        drop(src_wb);
        drop(dst_wb);
        pair.finish(evaluation, &control)
    }
}
