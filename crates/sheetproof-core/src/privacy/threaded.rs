//! 线程批注与人员信息检测器（X1-05）。
//! 独立检查人员显示名/用户标识（含孤立人员项），并在缺失人员关联时保留正文证据与覆盖缺口。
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

const THREADED_NS: &str = "http://schemas.microsoft.com/office/spreadsheetml/2018/threadedcomments";

#[derive(Default)]
pub(crate) struct ThreadedScan {
    pub checked_comment_parts: BTreeSet<usize>,
    pub checked_person_parts: BTreeSet<usize>,
    pub gaps: Vec<(usize, Option<Code>, Option<TextIssue>)>,
}

impl<R: Read + Seek> Workbook<'_, R> {
    pub(crate) fn scan_threaded_comments(
        &mut self,
        cat: &Catalog,
        objects: &ObjectInventory,
        matcher: &Matcher<'_>,
        mut emit: impl FnMut(TextSite, &[Hit]) -> Result<(), Code>,
    ) -> Result<ThreadedScan, Diagnostic> {
        let role = self.role();
        if role != Role::Published {
            return Err(Diagnostic {
                role,
                code: Code::InvalidSelection,
            });
        }
        let mut scan = ThreadedScan::default();
        let limit = self.control().budget().text_bytes;

        // 1. 扫描所有人员部件（含未被任何批注引用的孤立人员项）
        let person_parts: Vec<usize> = objects
            .parts
            .iter()
            .filter(|p| p.state == PartState::Review(ObjectKind::Person))
            .map(|p| p.part)
            .collect();

        let mut known_person_ids: BTreeSet<String> = BTreeSet::new();

        for part in person_parts {
            self.control().check(role)?;
            let mut depth = 0usize;
            let mut root_ok = false;
            let mut ordinal = 0usize;
            let mut complete = cat
                .item(part)
                .is_some_and(|i| !i.issues.iter().any(|x| matches!(x, Issue::Unreadable(_))));

            let res = self.xml(part, |node| {
                match node {
                    Node::Start(t) => {
                        depth += 1;
                        if depth == 1 {
                            root_ok = t.ns == THREADED_NS && t.name == "personList";
                            if !root_ok {
                                complete = false;
                            }
                            return Ok(());
                        }
                        if root_ok && depth == 2 && t.ns == THREADED_NS && t.name == "person" {
                            ordinal += 1;
                            if let Some(id) = t.attr("id").filter(|s| !s.trim().is_empty()) {
                                known_person_ids.insert(id.to_owned());
                            }
                            for attr in ["displayName", "userId"] {
                                if let Some(val) = t.attr(attr).filter(|s| !s.trim().is_empty()) {
                                    let hits = matcher.text(val)?;
                                    if !hits.is_empty() {
                                        emit(
                                            TextSite {
                                                part,
                                                sheet: None,
                                                area: None,
                                                ordinal,
                                                source: TextSource::ThreadedPerson,
                                            },
                                            &hits,
                                        )?;
                                    }
                                }
                            }
                        }
                    }
                    Node::Text(_) => {}
                    Node::End => {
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
            if complete && cat.item(part).is_some_and(|i| i.reachable) {
                scan.checked_person_parts.insert(part);
            }
        }

        // 2. 扫描所有线程批注部件
        let mut comment_parts: BTreeSet<usize> = cat.candidates(Kind::ThreadedComments).collect();
        for p in &objects.parts {
            if p.state == PartState::Review(ObjectKind::ThreadedComment) {
                comment_parts.insert(p.part);
            }
        }

        for part in comment_parts {
            self.control().check(role)?;
            let mut parents = cat.graph().incoming(part).filter_map(|(src, _, edge)| {
                let Source::Part(id) = src else { return None };
                (matches!(edge.relation_name(), "threadedComment" | "threadedComments")
                    && cat.item(id)?.kind == Kind::Worksheet)
                    .then_some(id)
            });
            let sheet = parents.next().filter(|_| parents.next().is_none());
            let mut complete = sheet.is_some()
                && cat.item(part).is_some_and(|i| {
                    i.reachable && !i.issues.iter().any(|x| matches!(x, Issue::Unreadable(_)))
                });
            if sheet.is_none() {
                scan.gaps.push((part, None, Some(TextIssue::Unbound)));
            }

            let mut depth = 0usize;
            let mut root_ok = false;
            let mut ordinal = 0usize;
            let mut area: Option<CellRange> = None;
            let mut in_text = false;
            let mut text_buf = String::new();

            let res = self.xml(part, |node| {
                match node {
                    Node::Start(t) => {
                        depth += 1;
                        if depth == 1 {
                            root_ok = t.ns == THREADED_NS && t.name == "ThreadedComments";
                            if !root_ok {
                                complete = false;
                            }
                            return Ok(());
                        }
                        if !root_ok {
                            return Ok(());
                        }
                        if depth == 2 && t.ns == THREADED_NS && t.name == "threadedComment" {
                            ordinal += 1;
                            area = t
                                .attr("ref")
                                .and_then(CellRange::parse)
                                .filter(|a| a.first_row == a.last_row && a.first_col == a.last_col);
                            if area.is_none() {
                                scan.gaps
                                    .push((part, None, Some(TextIssue::InvalidLocation)));
                                complete = false;
                            }
                            match t.attr("personId").filter(|s| !s.trim().is_empty()) {
                                Some(pid) if known_person_ids.contains(pid) => {}
                                _ => {
                                    // 人员关系丢失时记录缺口，但绝不跳过正文扫描
                                    scan.gaps.push((part, None, Some(TextIssue::AuthorIndex)));
                                    complete = false;
                                }
                            }
                        } else if depth == 3 && t.ns == THREADED_NS && t.name == "text" {
                            in_text = true;
                            text_buf.clear();
                        }
                    }
                    Node::Text(s) if in_text => {
                        append_text(&mut text_buf, s, limit)?;
                    }
                    Node::Text(_) => {}
                    Node::End => {
                        if depth == 3 && in_text {
                            in_text = false;
                            if !text_buf.trim().is_empty() {
                                let hits = matcher.text(&text_buf)?;
                                if !hits.is_empty() {
                                    emit(
                                        TextSite {
                                            part,
                                            sheet,
                                            area,
                                            ordinal,
                                            source: TextSource::ThreadedCommentBody,
                                        },
                                        &hits,
                                    )?;
                                }
                            }
                            text_buf.clear();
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
                scan.checked_comment_parts.insert(part);
            }
        }
        Ok(scan)
    }
}
