//! 从包根关系定位主部件。显式 Override 优先于同扩展名的 Default。
use super::{
    part::part_key,
    xml::{Node, Tag},
    Package, PartInfo, MAIN_NS, OFFICE_NS,
};
use crate::engine::{Code, Diagnostic, Role, ScanControl};
use std::{
    collections::{HashMap, HashSet},
    io::{Read, Seek},
    sync::Arc,
};

const TYPES_NS: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
const REL_NS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
pub(super) const REL_TYPE: &str = "application/vnd.openxmlformats-package.relationships+xml";
const MAIN_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml";
const STRICT_REL: &str = "http://purl.oclc.org/ooxml/officeDocument/relationships/officeDocument";
const STRICT_MAIN: &str = "http://purl.oclc.org/ooxml/spreadsheetml/main";

pub struct Workbook<'a, R> {
    pub(super) package: Package<'a, R>,
    pub(super) names: HashMap<String, usize>,
    types: HashMap<usize, Arc<str>>,
    workbook: usize,
}

impl<'a, R: Read + Seek> Workbook<'a, R> {
    pub fn parts(&self) -> &[PartInfo] {
        self.package.parts()
    }
    pub fn workbook_id(&self) -> usize {
        self.workbook
    }
    pub fn content_type(&self, ordinal: usize) -> Option<&str> {
        self.types.get(&ordinal).map(AsRef::as_ref)
    }
    pub fn role(&self) -> Role {
        self.package.role()
    }
    pub fn control(&self) -> &'a ScanControl {
        self.package.control()
    }
    pub fn xml(
        &mut self,
        ordinal: usize,
        emit: impl FnMut(Node<'_>) -> Result<(), Code>,
    ) -> Result<(), Diagnostic> {
        self.package.xml(ordinal, emit)
    }
    pub fn lookup(&self, name: &str) -> Option<usize> {
        self.names.get(&part_key(name).ok()?).copied()
    }
}

pub(super) fn charge(left: &mut usize, bytes: usize) -> Result<(), Code> {
    *left = left.checked_sub(bytes).ok_or(Code::IndexBudget)?;
    Ok(())
}

// OPC 类型清单和关系表都只允许一层子项。
fn children<R: Read + Seek>(
    package: &mut Package<R>,
    id: usize,
    ns: &str,
    root: &str,
    invalid: Code,
    mut child: impl FnMut(Tag) -> Result<(), Code>,
) -> Result<(), Diagnostic> {
    let mut depth = 0;
    package.xml(id, |event| {
        match event {
            Node::Start(t) => {
                if t.ns != ns {
                    return Err(invalid);
                }
                match depth {
                    0 if t.name == root => {}
                    1 => child(t)?,
                    _ => return Err(invalid),
                }
                depth += 1;
            }
            Node::Text(s) if !s.trim().is_empty() => return Err(invalid),
            Node::End => depth -= 1,
            _ => {}
        }
        Ok(())
    })
}

pub(super) fn relationships<R: Read + Seek>(
    package: &mut Package<R>,
    id: usize,
    mut emit: impl FnMut(&str, &str, Option<&str>) -> Result<(), Code>,
) -> Result<(), Diagnostic> {
    let mut ids = HashSet::new();
    let mut left = package.control().budget().index_bytes;
    let invalid = Code::InvalidRelationship;
    children(package, id, REL_NS, "Relationships", invalid, |tag| {
        if tag.name != "Relationship" {
            return Err(invalid);
        }
        let attr = |s| tag.attr(s).filter(|v| !v.trim().is_empty()).ok_or(invalid);
        let key = attr("Id")?;
        charge(&mut left, key.len() + 64)?;
        if !ids.insert(key.to_owned()) {
            return Err(invalid);
        }
        let target = attr("Target")?;
        // 外部目标在这里丢弃，后续仅记录外部边。
        let internal = match tag.attr("TargetMode").unwrap_or("Internal") {
            "External" => None,
            "Internal" => Some(target),
            _ => return Err(invalid),
        };
        emit(key, attr("Type")?, internal)
    })
}

impl<'a, R: Read + Seek> Package<'a, R> {
    pub fn workbook(mut self) -> Result<Workbook<'a, R>, Diagnostic> {
        let role = self.role();
        let err = |code| Diagnostic { role, code };
        let mut names = HashMap::new();
        for p in self.parts().iter().filter(|p| !p.is_directory()) {
            names.insert(part_key(p.name()).map_err(err)?, p.ordinal());
        }
        let invalid = Code::InvalidContentTypes;
        let &manifest = names.get("[content_types].xml").ok_or(err(invalid))?;
        let &root = names.get("_rels/.rels").ok_or(err(Code::MissingRoot))?;
        let mut defaults = HashMap::new();
        let mut overrides = HashMap::new();
        let mut left = self.control().budget().index_bytes;
        children(&mut self, manifest, TYPES_NS, "Types", invalid, |tag| {
            let mime = tag
                .attr("ContentType")
                .filter(|s| !s.is_empty() && s.trim() == *s)
                .ok_or(invalid)?;
            let (map, key) = match tag.name.as_str() {
                "Default" => {
                    let ext = tag
                        .attr("Extension")
                        .filter(|s| !s.is_empty() && !s.contains(['.', '/', '\\']))
                        .ok_or(invalid)?;
                    (&mut defaults, ext.to_ascii_lowercase())
                }
                "Override" => {
                    let name = tag
                        .attr("PartName")
                        .and_then(|s| s.strip_prefix('/'))
                        .ok_or(invalid)?;
                    if name.ends_with('/') {
                        return Err(invalid);
                    }
                    (&mut overrides, part_key(name).map_err(|_| invalid)?)
                }
                _ => return Err(invalid),
            };
            charge(&mut left, mime.len() + key.len() + 128)?;
            if map
                .insert(key, Arc::<str>::from(mime.to_ascii_lowercase()))
                .is_some()
            {
                return Err(invalid);
            }
            Ok(())
        })?;
        let mut types = HashMap::new();
        for (name, &id) in &names {
            if id == manifest {
                continue;
            }
            let mime = overrides.get(name).or_else(|| {
                let (_, ext) = name.rsplit_once('.')?;
                defaults.get(ext)
            });
            if let Some(mime) = mime {
                if mime.contains("macroenabled.")
                    || mime.as_ref() == "application/vnd.ms-office.vbaproject"
                {
                    return Err(err(Code::MacroWorkbook));
                }
                types.insert(id, Arc::clone(mime));
            }
        }
        if types.get(&root).map(AsRef::as_ref) != Some(REL_TYPE) {
            return Err(err(invalid));
        }
        let mut main = None;
        relationships(&mut self, root, |_, kind, target| {
            if kind == STRICT_REL {
                return Err(Code::StrictWorkbook);
            }
            if kind.strip_prefix(OFFICE_NS) == Some("/officeDocument") {
                if main.is_some() {
                    return Err(Code::InvalidRelationship);
                }
                let target = target.ok_or(Code::InvalidRelationship)?;
                let name = super::relations::resolve("", target)?;
                main = Some(*names.get(&name).ok_or(Code::MissingWorkbook)?);
            }
            Ok(())
        })?;
        let workbook = main.ok_or(err(Code::MissingWorkbook))?;
        if types.get(&workbook).map(AsRef::as_ref) != Some(MAIN_TYPE)
            || types.values().filter(|t| t.as_ref() == MAIN_TYPE).count() != 1
        {
            return Err(err(Code::WorkbookType));
        }
        let mut first = true;
        self.xml(workbook, |node| {
            if let Node::Start(t) = node {
                if first {
                    first = false;
                    if t.ns == STRICT_MAIN {
                        return Err(Code::StrictWorkbook);
                    }
                    if t.ns != MAIN_NS || t.name != "workbook" {
                        return Err(Code::WorkbookType);
                    }
                }
            }
            Ok(())
        })?;
        Ok(Workbook {
            package: self,
            names,
            types,
            workbook,
        })
    }
}
