//! 单文件结构检查（X2-01）。
//! 独立入口与独立结果契约：展示隐藏结构、对象覆盖与受限格式候选，明确声明缺少原表与统计真值，
//! 任何候选不宣称来自原表，绝不产生双表通过结论或放行双表 CI 门禁。
use crate::{
    engine::{Code, Diagnostic, Role, ScanControl},
    package::{Catalog, Kind, Workbook},
    privacy::{ObjectKind, PartState},
    spreadsheet::{SheetState, Storage},
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Read, Seek},
};

pub const SINGLE_FILE_SCHEMA: &str = "sheetproof.single_file.v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CandidateKind {
    CnIdCard18,
    CnMobile11,
    EmailAddress,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct HiddenStructures {
    pub hidden_sheets: usize,
    pub very_hidden_sheets: usize,
    pub hidden_rows: u32,
    pub hidden_columns: u32,
    pub pivot_cache_definitions: usize,
    pub pivot_cache_records: usize,
    pub unused_shared_strings: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FormatCandidateSummary {
    pub kind: CandidateKind,
    /// 明确标注仅为格式启发式候选，绝不写成来自原表。
    pub attribution: &'static str,
    pub part: usize,
    pub sheet_order: Option<u32>,
    pub positions: u64,
    pub distinct_count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SingleFileReport {
    pub schema: &'static str,
    pub operation: &'static str,
    pub source_present: bool,
    pub statistics_truth: &'static str,
    pub can_clear_dual_file_gate: bool,
    pub notice: &'static str,
    pub total_parts: usize,
    pub hidden_structures: HiddenStructures,
    pub object_coverage: BTreeMap<ObjectKind, usize>,
    pub format_candidates: Vec<FormatCandidateSummary>,
    pub incomplete: bool,
}

impl SingleFileReport {
    pub fn to_json(&self) -> Result<Vec<u8>, Code> {
        serde_json::to_vec(self).map_err(|_| Code::ReadFailed)
    }
}

fn is_cn_id18(raw: &str) -> bool {
    let b = raw.as_bytes();
    if b.len() != 18 {
        return false;
    }
    if !b[..17].iter().all(u8::is_ascii_digit) {
        return false;
    }
    if !(b[17].is_ascii_digit() || matches!(b[17], b'X' | b'x')) {
        return false;
    }
    // 简单出生年份合理范围 + 校验码核验，减少纯 18 位流水号误报
    let year: u32 = match raw[6..10].parse() {
        Ok(y) => y,
        Err(_) => return false,
    };
    let month: u32 = match raw[10..12].parse() {
        Ok(m) => m,
        Err(_) => return false,
    };
    let day: u32 = match raw[12..14].parse() {
        Ok(d) => d,
        Err(_) => return false,
    };
    if !(1900..=2100).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return false;
    }
    const WEIGHTS: [u32; 17] = [7, 9, 10, 5, 8, 4, 2, 1, 6, 3, 7, 9, 10, 5, 8, 4, 2];
    const CHECK: &[u8; 11] = b"10X98765432";
    let sum: u32 = b[..17]
        .iter()
        .zip(WEIGHTS)
        .map(|(&ch, w)| u32::from(ch - b'0') * w)
        .sum();
    b[17].to_ascii_uppercase() == CHECK[(sum % 11) as usize]
}

fn is_cn_mobile11(raw: &str) -> bool {
    let b = raw.as_bytes();
    b.len() == 11
        && b[0] == b'1'
        && (b'3'..=b'9').contains(&b[1])
        && b.iter().all(u8::is_ascii_digit)
}

fn is_email(raw: &str) -> bool {
    let s = raw.trim();
    if s.len() < 6 || s.len() > 254 || s.contains(char::is_whitespace) || s.contains('*') {
        return false;
    }
    let Some((local, domain)) = s.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && !domain.is_empty()
        && !domain.contains('@')
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
}

fn detect_candidates(raw: &str) -> Vec<CandidateKind> {
    let s = raw.trim();
    let mut out = Vec::new();
    if is_cn_id18(s) {
        out.push(CandidateKind::CnIdCard18);
    }
    if is_cn_mobile11(s) {
        out.push(CandidateKind::CnMobile11);
    }
    if is_email(s) {
        out.push(CandidateKind::EmailAddress);
    }
    out
}

fn digest_value(raw: &str) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(raw.trim().as_bytes());
    h.finalize().into()
}

pub fn inspect_single_workbook<R: Read + Seek>(
    wb: &mut Workbook<'_, R>,
    cat: &Catalog,
) -> Result<SingleFileReport, Diagnostic> {
    let role = wb.role();
    let inventory = wb.object_inventory(cat)?;
    let mut object_coverage = BTreeMap::new();
    let mut incomplete = false;
    for p in &inventory.parts {
        match p.state {
            PartState::Review(kind) => *object_coverage.entry(kind).or_default() += 1,
            PartState::Failed(_) | PartState::Partial => incomplete = true,
            _ => {}
        }
    }

    let mut hidden = HiddenStructures {
        pivot_cache_definitions: cat.candidates(Kind::CacheDefinition).count(),
        pivot_cache_records: cat.candidates(Kind::CacheRecords).count(),
        ..HiddenStructures::default()
    };

    let sheets = wb.sheet_map(cat)?;
    let table = wb.string_table(cat)?;
    let mut referenced_sst: BTreeSet<usize> = BTreeSet::new();
    type CandidateKey = (CandidateKind, usize, Option<u32>);
    type CandidateBucket = (u64, BTreeSet<[u8; 32]>);
    let mut cand_map: BTreeMap<CandidateKey, CandidateBucket> = BTreeMap::new();

    for sheet in &sheets.sheets {
        wb.control().check(role)?;
        match sheet.state {
            SheetState::Hidden => hidden.hidden_sheets += 1,
            SheetState::VeryHidden => hidden.very_hidden_sheets += 1,
            SheetState::Visible => {}
        }
        let Some(part) = sheet.part else {
            incomplete = true;
            continue;
        };
        let sheet_order = Some(sheet.order);
        let mut seen_hidden_rows = BTreeSet::new();
        let res = wb.read_cells(part, &table, |cell| {
            if cell.position.row_hidden {
                seen_hidden_rows.insert(cell.position.row);
            }
            if cell.storage == Storage::Shared {
                if let Some(idx) = cell
                    .raw
                    .as_deref()
                    .and_then(|r| r.trim().parse::<usize>().ok())
                {
                    referenced_sst.insert(idx);
                }
            }
            if let Some(text) = cell.value() {
                for kind in detect_candidates(text) {
                    let entry = cand_map
                        .entry((kind, part, sheet_order))
                        .or_insert_with(|| (0, BTreeSet::new()));
                    entry.0 += 1;
                    entry.1.insert(digest_value(text));
                }
            }
            Ok(())
        });
        match res {
            Ok(summary) => {
                if let Some(b) = summary.bounds {
                    let layout_hidden_rows = summary.layout.hidden_in(b.first_row, b.last_row);
                    hidden.hidden_rows = hidden
                        .hidden_rows
                        .saturating_add(layout_hidden_rows.max(seen_hidden_rows.len() as u32));
                    let mut col_hidden = 0u32;
                    for col in b.first_col..=b.last_col {
                        if summary.layout.column_hidden(col) {
                            col_hidden += 1;
                        }
                    }
                    hidden.hidden_columns = hidden.hidden_columns.saturating_add(col_hidden);
                }
            }
            Err(e) if matches!(e.code, Code::Cancelled | Code::Timeout) => {
                return Err(Diagnostic { role, code: e.code });
            }
            Err(_) => incomplete = true,
        }
    }

    // 统计未引用共享字符串并扫描其格式候选
    let sst_part = table
        .part()
        .or_else(|| cat.candidates(Kind::SharedStrings).next());
    for (idx, item) in table.values().iter().enumerate() {
        if !referenced_sst.contains(&idx) {
            hidden.unused_shared_strings += 1;
            if let Some(part) = sst_part {
                for kind in detect_candidates(&item.text) {
                    let entry = cand_map
                        .entry((kind, part, None))
                        .or_insert_with(|| (0, BTreeSet::new()));
                    entry.0 += 1;
                    entry.1.insert(digest_value(&item.text));
                }
            }
        }
    }

    let format_candidates = cand_map
        .into_iter()
        .map(
            |((kind, part, sheet_order), (positions, hashes))| FormatCandidateSummary {
                kind,
                attribution: "heuristic_format_only",
                part,
                sheet_order,
                positions,
                distinct_count: hashes.len(),
            },
        )
        .collect();

    Ok(SingleFileReport {
        schema: SINGLE_FILE_SCHEMA,
        operation: "single_file_check",
        source_present: false,
        statistics_truth: "unavailable",
        can_clear_dual_file_gate: false,
        notice: "单文件结构检查缺少原表与统计真值，候选仅基于受限格式特征，不能宣称来自原表，也不能替代双表核验或放行双表 CI 门禁。",
        total_parts: cat.items().len(),
        hidden_structures: hidden,
        object_coverage,
        format_candidates,
        incomplete,
    })
}

#[cfg(windows)]
pub fn inspect_single_file(
    path: &std::path::Path,
    control: &ScanControl,
) -> Result<SingleFileReport, Diagnostic> {
    let selected = crate::package::SelectedInput::open(path, Role::Published, control)?;
    selected.with_workbook(Role::Published, control, |wb, cat| {
        inspect_single_workbook(wb, cat)
    })
}
