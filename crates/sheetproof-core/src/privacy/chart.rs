//! 图表缓存检测器（X1-04）。
//! 沿 工作表 -> 绘图 -> 图表 追踪关系，保留全部多使用方；共享图表按物理部件只扫描计数一次。
use super::{
    Hit, Matcher, ObjectInventory, ObjectKind, PartState, TextIssue, TextSite, TextSource,
    ValueKind,
};
use crate::{
    engine::{Code, Diagnostic, Role},
    package::{
        xml::{append_text, Node},
        Catalog, Kind, Source, Target, Workbook,
    },
};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Read, Seek},
};

const CHART_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/chart";
const DRAW_MAIN_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ChartUser {
    pub sheet: Option<usize>,
    pub drawing: usize,
}

#[derive(Clone, Debug)]
pub struct ChartSummary {
    pub part: usize,
    pub users: Vec<ChartUser>,
    pub series_count: usize,
    pub complete: bool,
}

#[derive(Default)]
pub(crate) struct ChartScan {
    pub summaries: Vec<ChartSummary>,
    pub gaps: Vec<(usize, Option<Code>, Option<TextIssue>)>,
}

fn match_value(matcher: &Matcher<'_>, raw: &str, numeric: bool) -> Result<Vec<Hit>, Code> {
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
    pub(crate) fn scan_charts(
        &mut self,
        cat: &Catalog,
        objects: &ObjectInventory,
        matcher: &Matcher<'_>,
        mut emit: impl FnMut(TextSite, &[Hit]) -> Result<(), Code>,
    ) -> Result<ChartScan, Diagnostic> {
        let role = self.role();
        if role != Role::Published {
            return Err(Diagnostic {
                role,
                code: Code::InvalidSelection,
            });
        }
        let mut scan = ChartScan::default();
        let limit = self.control().budget().text_bytes;

        // 1. 收集每个绘图部件所属的工作表
        let mut drawing_sheets: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
        for (src, _) in cat.graph().tables() {
            let Source::Part(parent) = src else { continue };
            if cat.item(parent).is_none_or(|p| p.kind != Kind::Worksheet) {
                continue;
            }
            for (_, edge) in cat.graph().edges(src) {
                if matches!(edge.relation_name(), "drawing" | "vmlDrawing") {
                    if let Target::Part(draw_id) = edge.target {
                        drawing_sheets.entry(draw_id).or_default().insert(parent);
                    }
                }
            }
        }

        // 2. 沿绘图（或其他部件）-> chart 收集所有多使用方并发现断链
        let mut chart_users: BTreeMap<usize, BTreeSet<ChartUser>> = BTreeMap::new();
        for (src, _) in cat.graph().tables() {
            let Source::Part(parent) = src else { continue };
            for (_, edge) in cat.graph().edges(src) {
                let rel = edge.relation_name();
                if !matches!(rel, "chart" | "chartEx") {
                    continue;
                }
                match edge.target {
                    Target::Part(chart_id) => {
                        let sheets = drawing_sheets.get(&parent);
                        if let Some(set) = sheets {
                            for &s in set {
                                chart_users.entry(chart_id).or_default().insert(ChartUser {
                                    sheet: Some(s),
                                    drawing: parent,
                                });
                            }
                        } else {
                            chart_users.entry(chart_id).or_default().insert(ChartUser {
                                sheet: None,
                                drawing: parent,
                            });
                        }
                    }
                    _ => {
                        // 指向缺失或外部图表目标：标不完整，绝不放行
                        scan.gaps.push((parent, None, Some(TextIssue::Unbound)));
                    }
                }
            }
        }

        // 3. 合并所有物理图表部件（含孤立图表），按物理部件序号去重
        let mut chart_parts: BTreeSet<usize> = chart_users.keys().copied().collect();
        for rev in &objects.parts {
            if rev.state == PartState::Review(ObjectKind::Chart) {
                chart_parts.insert(rev.part);
            }
        }

        for part in chart_parts {
            self.control().check(role)?;
            let users: Vec<ChartUser> = chart_users
                .get(&part)
                .map(|s| s.iter().copied().collect())
                .unwrap_or_default();
            let single_sheet = {
                let sheets: BTreeSet<usize> = users.iter().filter_map(|u| u.sheet).collect();
                (sheets.len() == 1).then(|| *sheets.iter().next().unwrap())
            };

            let mut complete = !users.is_empty()
                && cat.item(part).is_some_and(|item| {
                    item.reachable
                        && !item
                            .issues
                            .iter()
                            .any(|i| matches!(i, crate::package::Issue::Unreadable(_)))
                });

            let mut depth = 0usize;
            let mut root_ok = false;
            let mut series_depth: Option<usize> = None;
            let mut series_count = 0usize;
            let mut section: Option<(&'static str, usize)> = None; // "tx" | "cat" | "val"
            let mut cache_kind: Option<(&'static str, usize)> = None; // "str" | "num"
            let mut pt_depth: Option<usize> = None;
            let mut pt_idx: usize = 0;
            let mut in_v_depth: Option<usize> = None;
            let mut v_buf = String::new();

            // 标题段落拼接（DrawingML <c:title>//<a:p>/<a:r>/<a:t>）
            let mut title_depth: Option<usize> = None;
            let mut para_depth: Option<usize> = None;
            let mut in_at_depth: Option<usize> = None;
            let mut para_buf = String::new();
            let mut title_ord = 0usize;

            let xml_res = self.xml(part, |node| {
                match node {
                    Node::Start(t) => {
                        depth += 1;
                        if depth == 1 {
                            root_ok = t.ns == CHART_NS && t.name == "chartSpace";
                            if !root_ok {
                                complete = false;
                            }
                            return Ok(());
                        }
                        if !root_ok {
                            return Ok(());
                        }
                        if t.ns == CHART_NS {
                            match t.name.as_str() {
                                "title" if title_depth.is_none() => {
                                    title_depth = Some(depth);
                                }
                                "ser" if series_depth.is_none() => {
                                    series_depth = Some(depth);
                                    series_count += 1;
                                }
                                "tx" if series_depth.is_some() && section.is_none() => {
                                    section = Some(("tx", depth));
                                }
                                "cat" | "xVal" if series_depth.is_some() && section.is_none() => {
                                    section = Some(("cat", depth));
                                }
                                "val" | "yVal" if series_depth.is_some() && section.is_none() => {
                                    section = Some(("val", depth));
                                }
                                "strCache" | "multiLvlStrCache"
                                    if section.is_some() && cache_kind.is_none() =>
                                {
                                    cache_kind = Some(("str", depth));
                                }
                                "numCache" if section.is_some() && cache_kind.is_none() => {
                                    cache_kind = Some(("num", depth));
                                }
                                "pt" if cache_kind.is_some() && pt_depth.is_none() => {
                                    pt_depth = Some(depth);
                                    pt_idx = t
                                        .attr("idx")
                                        .and_then(|s| s.parse::<usize>().ok())
                                        .unwrap_or(0);
                                }
                                "v" if section.is_some() && in_v_depth.is_none() => {
                                    in_v_depth = Some(depth);
                                    v_buf.clear();
                                }
                                _ => {}
                            }
                        } else if t.ns == DRAW_MAIN_NS && title_depth.is_some() {
                            match t.name.as_str() {
                                "p" if para_depth.is_none() => {
                                    para_depth = Some(depth);
                                    para_buf.clear();
                                }
                                "t" if para_depth.is_some() && in_at_depth.is_none() => {
                                    in_at_depth = Some(depth);
                                }
                                _ => {}
                            }
                        }
                    }
                    Node::Text(s) => {
                        if in_v_depth.is_some() {
                            append_text(&mut v_buf, s, limit)?;
                        } else if in_at_depth.is_some() {
                            append_text(&mut para_buf, s, limit)?;
                        }
                    }
                    Node::End => {
                        if in_v_depth == Some(depth) {
                            in_v_depth = None;
                            let trimmed = v_buf.trim();
                            if !trimmed.is_empty() {
                                let is_num = cache_kind.is_some_and(|(k, _)| k == "num");
                                let hits = match_value(matcher, trimmed, is_num)?;
                                if !hits.is_empty() {
                                    let (source, ordinal) = match section.map(|(s, _)| s) {
                                        Some("tx") => (TextSource::ChartSeriesName, series_count),
                                        Some("cat") => (
                                            TextSource::ChartCategory,
                                            series_count.saturating_mul(1_000_000) + pt_idx + 1,
                                        ),
                                        _ => (
                                            TextSource::ChartValue,
                                            series_count.saturating_mul(1_000_000) + pt_idx + 1,
                                        ),
                                    };
                                    emit(
                                        TextSite {
                                            part,
                                            sheet: single_sheet,
                                            area: None,
                                            ordinal,
                                            source,
                                        },
                                        &hits,
                                    )?;
                                }
                            }
                            v_buf.clear();
                        }
                        if in_at_depth == Some(depth) {
                            in_at_depth = None;
                        }
                        if para_depth == Some(depth) {
                            para_depth = None;
                            let trimmed = para_buf.trim();
                            if !trimmed.is_empty() {
                                title_ord += 1;
                                let hits = matcher.text(trimmed)?;
                                if !hits.is_empty() {
                                    emit(
                                        TextSite {
                                            part,
                                            sheet: single_sheet,
                                            area: None,
                                            ordinal: title_ord,
                                            source: TextSource::ChartTitle,
                                        },
                                        &hits,
                                    )?;
                                }
                            }
                            para_buf.clear();
                        }
                        if pt_depth == Some(depth) {
                            pt_depth = None;
                        }
                        if cache_kind.is_some_and(|(_, d)| d == depth) {
                            cache_kind = None;
                        }
                        if section.is_some_and(|(_, d)| d == depth) {
                            section = None;
                        }
                        if series_depth == Some(depth) {
                            series_depth = None;
                        }
                        if title_depth == Some(depth) {
                            title_depth = None;
                        }
                        depth -= 1;
                    }
                }
                Ok(())
            });

            match xml_res {
                Ok(()) => {
                    if !root_ok {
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

            scan.summaries.push(ChartSummary {
                part,
                users,
                series_count,
                complete,
            });
        }
        Ok(scan)
    }
}
