//! 透视表、缓存定义、记录按物理部件归并。关系 ID 仅在所属源内解析。
use super::charge;
use crate::{
    engine::Diagnostic,
    package::{xml::Node, Catalog, Edge, Kind, Source, Target, Workbook, MAIN_NS, OFFICE_NS},
    spreadsheet::CellRange,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Read, Seek},
};

pub struct PivotUser {
    pub part: usize,
    pub sheet: usize,
    /// 仅供本地定位，不可进入默认报告。
    pub name: String,
    pub location: Option<CellRange>,
}
pub struct CacheLink {
    pub definition: usize,
    pub cache_id: Option<u32>,
    pub records: Option<usize>,
    pub users: Vec<PivotUser>,
    pub save_data: Option<bool>,
    pub record_count: Option<u64>,
    pub(super) record_gap: bool,
}
#[derive(Default)]
pub struct PivotMap {
    pub caches: Vec<CacheLink>,
    pub unbound_records: Vec<usize>,
    pub gaps: BTreeSet<usize>,
}
fn target(cat: &Catalog, edge: &Edge, kind: Kind) -> Option<usize> {
    let Target::Part(id) = edge.target else {
        return None;
    };
    (cat.item(id)?.kind == kind).then_some(id)
}
fn unique(cat: &Catalog, owner: usize, rel: &str, kind: Kind, rid: Option<&str>) -> Option<usize> {
    let mut edges = cat
        .graph()
        .edges(Source::Part(owner))
        .filter(|(_, e)| e.office_kind() == Some(rel));
    let (id, edge) = edges.next()?;
    if edges.next().is_some() || rid.is_some_and(|r| r != id) {
        return None;
    }
    target(cat, edge, kind)
}
impl<R: Read + Seek> Workbook<'_, R> {
    pub fn pivot_map(&mut self, cat: &Catalog) -> Result<PivotMap, Diagnostic> {
        let mut out = PivotMap::default();
        let mut left = self.control().budget().index_bytes;
        let book = self.workbook_id();
        let graph = cat.graph();
        let mut declared = BTreeMap::new();
        let mut ids = BTreeSet::new();
        let mut depth = 0;
        let mut inside = false;
        self.xml(book, |node| {
            match node {
                Node::Start(t) => {
                    depth += 1;
                    if depth == 2 {
                        inside = t.ns == MAIN_NS && t.name == "pivotCaches";
                    }
                    if depth == 3 && inside && t.ns == MAIN_NS && t.name == "pivotCache" {
                        charge(&mut left, 128)?;
                        let key = t.attr("cacheId").and_then(|v| v.parse::<u32>().ok());
                        let part = t
                            .attr_ns(OFFICE_NS, "id")
                            .and_then(|rid| graph.edge(Source::Part(book), rid))
                            .filter(|e| e.office_kind() == Some("pivotCacheDefinition"))
                            .and_then(|e| target(cat, e, Kind::CacheDefinition));
                        if let Some(key) = key {
                            let first = ids.insert(key);
                            if !first || part.is_none() {
                                out.gaps.insert(book);
                            }
                            declared.insert(key, part.filter(|_| first));
                        } else {
                            out.gaps.insert(book);
                        }
                    }
                }
                Node::End => depth -= 1,
                _ => {}
            }
            Ok(())
        })?;
        let mut by_part = BTreeMap::new();
        for (id, part) in declared {
            if let Some(n) = part {
                by_part
                    .entry(n)
                    .and_modify(|v| *v = None)
                    .or_insert(Some(id));
            }
        }
        let mut record_owners = BTreeMap::new();
        let mut slots = BTreeMap::new();
        for definition in cat.candidates(Kind::CacheDefinition) {
            let cache_id = by_part.get(&definition).copied().flatten();
            if cache_id.is_none() {
                out.gaps.insert(definition);
            }
            let mut link = CacheLink {
                definition,
                cache_id,
                users: Vec::new(),
                records: None,
                save_data: None,
                record_count: None,
                record_gap: false,
            };
            let mut root = true;
            self.xml(definition, |node| {
                if let Node::Start(t) = node {
                    if root {
                        root = false;
                        link.save_data = match t.attr("saveData") {
                            None | Some("1" | "true") => Some(true),
                            Some("0" | "false") => Some(false),
                            _ => {
                                out.gaps.insert(definition);
                                None
                            }
                        };
                        link.record_count = t.attr("recordCount").and_then(|s| s.parse().ok());
                        if t.attr("recordCount").is_some() && link.record_count.is_none() {
                            link.record_gap = true;
                            out.gaps.insert(definition);
                        }
                        if let Some(rid) = t.attr_ns(OFFICE_NS, "id") {
                            link.records = unique(
                                cat,
                                definition,
                                "pivotCacheRecords",
                                Kind::CacheRecords,
                                Some(rid),
                            );
                            if link.records.is_none() || link.save_data != Some(true) {
                                link.record_gap = true;
                                out.gaps.insert(definition);
                            }
                        } else if link.save_data != Some(false)
                            || graph
                                .edges(Source::Part(definition))
                                .any(|(_, e)| e.office_kind() == Some("pivotCacheRecords"))
                        {
                            link.record_gap = true;
                            out.gaps.insert(definition);
                        }
                    }
                }
                Ok(())
            })?;
            if let Some(records) = link.records {
                *record_owners.entry(records).or_insert(0usize) += 1;
            }
            slots.insert(definition, out.caches.len());
            out.caches.push(link);
        }
        for cache in &mut out.caches {
            if cache.records.is_some_and(|r| record_owners[&r] > 1) {
                out.gaps.insert(cache.definition);
                cache.records = None;
                cache.record_gap = true;
            }
        }
        out.unbound_records = cat
            .candidates(Kind::CacheRecords)
            .filter(|r| record_owners.get(r) != Some(&1))
            .collect();
        out.gaps.extend(&out.unbound_records);

        let mut owners = BTreeMap::new();
        for sheet in cat.candidates(Kind::Worksheet) {
            for (_, e) in graph
                .edges(Source::Part(sheet))
                .filter(|(_, e)| e.office_kind() == Some("pivotTable"))
            {
                if let Some(part) = target(cat, e, Kind::PivotTable) {
                    owners
                        .entry(part)
                        .and_modify(|v| *v = None)
                        .or_insert(Some(sheet));
                } else {
                    out.gaps.insert(sheet);
                }
            }
        }
        for part in cat.candidates(Kind::PivotTable) {
            let mut key = None;
            let mut location = None;
            let mut name = String::new();
            self.xml(part, |node| {
                match node {
                    Node::Start(t) => {
                        depth += 1;
                        if depth == 1 {
                            key = t.attr("cacheId").and_then(|s| s.parse::<u32>().ok());
                            let title = t.attr("name").unwrap_or("");
                            charge(&mut left, 128 + title.len())?;
                            name = title.to_owned();
                        } else if depth == 2 && t.ns == MAIN_NS && t.name == "location" {
                            location = t.attr("ref").and_then(CellRange::parse);
                        }
                    }
                    Node::End => depth -= 1,
                    _ => {}
                }
                Ok(())
            })?;
            let sheet = owners.get(&part).copied().flatten();
            let slot = unique(
                cat,
                part,
                "pivotCacheDefinition",
                Kind::CacheDefinition,
                None,
            )
            .and_then(|n| slots.get(&n))
            .copied();
            if let (Some(sheet), Some(slot), Some(id)) = (sheet, slot, key) {
                if out.caches[slot].cache_id == Some(id) {
                    if name.is_empty() || location.is_none() {
                        out.gaps.insert(part);
                    }
                    out.caches[slot].users.push(PivotUser {
                        part,
                        sheet,
                        name,
                        location,
                    });
                    continue;
                }
            }
            out.gaps.insert(part);
        }
        Ok(out)
    }
}
