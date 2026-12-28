//! 以物理目录为基准生成分派清单。类型识别不意味着完成隐私检查。
use super::{
    xml::{Node, Tag},
    Graph, Workbook, MAIN_NS,
};
use crate::engine::{Code, Diagnostic};
use std::io::{Read, Seek};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Directory,
    ContentTypes,
    Relationships,
    Workbook,
    Worksheet,
    SharedStrings,
    CacheDefinition,
    CacheRecords,
    PivotTable,
    Styles,
    Theme,
    Comments,
    ThreadedComments,
    CoreProperties,
    AppProperties,
    CustomProperties,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Issue {
    Orphan,
    Undeclared,
    ConflictingType,
    Extension,
    Unsupported,
    Unreadable(Code),
}

pub struct Item {
    pub ordinal: usize,
    pub kind: Kind,
    pub declared_kind: Option<Kind>,
    pub reachable: bool,
    pub issues: Vec<Issue>,
}

pub struct Catalog {
    items: Vec<Item>,
    graph: Graph,
}

impl Catalog {
    pub fn items(&self) -> &[Item] {
        &self.items
    }
    pub fn graph(&self) -> &Graph {
        &self.graph
    }
    pub fn item(&self, ordinal: usize) -> Option<&Item> {
        self.items.get(ordinal.checked_sub(1)?)
    }
    /// 只按实际根元素分派，孤立或声明不符的部件保留缺口。
    pub fn candidates(&self, kind: Kind) -> impl Iterator<Item = usize> + '_ {
        self.items
            .iter()
            .filter(move |item| item.kind == kind)
            .map(|item| item.ordinal)
    }
}

fn declared(mime: &str) -> Kind {
    use Kind::*;
    match mime {
        "application/vnd.openxmlformats-package.core-properties+xml" => CoreProperties,
        "application/vnd.openxmlformats-officedocument.extended-properties+xml" => AppProperties,
        "application/vnd.openxmlformats-officedocument.custom-properties+xml" => CustomProperties,
        "application/vnd.openxmlformats-officedocument.theme+xml" => Theme,
        "application/vnd.ms-excel.threadedcomments+xml" => ThreadedComments,
        _ => {
            match mime.strip_prefix("application/vnd.openxmlformats-officedocument.spreadsheetml.")
            {
                Some("sheet.main+xml") => Workbook,
                Some("worksheet+xml") => Worksheet,
                Some("sharedstrings+xml") => SharedStrings,
                Some("pivotcachedefinition+xml") => CacheDefinition,
                Some("pivotcacherecords+xml") => CacheRecords,
                Some("pivottable+xml") => PivotTable,
                Some("styles+xml") => Styles,
                Some("comments+xml") => Comments,
                _ => Unknown,
            }
        }
    }
}

fn root(tag: &Tag) -> Kind {
    use Kind::*;
    match (tag.ns.as_str(), tag.name.as_str()) {
        (MAIN_NS, "workbook") => Workbook,
        (MAIN_NS, "worksheet") => Worksheet,
        (MAIN_NS, "sst") => SharedStrings,
        (MAIN_NS, "pivotCacheDefinition") => CacheDefinition,
        (MAIN_NS, "pivotCacheRecords") => CacheRecords,
        (MAIN_NS, "pivotTableDefinition") => PivotTable,
        (MAIN_NS, "styleSheet") => Styles,
        (MAIN_NS, "comments") => Comments,
        (
            "http://schemas.microsoft.com/office/spreadsheetml/2018/threadedcomments",
            "ThreadedComments",
        ) => ThreadedComments,
        (
            "http://schemas.openxmlformats.org/package/2006/metadata/core-properties",
            "coreProperties",
        ) => CoreProperties,
        (
            "http://schemas.openxmlformats.org/officeDocument/2006/extended-properties",
            "Properties",
        ) => AppProperties,
        (
            "http://schemas.openxmlformats.org/officeDocument/2006/custom-properties",
            "Properties",
        ) => CustomProperties,
        ("http://schemas.openxmlformats.org/drawingml/2006/main", "theme") => Theme,
        _ => Unknown,
    }
}

impl<R: Read + Seek> Workbook<'_, R> {
    pub fn catalog(&mut self) -> Result<Catalog, Diagnostic> {
        let graph = self.graph()?;
        let manifest = self.lookup("[Content_Types].xml");
        let mut items = Vec::with_capacity(self.parts().len());
        for ordinal in 1..=self.parts().len() {
            self.control().check(self.role())?;
            let mut item = Item {
                ordinal,
                kind: Kind::Unknown,
                declared_kind: None,
                reachable: graph.reachable(ordinal),
                issues: Vec::new(),
            };
            if self.parts()[ordinal - 1].is_directory() {
                item.kind = Kind::Directory;
            } else if Some(ordinal) == manifest {
                item.kind = Kind::ContentTypes;
            } else if self.content_type(ordinal) == Some(super::workbook::REL_TYPE) {
                item.kind = Kind::Relationships;
                item.declared_kind = Some(Kind::Relationships);
            } else {
                self.classify(&mut item)?;
            }
            if !item.reachable && item.kind != Kind::Directory {
                item.issues.push(Issue::Orphan);
            }
            items.push(item);
        }
        Ok(Catalog { items, graph })
    }

    fn classify(&mut self, item: &mut Item) -> Result<(), Diagnostic> {
        let mime = self.content_type(item.ordinal);
        let expected = mime.map(declared);
        item.declared_kind = expected;
        if expected.is_none() || matches!(mime, Some("application/xml" | "text/xml")) {
            item.issues.push(Issue::Undeclared);
        }
        let mut first = true;
        let mut extension = false;
        let result = self.xml(item.ordinal, |event| {
            if let Node::Start(tag) = event {
                if first {
                    item.kind = root(&tag);
                    first = false;
                } else if (tag.ns == MAIN_NS && tag.name == "extLst")
                    || tag.ns == "http://schemas.openxmlformats.org/markup-compatibility/2006"
                    || (matches!(
                        item.kind,
                        Kind::Workbook
                            | Kind::Worksheet
                            | Kind::SharedStrings
                            | Kind::CacheDefinition
                            | Kind::CacheRecords
                            | Kind::PivotTable
                            | Kind::Comments
                    ) && tag.ns != MAIN_NS)
                {
                    extension = true;
                }
            }
            Ok(())
        });
        match result {
            Ok(()) => {}
            Err(d)
                if matches!(
                    d.code,
                    Code::InvalidXml
                        | Code::DtdForbidden
                        | Code::XmlDepth
                        | Code::EventLimit
                        | Code::TextLimit
                ) =>
            {
                item.issues.push(Issue::Unreadable(d.code));
            }
            Err(d) => return Err(d),
        }
        if expected.is_some_and(|kind| kind != item.kind)
            && !item.issues.contains(&Issue::Undeclared)
        {
            item.issues.push(Issue::ConflictingType);
        }
        if item.kind == Kind::Unknown {
            item.issues.push(Issue::Unsupported);
        }
        if extension {
            item.issues.push(Issue::Extension);
        }
        Ok(())
    }
}
