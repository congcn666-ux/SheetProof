//! 外链离线缓存检测器（X1-06）。
//! 只解析工作簿包内保存的 externalBook 工作表名、定义名称、缓存单元格与值，绝不发起任何外部连接或访问目标路径。
use super::{
    Hit, Matcher, ObjectInventory, ObjectKind, PartState, TextIssue, TextSite, TextSource,
    ValueKind,
};
use crate::{
    engine::{Code, Diagnostic, Role},
    package::{
        xml::{append_text, Node},
        Catalog, Issue, Source, Workbook, MAIN_NS,
    },
    spreadsheet::CellRange,
};
use std::{
    collections::BTreeSet,
    io::{Read, Seek},
};

#[derive(Default)]
pub(crate) struct ExternalLinkScan {
    pub checked_parts: BTreeSet<usize>,
    pub gaps: Vec<(usize, Option<Code>, Option<TextIssue>)>,
}

fn match_cache_value(matcher: &Matcher<'_>, raw: &str, numeric: bool) -> Result<Vec<Hit>, Code> {
    let mut hits = matcher.text(raw)?;
    if numeric {
        let num_hits = matcher.whole(ValueKind::Number, raw)?;
        let seen: BTreeSet<(u16, u32)> = hits.iter().map(|h| (h.field, h.value_id)).collect();
        for h in num_hits {
            if !seen.contains(&(h.field, h.value_id)) {
                hits.push(h);
            }
        }
    }
    Ok(hits)
}

impl<R: Read + Seek> Workbook<'_, R> {
    pub(crate) fn scan_external_links(
        &mut self,
        cat: &Catalog,
        objects: &ObjectInventory,
        matcher: &Matcher<'_>,
        mut emit: impl FnMut(TextSite, &[Hit]) -> Result<(), Code>,
    ) -> Result<ExternalLinkScan, Diagnostic> {
        let role = self.role();
        if role != Role::Published {
            return Err(Diagnostic {
                role,
                code: Code::InvalidSelection,
            });
        }
        let mut scan = ExternalLinkScan::default();
        let limit = self.control().budget().text_bytes;

        let link_parts: Vec<usize> = objects
            .parts
            .iter()
            .filter(|p| p.state == PartState::Review(ObjectKind::ExternalLink))
            .map(|p| p.part)
            .collect();

        for part in link_parts {
            self.control().check(role)?;
            let mut complete = cat.item(part).is_some_and(|item| {
                item.reachable
                    && !item
                        .issues
                        .iter()
                        .any(|i| matches!(i, Issue::Unreadable(_)))
            });

            // 隔离检查外链 .rels 中的目标字符串（仅在 XML 事件生命周期内匹配，绝不访问目标位置）
            let rels_parts: Vec<usize> = cat
                .graph()
                .tables()
                .filter_map(|(owner, rels_part)| (owner == Source::Part(part)).then_some(rels_part))
                .collect();
            for rels_part in rels_parts {
                let mut target_ord = 0usize;
                let rel_res = self.xml(rels_part, |node| {
                    let Node::Start(t) = node else { return Ok(()) };
                    if t.name != "Relationship" {
                        return Ok(());
                    }
                    if t.attr("TargetMode") != Some("External") {
                        return Ok(());
                    }
                    if let Some(raw_target) = t.attr("Target").filter(|s| !s.trim().is_empty()) {
                        target_ord += 1;
                        let hits = matcher.text(raw_target)?;
                        if !hits.is_empty() {
                            emit(
                                TextSite {
                                    part: rels_part,
                                    sheet: None,
                                    area: None,
                                    ordinal: target_ord,
                                    source: TextSource::ExternalLinkTarget,
                                },
                                &hits,
                            )?;
                        }
                    }
                    Ok(())
                });
                if let Err(e) = rel_res {
                    if super::report::recoverable_code(e.code) {
                        scan.gaps.push((rels_part, Some(e.code), None));
                        complete = false;
                    } else {
                        return Err(e);
                    }
                }
            }

            let mut depth = 0usize;
            let mut root_ok = false;
            let mut has_external_book = false;
            let mut unsupported_child = false;
            let mut in_external_book = false;
            let mut in_sheet_names = false;
            let mut in_defined_names = false;
            let mut in_sheet_data = false;
            let mut in_cell = false;
            let mut cell_area: Option<CellRange> = None;
            let mut cell_is_numeric = true;
            let mut in_value = false;
            let mut value_buf = String::new();
            let mut ordinal = 0usize;

            let res = self.xml(part, |node| {
                match node {
                    Node::Start(t) => {
                        depth += 1;
                        if depth == 1 {
                            root_ok = t.ns == MAIN_NS && t.name == "externalLink";
                            if !root_ok {
                                complete = false;
                            }
                            return Ok(());
                        }
                        if !root_ok {
                            return Ok(());
                        }
                        if depth == 2 && t.ns == MAIN_NS {
                            match t.name.as_str() {
                                "externalBook" => {
                                    has_external_book = true;
                                    in_external_book = true;
                                }
                                "ddeLink" | "oleLink" | "extLst" => {
                                    unsupported_child = true;
                                    complete = false;
                                }
                                _ => {
                                    unsupported_child = true;
                                    complete = false;
                                }
                            }
                        } else if in_external_book && t.ns == MAIN_NS {
                            match (depth, t.name.as_str()) {
                                (3, "sheetNames") => in_sheet_names = true,
                                (3, "definedNames") => in_defined_names = true,
                                (4, "sheetName") if in_sheet_names => {
                                    ordinal += 1;
                                    if let Some(val) =
                                        t.attr("val").filter(|s| !s.trim().is_empty())
                                    {
                                        let hits = matcher.text(val)?;
                                        if !hits.is_empty() {
                                            emit(
                                                TextSite {
                                                    part,
                                                    sheet: None,
                                                    area: None,
                                                    ordinal,
                                                    source: TextSource::ExternalSheetName,
                                                },
                                                &hits,
                                            )?;
                                        }
                                    }
                                }
                                (4, "definedName") if in_defined_names => {
                                    ordinal += 1;
                                    for attr in ["name", "refersTo"] {
                                        if let Some(val) =
                                            t.attr(attr).filter(|s| !s.trim().is_empty())
                                        {
                                            let hits = matcher.text(val)?;
                                            if !hits.is_empty() {
                                                emit(
                                                    TextSite {
                                                        part,
                                                        sheet: None,
                                                        area: None,
                                                        ordinal,
                                                        source: TextSource::ExternalDefinedName,
                                                    },
                                                    &hits,
                                                )?;
                                            }
                                        }
                                    }
                                }
                                (4, "sheetData") => in_sheet_data = true,
                                (6, "cell") if in_sheet_data => {
                                    in_cell = true;
                                    ordinal += 1;
                                    cell_area =
                                        t.attr("r").and_then(CellRange::parse).filter(|a| {
                                            a.first_row == a.last_row && a.first_col == a.last_col
                                        });
                                    cell_is_numeric = matches!(t.attr("t"), None | Some("n"));
                                }
                                (7, "v") if in_cell => {
                                    in_value = true;
                                    value_buf.clear();
                                }
                                _ => {}
                            }
                        }
                    }
                    Node::Text(s) if in_value => {
                        append_text(&mut value_buf, s, limit)?;
                    }
                    Node::Text(_) => {}
                    Node::End => {
                        if depth == 7 && in_value {
                            in_value = false;
                            let trimmed = value_buf.trim();
                            if !trimmed.is_empty() {
                                let hits = match_cache_value(matcher, trimmed, cell_is_numeric)?;
                                if !hits.is_empty() {
                                    emit(
                                        TextSite {
                                            part,
                                            sheet: None,
                                            area: cell_area,
                                            ordinal,
                                            source: TextSource::ExternalCacheCell,
                                        },
                                        &hits,
                                    )?;
                                }
                            }
                            value_buf.clear();
                        }
                        if depth == 6 {
                            in_cell = false;
                            cell_area = None;
                        }
                        if depth == 4 {
                            in_sheet_data = false;
                        }
                        if depth == 3 {
                            in_sheet_names = false;
                            in_defined_names = false;
                        }
                        if depth == 2 {
                            in_external_book = false;
                        }
                        depth -= 1;
                    }
                }
                Ok(())
            });

            match res {
                Ok(()) => {
                    if !root_ok || !has_external_book || unsupported_child {
                        scan.gaps.push((part, None, Some(TextIssue::Unsupported)));
                        complete = false;
                    }
                }
                Err(e) if super::report::recoverable_code(e.code) => {
                    scan.gaps.push((part, Some(e.code), None));
                    complete = false;
                }
                Err(e) => return Err(e),
            }
            if complete {
                scan.checked_parts.insert(part);
            }
        }
        Ok(scan)
    }
}
