//! 缓存字典是每字段的有序槽位表。仅保留类型、证据和引用次数。
use super::{charge, Hit, Matcher, ValueKind};
use crate::{
    engine::{Code, Diagnostic},
    package::{
        xml::{Node, Tag},
        Workbook, MAIN_NS,
    },
};
use std::{
    collections::BTreeSet,
    io::{Read, Seek},
};
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum CacheIssue {
    FieldCount,
    ItemCount,
    InvalidItem,
    Layout,
    InvalidIndex,
    RecordWidth,
    RecordCount,
    Relationship,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CacheKind {
    Text,
    Number,
    Date,
    Boolean,
    Error,
    Missing,
    Invalid,
}
pub struct CacheItem {
    pub kind: CacheKind,
    pub hits: Vec<Hit>,
    pub references: u64,
}
pub struct CacheField {
    pub name: String,
    pub items: Vec<CacheItem>,
    pub declared: Option<usize>,
}
pub struct CacheDictionary {
    pub definition: usize,
    bytes_left: usize,
    pub fields: Vec<CacheField>,
    pub issues: BTreeSet<CacheIssue>,
    pub declared: Option<usize>,
}
fn literal(tag: &Tag, index: &Matcher<'_>) -> Result<CacheItem, Code> {
    use CacheKind::*;
    let (kind, hits) = match (tag.ns.as_str(), tag.name.as_str(), tag.attr("v")) {
        (MAIN_NS, "m", None) => (Missing, Vec::new()),
        (MAIN_NS, "s", Some(v)) => (Text, index.text(v)?),
        (MAIN_NS, "n", Some(v)) if crate::spreadsheet::numeric(v) => {
            (Number, index.whole(ValueKind::Number, v)?)
        }
        (MAIN_NS, "d", Some(v)) if !v.is_empty() => (Date, index.whole(ValueKind::IsoDate, v)?),
        (MAIN_NS, "b", Some("0" | "false")) => (Boolean, index.whole(ValueKind::Boolean, "0")?),
        (MAIN_NS, "b", Some("1" | "true")) => (Boolean, index.whole(ValueKind::Boolean, "1")?),
        (MAIN_NS, "e", Some(_)) => (Error, Vec::new()),
        _ => (Invalid, Vec::new()),
    };
    Ok(CacheItem {
        kind,
        hits,
        references: 0,
    })
}
fn count(t: &Tag, issue: CacheIssue, issues: &mut BTreeSet<CacheIssue>) -> Option<usize> {
    let raw = t.attr("count")?;
    let parsed = raw.parse().ok();
    if parsed.is_none() {
        issues.insert(issue);
    }
    parsed
}
impl<R: Read + Seek> Workbook<'_, R> {
    pub fn cache_dictionary(
        &mut self,
        definition: usize,
        index: &Matcher<'_>,
    ) -> Result<CacheDictionary, Diagnostic> {
        let mut out = CacheDictionary {
            definition,
            bytes_left: 0,
            fields: Vec::new(),
            issues: BTreeSet::new(),
            declared: None,
        };
        let mut left = index.bytes_left;
        let mut source = None;
        let mut seen = false;
        let mut fields = false;
        let mut field = false;
        let mut shared = false;
        let mut seen_shared = false;
        let mut depth = 0;
        self.xml(definition, |node| {
            match node {
                Node::Start(t) => {
                    depth += 1;
                    let local = if t.ns == MAIN_NS { t.name.as_str() } else { "" };
                    match (depth, local) {
                        (1, "pivotCacheDefinition") => {}
                        (1, _) => return Err(Code::InvalidRelationship),
                        (2, "cacheSource") => {
                            if source.is_some() {
                                out.issues.insert(CacheIssue::Layout);
                            }
                            source = Some(t.attr("type") == Some("worksheet"));
                        }
                        (2, "cacheFields") => {
                            if seen {
                                out.issues.insert(CacheIssue::Layout);
                            }
                            fields = true;
                            seen = true;
                            out.declared = count(&t, CacheIssue::FieldCount, &mut out.issues);
                        }
                        (3, "cacheField") if fields => {
                            field = true;
                            seen_shared = false;
                            let name = t.attr("name").unwrap_or("");
                            if name.is_empty()
                                || t.attr("formula").is_some()
                                || !matches!(t.attr("databaseField"), None | Some("true" | "1"))
                            {
                                out.issues.insert(CacheIssue::Layout);
                            }
                            charge(&mut left, 160 + name.len())?;
                            out.fields.push(CacheField {
                                name: name.to_owned(),
                                items: Vec::new(),
                                declared: None,
                            });
                        }
                        (3, _) if fields => {
                            out.issues.insert(CacheIssue::Layout);
                        }
                        (4, "sharedItems") if field => {
                            if seen_shared {
                                out.issues.insert(CacheIssue::Layout);
                            }
                            shared = true;
                            seen_shared = true;
                            let f = out.fields.last_mut().ok_or(Code::InvalidXml)?;
                            f.declared = count(&t, CacheIssue::ItemCount, &mut out.issues);
                        }
                        (4, "fieldGroup" | "mpMap") if field => {
                            out.issues.insert(CacheIssue::Layout);
                        }
                        (5, _) if shared => {
                            let item = literal(&t, index)?;
                            if item.kind == CacheKind::Invalid {
                                out.issues.insert(CacheIssue::InvalidItem);
                            }
                            charge(
                                &mut left,
                                96 + item.hits.capacity() * std::mem::size_of::<Hit>(),
                            )?;
                            out.fields
                                .last_mut()
                                .ok_or(Code::InvalidXml)?
                                .items
                                .push(item);
                        }
                        _ => {}
                    }
                }
                Node::End => {
                    match depth {
                        4 => shared = false,
                        3 => field = false,
                        2 => fields = false,
                        _ => {}
                    }
                    depth -= 1;
                }
                _ => {}
            }
            Ok(())
        })?;
        if source != Some(true) || out.fields.is_empty() {
            out.issues.insert(CacheIssue::Layout);
        }
        if out.declared.is_some_and(|n| n != out.fields.len()) {
            out.issues.insert(CacheIssue::FieldCount);
        }
        if out
            .fields
            .iter()
            .any(|f| f.declared.is_some_and(|n| n != f.items.len()))
        {
            out.issues.insert(CacheIssue::ItemCount);
        }
        out.bytes_left = left;
        Ok(out)
    }
}

#[derive(Clone, Copy)]
pub struct RecordSite {
    pub part: usize,
    /// 记录从 1 开始，字段和字典槽位从 0 开始。
    pub row: u64,
    pub field: usize,
    pub slot: Option<usize>,
    pub kind: CacheKind,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RecordCoverage {
    Complete,
    NotSaved,
    Missing,
    Partial,
    Unreadable(Code),
}
impl CacheReport {
    pub fn count_label(&self) -> Option<String> {
        match self.coverage {
            RecordCoverage::Complete => Some(format!("{} 条", self.matched_rows)),
            RecordCoverage::Partial | RecordCoverage::Unreadable(_) if self.matched_rows > 0 => {
                Some(format!("至少 {} 条", self.matched_rows))
            }
            _ => None,
        }
    }
}
pub struct CacheReport {
    pub coverage: RecordCoverage,
    pub dictionary: CacheDictionary,
    pub rows: u64,
    pub matched_rows: u64,
    pub distinct_record_values: usize,
    pub dictionary_only: Option<usize>,
    pub direct_hits: u64,
    pub missing: u64,
}
enum Stored {
    Index(Option<usize>),
    Direct(CacheItem),
}
impl<R: Read + Seek> Workbook<'_, R> {
    pub fn scan_cache(
        &mut self,
        link: &super::CacheLink,
        index: &Matcher<'_>,
        mut emit: impl FnMut(RecordSite, &[Hit]) -> Result<(), Code>,
    ) -> Result<CacheReport, Diagnostic> {
        let mut dictionary = self.cache_dictionary(link.definition, index)?;
        let mut seen = BTreeSet::new();
        let mut left = dictionary.bytes_left;
        let mut rows = 0u64;
        let mut matched_rows = 0;
        let mut direct_hits = 0;
        let mut missing = 0;
        if link.record_gap {
            dictionary.issues.insert(CacheIssue::Relationship);
        }
        let mut unreadable = None;
        if let Some(part) = link.records {
            let mut depth = 0;
            let mut in_row = false;
            let mut declared = None;
            let mut row = Vec::new();
            let mut row_bytes = 0;
            let mut callback_failed = false;
            let result = self.xml(part, |node| {
                match node {
                    Node::Start(t) => {
                        depth += 1;
                        let key = if t.ns == MAIN_NS { t.name.as_str() } else { "" };
                        match (depth, key) {
                            (1, "pivotCacheRecords") => {
                                declared =
                                    count(&t, CacheIssue::RecordCount, &mut dictionary.issues)
                            }
                            (1, _) => return Err(Code::InvalidRelationship),
                            (2, "r") => {
                                in_row = true;
                                row_bytes = 0;
                            }
                            (2, _) => {
                                dictionary.issues.insert(CacheIssue::Layout);
                            }
                            (3, _) if in_row => {
                                let stored = if key == "x" {
                                    Stored::Index(t.attr("v").and_then(|s| s.parse::<usize>().ok()))
                                } else {
                                    let item = literal(&t, index)?;
                                    row_bytes += item.hits.capacity() * std::mem::size_of::<Hit>();
                                    Stored::Direct(item)
                                };
                                row_bytes += 128;
                                if row_bytes > left {
                                    return Err(Code::IndexBudget);
                                }
                                row.push(stored);
                            }
                            _ => {}
                        }
                    }
                    Node::End => {
                        if depth == 2 && in_row {
                            in_row = false;
                            rows += 1;
                            let width_ok = row.len() == dictionary.fields.len();
                            if !width_ok {
                                dictionary.issues.insert(CacheIssue::RecordWidth);
                            }
                            let trusted =
                                width_ok && !dictionary.issues.contains(&CacheIssue::Layout);
                            let mut matched = false;
                            for (field, stored) in row.drain(..).enumerate() {
                                let (slot, item) = match &stored {
                                    Stored::Index(i) => {
                                        let entry = i.filter(|_| trusted).and_then(|n| {
                                            dictionary.fields.get_mut(field)?.items.get_mut(n)
                                        });
                                        let Some(item) = entry else {
                                            dictionary.issues.insert(CacheIssue::InvalidIndex);
                                            continue;
                                        };
                                        item.references += 1;
                                        (*i, &*item)
                                    }
                                    Stored::Direct(item) => (None, item),
                                };
                                match item.kind {
                                    CacheKind::Invalid => {
                                        dictionary.issues.insert(CacheIssue::InvalidItem);
                                    }
                                    CacheKind::Missing => missing += 1,
                                    _ => {}
                                }
                                if item.hits.is_empty() {
                                    continue;
                                }
                                for hit in &item.hits {
                                    if seen.insert(hit.value_id) {
                                        charge(&mut left, 64)?;
                                    }
                                }
                                matched = true;
                                direct_hits += u64::from(slot.is_none());
                                callback_failed = true;
                                emit(
                                    RecordSite {
                                        part,
                                        row: rows,
                                        field,
                                        slot,
                                        kind: item.kind,
                                    },
                                    &item.hits,
                                )?;
                                callback_failed = false;
                            }
                            matched_rows += u64::from(matched);
                        }
                        depth -= 1;
                    }
                    _ => {}
                }
                Ok(())
            });
            if let Err(e) = result {
                if callback_failed
                    || !matches!(
                        e.code,
                        Code::InvalidXml
                            | Code::DtdForbidden
                            | Code::XmlDepth
                            | Code::EventLimit
                            | Code::TextLimit
                            | Code::CandidateLimit
                            | Code::InvalidRelationship
                    )
                {
                    return Err(e);
                }
                unreadable = Some(e.code);
            }
            if declared.is_some_and(|n| n as u64 != rows)
                || link.record_count.is_some_and(|n| n != rows)
            {
                dictionary.issues.insert(CacheIssue::RecordCount);
            }
        }
        let coverage = match (link.records, unreadable) {
            (_, Some(code)) => RecordCoverage::Unreadable(code),
            (None, _) if link.save_data == Some(false) && !link.record_gap => {
                RecordCoverage::NotSaved
            }
            (None, _) => RecordCoverage::Missing,
            (Some(_), _) if dictionary.issues.is_empty() => RecordCoverage::Complete,
            _ => RecordCoverage::Partial,
        };
        let mut only = BTreeSet::new();
        for field in &dictionary.fields {
            for item in &field.items {
                for hit in &item.hits {
                    if !seen.contains(&hit.value_id) && only.insert(hit.value_id) {
                        charge(&mut left, 64).map_err(|code| Diagnostic {
                            role: self.role(),
                            code,
                        })?;
                    }
                }
            }
        }
        Ok(CacheReport {
            dictionary,
            rows,
            matched_rows,
            distinct_record_values: seen.len(),
            coverage,
            dictionary_only: matches!(
                coverage,
                RecordCoverage::Complete | RecordCoverage::NotSaved
            )
            .then_some(only.len()),
            direct_hits,
            missing,
        })
    }
}

impl<R: Read + Seek> Workbook<'_, R> {
    /// 只保留断链记录中可独立解释的直接值。此处永远没有已确认的字段字典。
    pub fn scan_unbound_records(
        &mut self,
        part: usize,
        index: &Matcher<'_>,
        mut emit: impl FnMut(RecordSite, &[Hit]) -> Result<(), Code>,
    ) -> Result<(), Diagnostic> {
        let mut depth = 0;
        let mut row = 0;
        let mut field = None;
        self.xml(part, |node| {
            match node {
                Node::Start(t) => {
                    depth += 1;
                    if depth == 1 && (t.ns != MAIN_NS || t.name != "pivotCacheRecords") {
                        return Err(Code::InvalidRelationship);
                    }
                    if depth == 2 && t.ns == MAIN_NS && t.name == "r" {
                        row += 1;
                        field = Some(0);
                    }
                    if depth == 3 {
                        if let Some(n) = field {
                            field = Some(n + 1);
                            let item = literal(&t, index)?;
                            if !item.hits.is_empty() {
                                emit(
                                    RecordSite {
                                        part,
                                        row,
                                        field: n,
                                        slot: None,
                                        kind: item.kind,
                                    },
                                    &item.hits,
                                )?;
                            }
                        }
                    }
                }
                Node::End => {
                    if depth == 2 {
                        field = None
                    }
                    depth -= 1;
                }
                _ => {}
            }
            Ok(())
        })
    }
}
