use super::{CellFailure, SheetSummary, Storage, StringTable};
use crate::{engine::Code, package::Workbook};
use std::{
    collections::HashMap,
    io::{Read, Seek},
};

pub fn column_letter(mut column: u16) -> Option<String> {
    if !(1..=16384).contains(&column) {
        return None;
    }
    let mut out = String::new();
    while column > 0 {
        column -= 1;
        out.insert(0, char::from(b'A' + (column % 26) as u8));
        column /= 26;
    }
    Some(out)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Confidence {
    Likely,
    Review,
}

pub struct HeaderColumn {
    pub index: u16,
    pub letter: String,
    pub duplicate: bool,
    pub hidden: bool,
    /// 仅在明确请求这一行时保留标题，避免自动候选带出明细。
    pub title: Option<String>,
}

pub struct HeaderCandidate {
    pub row: u32,
    pub row_hidden: bool,
    pub columns: Vec<HeaderColumn>,
    pub confidence: Confidence,
    pub merged: bool,
}

pub struct HeaderProbe {
    pub summary: SheetSummary,
    pub sampled: usize,
    pub candidates: Vec<HeaderCandidate>,
}

struct Sample {
    row: u32,
    hidden: bool,
    titles: Vec<(u16, String)>,
    literals: usize,
}

impl Sample {
    fn rank(
        &self,
        following: &[Self],
        summary: &SheetSummary,
        manual: bool,
    ) -> (usize, HeaderCandidate) {
        let mut counts = HashMap::new();
        for (_, title) in &self.titles {
            *counts.entry(title.trim()).or_insert(0usize) += 1;
        }
        let columns: Vec<_> = self
            .titles
            .iter()
            .map(|(col, s)| HeaderColumn {
                index: *col,
                letter: column_letter(*col).unwrap_or_default(),
                duplicate: counts[s.trim()] > 1,
                hidden: summary.layout.column_hidden(*col),
                title: manual.then(|| s.clone()),
            })
            .collect();
        let n = columns.len();
        let merged = summary
            .merges
            .iter()
            .any(|m| (m.first_row..=m.last_row).contains(&self.row));
        // 比较随后至多三行的相同列位置，避免仅凭文字很多把封面选为表头。
        let support = following
            .iter()
            .take(3)
            .filter(|next| {
                let hits = next
                    .titles
                    .iter()
                    .filter(|(col, _)| columns.binary_search_by_key(col, |c| c.index).is_ok())
                    .count();
                hits * 4 >= 3 * n && next.titles.len() <= 2 * n
            })
            .count();
        let score = 40 * self.literals / n + 20 * counts.len() / n + 3 * n.min(8) + 10 * support;
        let likely = n >= 2
            && support != 0
            && self.literals == n
            && counts.len() == n
            && !merged
            && !self.hidden;
        let candidate = HeaderCandidate {
            row: self.row,
            row_hidden: self.hidden,
            columns,
            merged,
            confidence: if likely {
                Confidence::Likely
            } else {
                Confidence::Review
            },
        };
        (score.saturating_sub(if merged { 30 } else { 0 }), candidate)
    }
}

impl<R: Read + Seek> Workbook<'_, R> {
    /// 扫描整表以校验结构与合并范围。自动评分仅采集前 30 个非空行。
    pub fn probe_headers(
        &mut self,
        part: usize,
        strings: &StringTable,
        manual: Option<u32>,
    ) -> Result<HeaderProbe, CellFailure> {
        let mut rows: Vec<Sample> = Vec::new();
        let mut left = self.control().budget().index_bytes;
        let summary = self.read_cells(part, strings, |cell| {
            let pos = cell.position;
            if manual.is_some_and(|row| row != pos.row) {
                return Ok(());
            }
            let Some(value) = cell.value().filter(|s| !s.trim().is_empty()) else {
                return Ok(());
            };
            if rows.last().is_none_or(|sample| sample.row != pos.row) {
                if rows.len() >= 30 {
                    return Ok(());
                }
                rows.push(Sample {
                    row: pos.row,
                    hidden: pos.row_hidden,
                    titles: Vec::new(),
                    literals: 0,
                });
            }
            left = left
                .checked_sub(256 + value.len() * 2)
                .ok_or(Code::IndexBudget)?;
            let sample = rows.last_mut().ok_or(Code::InvalidHeader)?;
            if matches!(
                cell.storage,
                Storage::Text | Storage::Inline | Storage::Shared
            ) && cell.issue.is_none()
                && cell.formula.is_none()
            {
                sample.literals += 1;
            }
            sample.titles.push((pos.column, value.to_owned()));
            Ok(())
        })?;
        if rows.is_empty() && manual.is_some() {
            return Err(CellFailure {
                role: self.role(),
                part,
                coordinate: None,
                code: Code::InvalidHeader,
            });
        }
        let mut ranked: Vec<_> = rows
            .iter()
            .enumerate()
            .map(|(i, s)| s.rank(&rows[i + 1..], &summary, manual.is_some()))
            .collect();
        ranked.sort_by_key(|(score, c)| (std::cmp::Reverse(*score), c.row));
        if let Some((best, _)) = ranked.first() {
            let best = *best;
            if ranked.get(1).is_some_and(|(s, _)| *s == best) {
                for (_, c) in ranked.iter_mut().take_while(|(s, _)| *s == best) {
                    c.confidence = Confidence::Review;
                }
            }
        }
        Ok(HeaderProbe {
            summary,
            sampled: rows.len(),
            candidates: ranked.into_iter().map(|(_, c)| c).collect(),
        })
    }
}
