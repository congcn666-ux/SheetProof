//! 清点未覆盖对象。类型和物理位置可用于复核，存在结构本身不产生隐私命中。
use crate::{
    engine::{Code, Diagnostic},
    package::{
        xml::{append_text, Node},
        Catalog, Issue, Kind, Source, Target, Workbook, OFFICE_NS,
    },
};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Read, Seek},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ObjectKind {
    Image,
    Drawing,
    Chart,
    ThreadedComment,
    Person,
    Connection,
    ExternalLink,
    Model,
    Embedding,
    CustomXml,
    Extension,
    Unknown,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PartState {
    Structural,
    Pending,
    Partial,
    Checked,
    Review(ObjectKind),
    Failed(Code),
    NotApplicable,
}
pub struct PartReview {
    pub part: usize,
    pub state: PartState,
    pub sheet: Option<usize>,
    /// 第一处可确认的起始行列，均从 1 开始。
    pub anchor: Option<(u32, u16)>,
}
pub struct ObjectInventory {
    pub parts: Vec<PartReview>,
}
impl ObjectInventory {
    pub fn count(&self, kind: ObjectKind) -> usize {
        self.parts
            .iter()
            .filter(|p| p.state == PartState::Review(kind))
            .count()
    }
    pub fn status(&self, kind: ObjectKind) -> PartState {
        if self.count(kind) == 0 {
            PartState::NotApplicable
        } else {
            PartState::Review(kind)
        }
    }
}
fn relation(s: &str) -> Option<ObjectKind> {
    use ObjectKind::*;
    Some(match s {
        "image" => Image,
        "drawing" | "vmlDrawing" => Drawing,
        "chart" | "chartEx" => Chart,
        "threadedComment" | "threadedComments" => ThreadedComment,
        "person" | "persons" => Person,
        "connections" | "queryTable" => Connection,
        "externalLink" => ExternalLink,
        "model" | "dataModel" => Model,
        "oleObject" | "package" | "control" => Embedding,
        "customXml" | "customXmlProps" => CustomXml,
        _ => return None,
    })
}
fn content(mime: &str) -> Option<ObjectKind> {
    use ObjectKind::*;
    if mime.starts_with("image/") {
        return Some(Image);
    }
    for (fragment, kind) in [
        ("drawingml.chart", Chart),
        ("drawing+xml", Drawing),
        ("vmldrawing", Drawing),
        ("threadedcomments", ThreadedComment),
        ("person+xml", Person),
        ("connections+xml", Connection),
        ("querytable+xml", Connection),
        ("externallink+xml", ExternalLink),
        ("ms-excel.model", Model),
        ("oleobject", Embedding),
        ("customxmlproperties", CustomXml),
    ] {
        if mime.contains(fragment) {
            return Some(kind);
        }
    }
    None
}
fn unique(set: Option<&BTreeSet<usize>>) -> Option<usize> {
    set.filter(|s| s.len() == 1)?.first().copied()
}
impl<R: Read + Seek> Workbook<'_, R> {
    pub fn object_inventory(&mut self, cat: &Catalog) -> Result<ObjectInventory, Diagnostic> {
        let mut kinds = BTreeMap::new();
        let mut owners: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
        for (src, _) in cat.graph().tables() {
            for (_, edge) in cat.graph().edges(src) {
                let Target::Part(id) = edge.target else {
                    continue;
                };
                if let Some(k) = relation(edge.relation_name()) {
                    kinds.insert(id, k);
                }
                if let Source::Part(parent) = src {
                    owners.entry(id).or_default().insert(parent);
                }
            }
        }
        let mut parts = Vec::with_capacity(cat.items().len());
        for item in cat.items() {
            self.control().check(self.role())?;
            let part = item.ordinal;
            let object = kinds
                .get(&part)
                .copied()
                .or_else(|| self.content_type(part).and_then(content));
            let failure = item.issues.iter().find_map(|i| match i {
                Issue::Unreadable(c) => Some(*c),
                _ => None,
            });
            let state = match item.kind {
                Kind::Directory => PartState::NotApplicable,
                Kind::Relationships | Kind::ContentTypes => PartState::Structural,
                Kind::ThreadedComments => PartState::Review(ObjectKind::ThreadedComment),
                Kind::Unknown if object.is_some() => {
                    PartState::Review(object.unwrap_or(ObjectKind::Unknown))
                }
                _ if failure.is_some() => PartState::Failed(failure.unwrap_or(Code::InvalidXml)),
                Kind::Unknown => PartState::Review(ObjectKind::Unknown),
                _ if item.issues.contains(&Issue::Extension)
                    && !self.settings_only(part, item.kind)? =>
                {
                    PartState::Review(ObjectKind::Extension)
                }
                Kind::Theme | Kind::Styles | Kind::AppProperties => PartState::Structural,
                _ => PartState::Pending,
            };
            let mut sheet = None;
            let mut parent = Some(part);
            for _ in 0..3 {
                let Some(n) = parent else { break };
                if cat.item(n).is_some_and(|p| p.kind == Kind::Worksheet) {
                    sheet = Some(n);
                    break;
                }
                parent = unique(owners.get(&n));
            }
            parts.push(PartReview {
                part,
                state,
                sheet,
                anchor: None,
            });
        }
        for id in cat.candidates(Kind::Unknown) {
            if parts[id - 1].state != PartState::Review(ObjectKind::Drawing) {
                continue;
            }
            let mut depth = 0;
            let mut anchor = false;
            let mut from = false;
            let mut field = None;
            let mut pos = [0u32; 2];
            let mut text = String::new();
            const DRAW: &str =
                "http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing";
            let result = self.xml(id, |node| {
                match node {
                    Node::Start(t) => {
                        depth += 1;
                        if depth == 2
                            && t.ns == DRAW
                            && matches!(t.name.as_str(), "oneCellAnchor" | "twoCellAnchor")
                        {
                            anchor = true;
                            pos = [0, 0];
                        }
                        if anchor && depth == 3 && t.ns == DRAW && t.name == "from" {
                            from = true
                        }
                        if from && depth == 4 && t.ns == DRAW {
                            field = match t.name.as_str() {
                                "row" => Some(0),
                                "col" => Some(1),
                                _ => None,
                            };
                            text.clear();
                        }
                        if anchor
                            && (1..=1048576).contains(&pos[0])
                            && (1..=16384).contains(&pos[1])
                        {
                            for attr in ["embed", "id", "link"] {
                                if let Some(edge) = t
                                    .attr_ns(OFFICE_NS, attr)
                                    .and_then(|rid| cat.graph().edge(Source::Part(id), rid))
                                {
                                    if let Target::Part(child) = edge.target {
                                        if unique(owners.get(&child)) == Some(id) {
                                            parts[child - 1]
                                                .anchor
                                                .get_or_insert((pos[0], pos[1] as u16));
                                        }
                                    }
                                }
                            }
                        }
                    }
                    Node::Text(s) if field.is_some() => append_text(&mut text, s, 32)?,
                    Node::End => {
                        if depth == 4 {
                            if let Some(i) = field.take() {
                                pos[i] = text
                                    .trim()
                                    .parse::<u32>()
                                    .ok()
                                    .and_then(|n| n.checked_add(1))
                                    .unwrap_or(0);
                            }
                        }
                        if depth == 3 {
                            from = false
                        }
                        if depth == 2 {
                            anchor = false
                        }
                        depth -= 1;
                    }
                    _ => {}
                }
                Ok(())
            });
            if let Err(e) = result {
                if !matches!(
                    e.code,
                    Code::InvalidXml
                        | Code::TextLimit
                        | Code::DtdForbidden
                        | Code::XmlDepth
                        | Code::EventLimit
                ) {
                    return Err(e);
                }
            }
        }
        Ok(ObjectInventory { parts })
    }
}

// 仅核准 M0 实机基线中逐项审查过的固定配置值。保留目录上的原始扩展标志。
impl<R: Read + Seek> Workbook<'_, R> {
    fn settings_only(&mut self, part: usize, kind: Kind) -> Result<bool, Diagnostic> {
        use crate::package::MAIN_NS;
        if !matches!(kind, Kind::Workbook | Kind::Styles) {
            return Ok(false);
        }
        const CALC: &str = "http://schemas.microsoft.com/office/spreadsheetml/2018/calcfeatures";
        const X15: &str = "http://schemas.microsoft.com/office/spreadsheetml/2010/11/main";
        const X14: &str = "http://schemas.microsoft.com/office/spreadsheetml/2009/9/main";
        const VERSION: &str =
            "http://schemas.microsoft.com/office/spreadsheetml/2024/workbookCompatibilityVersion";
        let mut valid = true;
        let mut depth = 0;
        let mut list = false;
        let mut revision = false;
        let mut entries = 0;
        let mut mode = 0;
        let mut child = false;
        self.xml(part, |node| {
            match node {
                Node::Start(t) => {
                    depth += 1;
                    let ns = t.ns.as_str();
                    let name = t.name.as_str();
                    if !list {
                        if revision{valid=false;}
                        if ns != MAIN_NS {
                            revision=depth==2 && kind==Kind::Workbook && ns=="http://schemas.microsoft.com/office/spreadsheetml/2014/revision" && name=="revisionPtr";
                            valid &= revision;
                        }
                        if name == "extLst" {
                            valid &= depth == 2 && t.attr_count() == 0;
                            list = true;
                            entries = 0;
                        }
                    } else if depth == 3 {
                        entries += 1;
                        child = false;
                        mode = match (kind, t.attr("uri")) {
                            (Kind::Workbook, Some("{140A7094-0E35-4892-8432-C4D2E57EDEB5}")) => 1,
                            (Kind::Workbook, Some("{B58B0392-4F1F-4190-BB64-5DF3571DCE5F}")) => 2,
                            (Kind::Workbook, Some("{D14903EA-33C4-47F7-8F05-3474C54BE107}")) => 3,
                            (Kind::Styles, Some("{EB79DEF2-80B8-43e5-95BD-54CBDDF9020C}")) => 4,
                            (Kind::Styles, Some("{9260A510-F301-46a8-8635-F512D64BE5F5}")) => 5,
                            _ => 0,
                        };
                        valid &= ns == MAIN_NS && name == "ext" && mode != 0 && t.attr_count() == 1;
                    } else {
                        if depth == 4 {
                            valid &= !child;
                            child = true;
                        }
                        let one = t.attr_count() == 1;
                        valid &= match (depth, mode, ns, name) {
                            (4, 1, X15, "workbookPr") => {
                                one && t.attr("chartTrackingRefBase") == Some("1")
                            }
                            (4, 2, CALC, "calcFeatures") => t.attr_count() == 0,
                            (5, 2, CALC, "feature") => {
                                one && matches!(
                                    t.attr("name"),
                                    Some(
                                        "microsoft.com:RD"
                                            | "microsoft.com:Single"
                                            | "microsoft.com:FV"
                                            | "microsoft.com:CNMTM"
                                            | "microsoft.com:LET_WF"
                                            | "microsoft.com:LAMBDA_WF"
                                            | "microsoft.com:ARRAYTEXT_WF"
                                    )
                                )
                            }
                            (4, 3, VERSION, "version") => one && t.attr("setVersion") == Some("2"),
                            (4, 4, X14, "slicerStyles") => {
                                one && t.attr("defaultSlicerStyle") == Some("SlicerStyleLight1")
                            }
                            (4, 5, X15, "timelineStyles") => {
                                one && t.attr("defaultTimelineStyle")
                                    == Some("TimeSlicerStyleLight1")
                            }
                            _ => false,
                        }
                    }
                }
                Node::Text(t) if (list||revision) && !t.trim().is_empty() => valid = false,
                Node::End => {
                    if depth==2{revision=false;}
                    if depth == 3 && list {
                        valid &= child;
                    }
                    if depth == 2 && list {
                        valid &= entries > 0;
                        list = false;
                    }
                    depth -= 1;
                }
                _ => {}
            }
            Ok(())
        })?;
        Ok(valid)
    }
}
