//! 源部件与关系 Id 共同标识一条边。外部目标不进入图。
use super::{
    part::part_key,
    workbook::{charge, relationships, REL_TYPE},
    Workbook, OFFICE_NS,
};
use crate::engine::{Code, Diagnostic, Role, ScanControl};
use std::{
    collections::{BTreeMap, HashSet},
    io::{Read, Seek},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Source {
    Root,
    Part(usize),
    /// 此关系表对应的源部件不存在，保留关系表自身的物理序号。
    Missing(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Part(usize),
    Missing,
    External,
}

pub struct Edge {
    kind: String,
    pub target: Target,
}

impl Edge {
    pub(crate) fn relation_name(&self) -> &str {
        self.kind.rsplit('/').next().unwrap_or("")
    }
    pub fn office_kind(&self) -> Option<&str> {
        self.kind.strip_prefix(OFFICE_NS)?.strip_prefix('/')
    }
}

#[derive(Default)]
pub struct Graph {
    edges: BTreeMap<Source, BTreeMap<String, Edge>>,
    tables: BTreeMap<Source, usize>,
    reached: HashSet<usize>,
    back_edges: Vec<(Source, usize)>,
}

impl Graph {
    pub fn edge(&self, source: Source, id: &str) -> Option<&Edge> {
        self.edges.get(&source)?.get(id)
    }
    pub fn edges(&self, source: Source) -> impl Iterator<Item = (&str, &Edge)> {
        self.edges
            .get(&source)
            .into_iter()
            .flatten()
            .map(|(id, edge)| (id.as_str(), edge))
    }
    pub fn tables(&self) -> impl Iterator<Item = (Source, usize)> + '_ {
        self.tables.iter().map(|(&s, &n)| (s, n))
    }
    pub fn incoming(&self, part: usize) -> impl Iterator<Item = (Source, &str, &Edge)> {
        self.edges.iter().flat_map(move |(&s, edges)| {
            edges.iter().filter_map(move |(id, e)| {
                (e.target == Target::Part(part)).then_some((s, id.as_str(), e))
            })
        })
    }
    pub fn has_cycle(&self) -> bool {
        !self.back_edges.is_empty()
    }
    pub fn back_edges(&self) -> &[(Source, usize)] {
        &self.back_edges
    }
    pub fn reachable(&self, id: usize) -> bool {
        self.reached.contains(&id)
    }

    // 显式深度优先栈。先从包根走，再单独检查不可达分量中的环。
    fn visit(&mut self, role: Role, control: &ScanControl) -> Result<(), Diagnostic> {
        enum Step {
            Enter(Source, Option<Source>),
            Leave(Source),
        }
        let mut active = HashSet::new();
        let mut done = HashSet::new();
        for start in std::iter::once(Source::Root).chain(self.edges.keys().copied()) {
            if done.contains(&start) {
                continue;
            }
            let mut stack = vec![Step::Enter(start, None)];
            while let Some(step) = stack.pop() {
                control.check(role)?;
                match step {
                    Step::Leave(node) => {
                        active.remove(&node);
                        done.insert(node);
                    }
                    Step::Enter(node, from) => {
                        if done.contains(&node) {
                            continue;
                        }
                        if !active.insert(node) {
                            if let (Some(parent), Source::Part(n)) = (from, node) {
                                self.back_edges.push((parent, n));
                            }
                            continue;
                        }
                        if start == Source::Root {
                            if let Source::Part(n) = node {
                                self.reached.insert(n);
                            }
                            if let Some(&table) = self.tables.get(&node) {
                                self.reached.insert(table);
                            }
                        }
                        stack.push(Step::Leave(node));
                        for (_, edge) in self.edges(node) {
                            if let Target::Part(id) = edge.target {
                                stack.push(Step::Enter(Source::Part(id), Some(node)));
                            }
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

// 只处理包 URI。先消解字面点段，再用与物理清单相同的规则检查编码和碰撞。
pub(super) fn resolve(source: &str, target: &str) -> Result<String, Code> {
    let bad = Code::InvalidRelationship;
    if target.trim() != target || matches!(target.rsplit('/').next(), Some("" | "." | "..")) {
        return Err(bad);
    }
    let mut segments = Vec::new();
    let relative = if let Some(absolute) = target.strip_prefix('/') {
        absolute
    } else {
        if let Some((dir, _)) = source.rsplit_once('/') {
            segments.extend(dir.split('/'));
        }
        target
    };
    for segment in relative.split('/') {
        match segment {
            "" => return Err(bad),
            "." => {}
            ".." => {
                segments.pop().ok_or(bad)?;
            }
            name => {
                // 在消解后续 .. 前也验证该段，防止非法段被抵消。
                part_key(name).map_err(|_| bad)?;
                segments.push(name);
            }
        }
    }
    part_key(&segments.join("/")).map_err(|_| bad)
}

fn source_name(path: &str) -> Option<String> {
    if path.eq_ignore_ascii_case("_rels/.rels") {
        return Some(String::new());
    }
    let (parent, leaf) = path.rsplit_once('/')?;
    let (dir, folder) = parent.rsplit_once('/').unwrap_or(("", parent));
    if !folder.eq_ignore_ascii_case("_rels")
        || !leaf.to_ascii_lowercase().ends_with(".rels")
        || leaf.len() <= 5
    {
        return None;
    }
    let name = &leaf[..leaf.len() - 5];
    Some(if dir.is_empty() {
        name.to_owned()
    } else {
        format!("{dir}/{name}")
    })
}

impl<R: Read + Seek> Workbook<'_, R> {
    pub fn graph(&mut self) -> Result<Graph, Diagnostic> {
        let role = self.role();
        let control = self.control();
        let bad = Diagnostic {
            role,
            code: Code::InvalidRelationship,
        };
        let mut graph = Graph::default();
        graph
            .reached
            .insert(self.lookup("[Content_Types].xml").ok_or(bad)?);
        let mut left = control.budget().index_bytes;
        for id in 1..=self.parts().len() {
            control.check(role)?;
            let part = &self.parts()[id - 1];
            if part.is_directory() {
                continue;
            }
            let src = source_name(part.name());
            if self.content_type(id) != Some(REL_TYPE) {
                if src.is_some() {
                    return Err(bad);
                }
                continue;
            }
            let path = src.ok_or(bad)?;
            let source = if path.is_empty() {
                Source::Root
            } else {
                self.lookup(&path)
                    .map(Source::Part)
                    .unwrap_or(Source::Missing(id))
            };
            if graph.tables.insert(source, id).is_some() {
                return Err(bad);
            }
            let entries = graph.edges.entry(source).or_default();
            relationships(&mut self.package, id, |key, kind, internal| {
                charge(&mut left, key.len() + kind.len() + 256)?;
                let target = if let Some(uri) = internal {
                    self.names
                        .get(&resolve(&path, uri)?)
                        .copied()
                        .map(Target::Part)
                        .unwrap_or(Target::Missing)
                } else {
                    Target::External
                };
                entries.insert(
                    key.to_owned(),
                    Edge {
                        kind: kind.to_owned(),
                        target,
                    },
                );
                Ok(())
            })?;
        }
        graph.visit(role, control)?;
        Ok(graph)
    }
}
