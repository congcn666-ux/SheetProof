//! 附加文本的证据仅保留受控来源和部件坐标。
use super::{charge, Hit, Matcher};
use crate::{
    engine::{Code, Diagnostic, Role},
    package::{
        xml::{append_text, Node},
        Catalog, Kind, Source, Workbook, MAIN_NS,
    },
    spreadsheet::{CellRange, InlineText},
};
use std::{
    collections::BTreeSet,
    io::{Read, Seek},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum TextSource {
    CommentAuthor(usize),
    CommentBody(Option<usize>),
    SheetName,
    DefinedName,
    DefinedText,
    Creator,
    Title,
    ModifiedBy,
    Description,
    CoreText,
    RevisionProperty,
    CustomName,
    CustomText,
    FormulaLiteral,
    LinkDisplay,
    LinkTarget,
    LinkLocation,
    LinkTooltip,
    ChartTitle,
    ChartSeriesName,
    ChartCategory,
    ChartValue,
    ThreadedCommentBody,
    ThreadedPerson,
    ExternalSheetName,
    ExternalDefinedName,
    ExternalCacheCell,
    ExternalLinkTarget,
    DrawingText,
    DrawingTitle,
    DrawingAltText,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum TextIssue {
    Threaded,
    AuthorIndex,
    Unbound,
    Unsupported,
    InvalidLocation,
    DynamicFormula,
}
#[derive(Clone, Copy, Debug)]
pub struct TextSite {
    pub part: usize,
    pub sheet: Option<usize>,
    pub area: Option<CellRange>,
    pub ordinal: usize,
    pub source: TextSource,
}
#[derive(Default)]
pub struct TextScan {
    pub gaps: BTreeSet<(usize, TextIssue)>,
}
impl<R: Read + Seek> Workbook<'_, R> {
    pub fn scan_comments(
        &mut self,
        cat: &Catalog,
        matcher: &Matcher<'_>,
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
        for id in cat.candidates(Kind::ThreadedComments) {
            scan.gaps.insert((id, TextIssue::Threaded));
        }
        for part in cat.candidates(Kind::Comments) {
            let mut parents = cat.graph().incoming(part).filter_map(|(src, _, edge)| {
                let Source::Part(id) = src else { return None };
                (edge.office_kind() == Some("comments") && cat.item(id)?.kind == Kind::Worksheet)
                    .then_some(id)
            });
            let sheet = parents.next().filter(|_| parents.next().is_none());
            if sheet.is_none() {
                scan.gaps.insert((part, TextIssue::Unbound));
            }
            let mut left = matcher.bytes_left;
            let mut authors: Vec<(Vec<Hit>, Option<CellRange>)> = Vec::new();
            let mut author = None;
            let mut list = false;
            let mut comment = false;
            let mut names = false;
            let mut body = None;
            let mut ordinal = 0;
            let mut area = None;
            let mut author_id = None;
            let mut depth = 0;
            self.xml(part, |node| {
                let end = matches!(node, Node::End);
                if let Node::Start(ref t) = node {
                    depth += 1;
                    let local = if t.ns == MAIN_NS { t.name.as_str() } else { "" };
                    match (depth, local) {
                        (2, "authors") => names = true,
                        (2, "commentList") => list = true,
                        (3, "author") if names => author = Some(String::new()),
                        (3, "comment") if list => {
                            comment = true;
                            ordinal += 1;
                            area = t
                                .attr("ref")
                                .and_then(CellRange::parse)
                                .filter(|a| a.first_row == a.last_row && a.first_col == a.last_col);
                            if area.is_none() {
                                scan.gaps.insert((part, TextIssue::InvalidLocation));
                            }
                            author_id = t
                                .attr("authorId")
                                .and_then(|s| s.parse::<usize>().ok())
                                .filter(|&i| i < authors.len());
                            if let Some(i) = author_id {
                                authors[i].1 = authors[i].1.or(area);
                            } else {
                                scan.gaps.insert((part, TextIssue::AuthorIndex));
                            }
                        }
                        (4, "text") if comment => body = Some(InlineText::new(limit)),
                        (2..=4, _) => {
                            scan.gaps.insert((part, TextIssue::Unsupported));
                        }
                        _ => {}
                    }
                }
                if let Some(builder) = body.as_mut() {
                    builder.accept(node, "text")?;
                    if end && depth == 4 {
                        let rich = body.take().ok_or(Code::InvalidStrings)?.finish()?;
                        if rich.has_extension || !rich.phonetic.is_empty() {
                            scan.gaps.insert((part, TextIssue::Unsupported));
                        }
                        let hits = matcher.text(&rich.text)?;
                        if !hits.is_empty() {
                            emit(
                                TextSite {
                                    part,
                                    sheet,
                                    area,
                                    ordinal,
                                    source: TextSource::CommentBody(author_id),
                                },
                                &hits,
                            )?;
                        }
                    }
                } else if let Some(name) = author.as_mut() {
                    if let Node::Text(s) = node {
                        append_text(name, s, limit)?;
                    }
                    if end && depth == 3 {
                        let hits = matcher.text(name)?;
                        charge(
                            &mut left,
                            128 + hits.capacity() * std::mem::size_of::<Hit>(),
                        )?;
                        authors.push((hits, None));
                        author = None;
                    }
                }
                if end {
                    if depth == 3 {
                        comment = false;
                    }
                    if depth == 2 {
                        names = false;
                        list = false;
                    }
                    depth -= 1;
                }
                Ok(())
            })?;
            for (i, (hits, area)) in authors.into_iter().enumerate() {
                if !hits.is_empty() {
                    emit(
                        TextSite {
                            part,
                            sheet,
                            area,
                            ordinal: i + 1,
                            source: TextSource::CommentAuthor(i),
                        },
                        &hits,
                    )
                    .map_err(|code| Diagnostic { role, code })?;
                }
            }
        }
        Ok(scan)
    }
}

const CORE: &str = "http://schemas.openxmlformats.org/package/2006/metadata/core-properties";
const DC: &str = "http://purl.org/dc/elements/1.1/";
const CUSTOM: &str = "http://schemas.openxmlformats.org/officeDocument/2006/custom-properties";
const VT: &str = "http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes";

impl<R: Read + Seek> Workbook<'_, R> {
    pub fn scan_metadata(
        &mut self,
        cat: &Catalog,
        matcher: &Matcher<'_>,
        mut emit: impl FnMut(TextSite, &[Hit]) -> Result<(), Code>,
    ) -> Result<TextScan, Diagnostic> {
        use TextSource::*;
        let role = self.role();
        if role != Role::Published {
            return Err(Diagnostic {
                role,
                code: Code::InvalidSelection,
            });
        }
        let mut scan = TextScan::default();
        let limit = self.control().budget().text_bytes;
        let book = self.workbook_id();
        let sheets = self.sheet_map(cat)?.sheets;
        let mut check = |site: TextSite, value: &str| {
            let hits = matcher.text(value)?;
            if !hits.is_empty() {
                emit(site, &hits)?;
            }
            Ok::<(), Code>(())
        };
        for sheet in &sheets {
            check(
                TextSite {
                    part: book,
                    sheet: sheet.part,
                    area: None,
                    ordinal: sheet.order as usize,
                    source: SheetName,
                },
                &sheet.name,
            )
            .map_err(|code| Diagnostic { role, code })?;
        }
        for item in cat.items().iter().filter(|p| {
            matches!(
                p.kind,
                Kind::Workbook | Kind::CoreProperties | Kind::CustomProperties
            )
        }) {
            let part = item.ordinal;
            let mut depth = 0;
            let mut ordinal = 0;
            let mut active = false;
            let mut pending = None;
            let mut buf = String::new();
            self.xml(part, |node| {
                match node {
                    Node::Start(t) => {
                        depth += 1;
                        if depth == 2 {
                            active = false;
                            ordinal += 1;
                        }
                        let site = |source| TextSite {
                            part,
                            sheet: None,
                            area: None,
                            ordinal,
                            source,
                        };
                        match (item.kind, depth, t.ns.as_str(), t.name.as_str()) {
                            (Kind::Workbook,2,"http://schemas.microsoft.com/office/spreadsheetml/2014/revision","revisionPtr")=>{
                                let rev6="http://schemas.microsoft.com/office/spreadsheetml/2016/revision6";
                                let rev10="http://schemas.microsoft.com/office/spreadsheetml/2016/revision10";
                                let mut known=0;
                                for (ns,key) in [("","revIDLastSave"),("","documentId"),(rev6,"coauthVersionLast"),(rev6,"coauthVersionMax"),(rev10,"uidLastSave")]{
                                    if let Some(value)=t.attr_ns(ns,key){known+=1;check(site(RevisionProperty),value)?;}
                                }
                                if known!=t.attr_count(){scan.gaps.insert((part,TextIssue::Unsupported));}
                            }
                            (Kind::Workbook, 2, MAIN_NS, "definedNames") => {
                                active = true;
                                ordinal = 0;
                            }
                            (Kind::Workbook, 3, MAIN_NS, "definedName") if active => {
                                ordinal += 1;
                                let mut s = TextSite {
                                    part,
                                    sheet: None,
                                    area: None,
                                    ordinal,
                                    source: DefinedName,
                                };
                                if let Some(v) = t.attr("localSheetId") {
                                    s.sheet = v
                                        .parse::<usize>()
                                        .ok()
                                        .and_then(|n| sheets.get(n))
                                        .and_then(|p| p.part);
                                    if s.sheet.is_none() {
                                        scan.gaps.insert((part, TextIssue::Unbound));
                                    }
                                }
                                if let Some(name) = t.attr("name") {
                                    check(s, name)?
                                } else {
                                    scan.gaps.insert((part, TextIssue::Unsupported));
                                }
                                pending = Some((
                                    depth,
                                    TextSite {
                                        source: DefinedText,
                                        ..s
                                    },
                                ));
                            }
                            (Kind::CoreProperties, 2, ns, name) => {
                                let source = match (ns, name) {
                                    (DC, "creator") => Creator,
                                    (DC, "title") => Title,
                                    (DC, "description") => Description,
                                    (CORE, "lastModifiedBy") => ModifiedBy,
                                    (CORE | DC | "http://purl.org/dc/terms/", _) => CoreText,
                                    _ => {
                                        scan.gaps.insert((part, TextIssue::Unsupported));
                                        return Ok(());
                                    }
                                };
                                pending = Some((depth, site(source)));
                            }
                            (Kind::CustomProperties, 2, CUSTOM, "property") => {
                                active = true;
                                if let Some(name) = t.attr("name") {
                                    check(site(CustomName), name)?
                                }
                            }
                            (Kind::CustomProperties, 3, VT, "lpwstr" | "lpstr" | "bstr")
                                if active =>
                            {
                                pending = Some((depth, site(CustomText)));
                            }
                            (
                                Kind::CustomProperties,
                                3,
                                VT,
                                "bool" | "i4" | "r8" | "filetime" | "date" | "int",
                            ) if active => {}
                            (Kind::CustomProperties, _, _, _) if depth >= 2 => {
                                scan.gaps.insert((part, TextIssue::Unsupported));
                                pending = None;
                                buf.clear();
                            }
                            _ if pending.is_some() => {
                                scan.gaps.insert((part, TextIssue::Unsupported));
                                pending = None;
                                buf.clear();
                            }
                            _ => {}
                        }
                    }
                    Node::Text(s) if pending.is_some() => append_text(&mut buf, s, limit)?,
                    Node::End => {
                        if let Some((n, site)) = pending {
                            if n == depth {
                                check(site, &buf)?;
                                buf.clear();
                                pending = None;
                            }
                        }
                        depth -= 1;
                    }
                    _ => {}
                }
                Ok(())
            })?;
        }
        Ok(scan)
    }
}
