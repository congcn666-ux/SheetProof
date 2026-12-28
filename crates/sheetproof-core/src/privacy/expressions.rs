//! 仅读取包内公式常量和超链接文本。保存结果由 scan_sheets 的 formula_cache 标识。
use super::{charge, Hit, Matcher, TextIssue, TextScan, TextSite, TextSource};
use crate::{
    engine::{Code, Diagnostic, Role},
    package::{
        xml::{append_text, Node},
        Catalog, Kind, Source, Workbook, MAIN_NS, OFFICE_NS,
    },
    spreadsheet::{CellRange, WorksheetEvent as Event},
};
use std::{
    collections::BTreeMap,
    io::{Read, Seek},
};

fn literals(raw: &str, mut visit: impl FnMut(&str) -> Result<(), Code>) -> Result<bool, Code> {
    let mut quoted = None;
    let mut text = String::new();
    let mut chars = raw.chars().peekable();
    let mut unresolved = raw.is_empty();
    let mut token = String::new();
    while let Some(c) = chars.next() {
        if let Some(q) = quoted {
            if c == q {
                if chars.peek() == Some(&q) {
                    chars.next();
                    text.push(q);
                } else {
                    if q == '"' {
                        visit(&text)?;
                    }
                    text.clear();
                    quoted = None;
                }
            } else {
                text.push(c)
            }
        } else if c == '"' || c == '\'' {
            quoted = Some(c);
            token.clear();
        } else if c.is_ascii_alphanumeric() {
            token.push(c.to_ascii_uppercase());
        } else if !c.is_whitespace() {
            if c == '&'
                || (c == '('
                    && matches!(
                        token.as_str(),
                        "CONCAT" | "CONCATENATE" | "TEXTJOIN" | "CHAR" | "UNICHAR" | "INDIRECT"
                    ))
            {
                unresolved = true;
            }
            token.clear();
        }
    }
    Ok(unresolved || quoted.is_some())
}
impl<R: Read + Seek> Workbook<'_, R> {
    pub fn scan_expressions(
        &mut self,
        cat: &Catalog,
        index: &Matcher<'_>,
        mut emit: impl FnMut(TextSite, &[Hit]) -> Result<(), Code>,
    ) -> Result<TextScan, Diagnostic> {
        let role = self.role();
        if role != Role::Published {
            return Err(Diagnostic {
                role,
                code: Code::InvalidSelection,
            });
        }
        let mut scan = TextScan::default();
        let limit = self.control().budget().text_bytes;
        let mut left = index.bytes_left;
        let mut sites = BTreeMap::new();
        let mut check = |site: TextSite, text: &str| {
            let hits = index.text(text)?;
            if !hits.is_empty() {
                emit(site, &hits)?;
            }
            Ok::<(), Code>(())
        };
        for part in cat.candidates(Kind::Worksheet) {
            let mut area = None;
            let mut formula = None;
            let mut depth = 0;
            let mut ordinal = 0;
            self.walk_sheet(part, |event| {
                match event {
                    Event::CellStart(p, _) => {
                        area = Some(CellRange {
                            first_row: p.row,
                            last_row: p.row,
                            first_col: p.column,
                            last_col: p.column,
                        });
                        depth = 0;
                    }
                    Event::Content(Node::Start(t)) => {
                        if depth == 0 && t.ns == MAIN_NS && t.name == "f" {
                            formula = Some(String::new());
                            if !matches!(t.attr("t"), None | Some("normal")) {
                                scan.gaps.insert((part, TextIssue::DynamicFormula));
                            }
                        }
                        depth += 1;
                    }
                    Event::Content(Node::Text(s)) => {
                        if let Some(buf) = formula.as_mut() {
                            append_text(buf, s, limit)?;
                        }
                    }
                    Event::Content(Node::End) => {
                        depth -= 1;
                        if depth == 0 {
                            if let Some(s) = formula.take() {
                                let unresolved = literals(&s, |text| {
                                    ordinal += 1;
                                    check(
                                        TextSite {
                                            part,
                                            sheet: Some(part),
                                            area,
                                            ordinal,
                                            source: TextSource::FormulaLiteral,
                                        },
                                        text,
                                    )
                                })?;
                                if unresolved {
                                    scan.gaps.insert((part, TextIssue::DynamicFormula));
                                }
                            }
                        }
                    }
                    Event::Hyperlink(t) => {
                        ordinal += 1;
                        let area = t.attr("ref").and_then(CellRange::parse);
                        if area.is_none() {
                            scan.gaps.insert((part, TextIssue::InvalidLocation));
                        }
                        for (attr, source) in [
                            ("display", TextSource::LinkDisplay),
                            ("location", TextSource::LinkLocation),
                            ("tooltip", TextSource::LinkTooltip),
                        ] {
                            if let Some(s) = t.attr(attr) {
                                check(
                                    TextSite {
                                        part,
                                        sheet: Some(part),
                                        area,
                                        ordinal,
                                        source,
                                    },
                                    s,
                                )?;
                            }
                        }
                        if let Some(id) = t.attr_ns(OFFICE_NS, "id") {
                            let src = Source::Part(part);
                            if cat.graph().edge(src, id).and_then(|e| e.office_kind())
                                != Some("hyperlink")
                            {
                                scan.gaps.insert((part, TextIssue::Unbound));
                            } else {
                                charge(&mut left, 128 + id.len())?;
                                sites
                                    .entry((src, id.to_owned()))
                                    .or_insert_with(Vec::new)
                                    .push(area);
                            }
                        }
                    }
                    _ => {}
                }
                Ok(())
            })?;
        }
        let control = self.control();
        // 图不保留外部地址。仅在 XML 事件生命周期内匹配目标，不创建网络或文件句柄。
        for (owner, part) in cat.graph().tables() {
            if !cat
                .graph()
                .edges(owner)
                .any(|(_, e)| e.office_kind() == Some("hyperlink"))
            {
                continue;
            }
            let mut ordinal = 0;
            self.xml(part, |node| {
                let Node::Start(t) = node else { return Ok(()) };
                let Some(id) = t.attr("Id") else {
                    return Ok(());
                };
                if cat.graph().edge(owner, id).and_then(|e| e.office_kind()) != Some("hyperlink") {
                    return Ok(());
                }
                let text = t.attr("Target").ok_or(Code::InvalidRelationship)?;
                let sheet = match owner {
                    Source::Part(n) if cat.item(n).is_some_and(|p| p.kind == Kind::Worksheet) => {
                        Some(n)
                    }
                    _ => None,
                };
                let locations = sites.remove(&(owner, id.to_owned())).unwrap_or_else(|| {
                    scan.gaps.insert((part, TextIssue::Unbound));
                    vec![None]
                });
                let hits = index.text(text)?;
                for area in locations {
                    ordinal += 1;
                    if hits.is_empty() {
                        continue;
                    }
                    control.check(role).map_err(|e| e.code)?;
                    emit(
                        TextSite {
                            part,
                            sheet,
                            area,
                            ordinal,
                            source: TextSource::LinkTarget,
                        },
                        &hits,
                    )?;
                }
                Ok(())
            })?;
        }
        Ok(scan)
    }
}
