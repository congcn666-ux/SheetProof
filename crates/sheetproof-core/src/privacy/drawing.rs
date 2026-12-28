//! 绘图文字检测器（X1-07）。
//! 按锚点关联形状，拼接同段文本 run（跨样式可命中），独立检查标题与替代文字；缺锚点绝不伪造坐标。
//! 旁边位图部件保持 `PartState::Review(ObjectKind::Image)`，继续提示 OCR 未覆盖。
use super::{
    Hit, Matcher, ObjectInventory, ObjectKind, PartState, TextIssue, TextSite, TextSource,
};
use crate::{
    engine::{Code, Diagnostic, Role},
    package::{
        xml::{append_text, Node},
        Catalog, Issue, Kind, Source, Workbook,
    },
    spreadsheet::CellRange,
};
use std::{
    collections::BTreeSet,
    io::{Read, Seek},
};

const XDR_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing";
const DML_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";

#[derive(Default)]
pub(crate) struct DrawingScan {
    pub checked_parts: BTreeSet<usize>,
    pub gaps: Vec<(usize, Option<Code>, Option<TextIssue>)>,
}

impl<R: Read + Seek> Workbook<'_, R> {
    pub(crate) fn scan_drawings(
        &mut self,
        cat: &Catalog,
        objects: &ObjectInventory,
        matcher: &Matcher<'_>,
        mut emit: impl FnMut(TextSite, &[Hit]) -> Result<(), Code>,
    ) -> Result<DrawingScan, Diagnostic> {
        let role = self.role();
        if role != Role::Published {
            return Err(Diagnostic {
                role,
                code: Code::InvalidSelection,
            });
        }
        let mut scan = DrawingScan::default();
        let limit = self.control().budget().text_bytes;

        let drawing_parts: Vec<usize> = objects
            .parts
            .iter()
            .filter(|p| p.state == PartState::Review(ObjectKind::Drawing))
            .map(|p| p.part)
            .collect();

        for part in drawing_parts {
            self.control().check(role)?;
            let mut parents = cat.graph().incoming(part).filter_map(|(src, _, edge)| {
                let Source::Part(id) = src else { return None };
                (edge.relation_name() == "drawing" && cat.item(id)?.kind == Kind::Worksheet)
                    .then_some(id)
            });
            let sheet = parents.next().filter(|_| parents.next().is_none());
            let mut complete = sheet.is_some()
                && cat.item(part).is_some_and(|item| {
                    item.reachable
                        && !item
                            .issues
                            .iter()
                            .any(|i| matches!(i, Issue::Unreadable(_)))
                });
            if sheet.is_none() {
                scan.gaps.push((part, None, Some(TextIssue::Unbound)));
            }

            let mut depth = 0usize;
            let mut root_ok = false;
            let mut anchor_depth: Option<usize> = None;
            let mut from_depth: Option<usize> = None;
            let mut coord_field: Option<usize> = None; // 0=row, 1=col
            let mut coord_buf = String::new();
            let mut anchor_pos = [0u32; 2];
            let mut anchor_area: Option<CellRange> = None;

            let mut para_depth: Option<usize> = None;
            let mut in_t_depth: Option<usize> = None;
            let mut para_buf = String::new();
            let mut ordinal = 0usize;

            let res = self.xml(part, |node| {
                match node {
                    Node::Start(t) => {
                        depth += 1;
                        if depth == 1 {
                            root_ok = t.ns == XDR_NS && t.name == "wsDr";
                            if !root_ok {
                                complete = false;
                            }
                            return Ok(());
                        }
                        if !root_ok {
                            return Ok(());
                        }
                        if depth == 2
                            && t.ns == XDR_NS
                            && matches!(
                                t.name.as_str(),
                                "oneCellAnchor" | "twoCellAnchor" | "absoluteAnchor"
                            )
                        {
                            anchor_depth = Some(depth);
                            anchor_pos = [0, 0];
                            anchor_area = None;
                        } else if anchor_depth.is_some()
                            && depth == 3
                            && t.ns == XDR_NS
                            && t.name == "from"
                        {
                            from_depth = Some(depth);
                        } else if from_depth.is_some() && depth == 4 && t.ns == XDR_NS {
                            coord_field = match t.name.as_str() {
                                "row" => Some(0),
                                "col" => Some(1),
                                _ => None,
                            };
                            coord_buf.clear();
                        }

                        // 独立检查对象标题与替代文字（cNvPr name / title / descr）
                        if (t.ns == XDR_NS || t.ns == DML_NS) && t.name == "cNvPr" {
                            for attr in ["name", "title"] {
                                if let Some(val) = t.attr(attr).filter(|s| !s.trim().is_empty()) {
                                    ordinal += 1;
                                    let hits = matcher.text(val)?;
                                    if !hits.is_empty() {
                                        emit(
                                            TextSite {
                                                part,
                                                sheet,
                                                area: anchor_area,
                                                ordinal,
                                                source: TextSource::DrawingTitle,
                                            },
                                            &hits,
                                        )?;
                                    }
                                }
                            }
                            if let Some(descr) = t.attr("descr").filter(|s| !s.trim().is_empty()) {
                                ordinal += 1;
                                let hits = matcher.text(descr)?;
                                if !hits.is_empty() {
                                    emit(
                                        TextSite {
                                            part,
                                            sheet,
                                            area: anchor_area,
                                            ordinal,
                                            source: TextSource::DrawingAltText,
                                        },
                                        &hits,
                                    )?;
                                }
                            }
                        }

                        // 拼接同段 <a:p> 中的所有文本 run（<a:t>）
                        if t.ns == DML_NS {
                            match t.name.as_str() {
                                "p" if para_depth.is_none() => {
                                    para_depth = Some(depth);
                                    para_buf.clear();
                                }
                                "t" if para_depth.is_some() && in_t_depth.is_none() => {
                                    in_t_depth = Some(depth);
                                }
                                "br" if para_depth.is_some() => {
                                    append_text(&mut para_buf, "\n", limit)?;
                                }
                                _ => {}
                            }
                        }
                    }
                    Node::Text(s) => {
                        if coord_field.is_some() {
                            append_text(&mut coord_buf, s, 32)?;
                        } else if in_t_depth.is_some() {
                            append_text(&mut para_buf, s, limit)?;
                        }
                    }
                    Node::End => {
                        if from_depth.is_some() && depth == 4 {
                            if let Some(idx) = coord_field.take() {
                                anchor_pos[idx] = coord_buf
                                    .trim()
                                    .parse::<u32>()
                                    .ok()
                                    .and_then(|n| n.checked_add(1))
                                    .unwrap_or(0);
                            }
                            coord_buf.clear();
                        }
                        if from_depth == Some(depth) {
                            from_depth = None;
                            // 仅当行列均在合法范围内才生成锚点坐标，缺锚点绝不伪造
                            if (1..=1_048_576).contains(&anchor_pos[0])
                                && (1..=16_384).contains(&anchor_pos[1])
                            {
                                anchor_area = Some(CellRange {
                                    first_row: anchor_pos[0],
                                    last_row: anchor_pos[0],
                                    first_col: anchor_pos[1] as u16,
                                    last_col: anchor_pos[1] as u16,
                                });
                            }
                        }
                        if in_t_depth == Some(depth) {
                            in_t_depth = None;
                        }
                        if para_depth == Some(depth) {
                            para_depth = None;
                            if !para_buf.trim().is_empty() {
                                ordinal += 1;
                                let hits = matcher.text(&para_buf)?;
                                if !hits.is_empty() {
                                    emit(
                                        TextSite {
                                            part,
                                            sheet,
                                            area: anchor_area,
                                            ordinal,
                                            source: TextSource::DrawingText,
                                        },
                                        &hits,
                                    )?;
                                }
                            }
                            para_buf.clear();
                        }
                        if anchor_depth == Some(depth) {
                            anchor_depth = None;
                            anchor_area = None;
                        }
                        depth -= 1;
                    }
                }
                Ok(())
            });

            match res {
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
            if complete {
                scan.checked_parts.insert(part);
            }
        }
        Ok(scan)
    }
}
