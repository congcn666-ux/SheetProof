use crate::{
    engine::{Code, Diagnostic},
    package::{xml::Node, Catalog, Kind, Source, Target, Workbook, MAIN_NS, OFFICE_NS},
};
use std::{
    collections::HashSet,
    io::{Read, Seek},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum SheetState {
    Visible,
    Hidden,
    VeryHidden,
}

/// name 和 relationship_id 是本地定位信息，不用于默认报告。
pub struct Sheet {
    pub order: u32,
    pub sheet_id: u32,
    pub relationship_id: String,
    pub name: String,
    pub state: SheetState,
    /// 没有已确认的工作表目标时不得按顺序猜测。
    pub part: Option<usize>,
}

pub struct SheetMap {
    pub sheets: Vec<Sheet>,
    /// 物理上存在但没有可靠工作簿映射的表仍须检查。
    pub unbound: Vec<usize>,
}

impl<R: Read + Seek> Workbook<'_, R> {
    pub fn sheet_map(&mut self, catalog: &Catalog) -> Result<SheetMap, Diagnostic> {
        let mut sheets = Vec::new();
        let mut bound = HashSet::new();
        let mut ids = HashSet::new();
        let mut rels = HashSet::new();
        let mut names = HashSet::new();
        let mut left = self.control().budget().index_bytes;
        let mut depth = 0;
        let mut inside = false;
        let mut found = false;
        let source = Source::Part(self.workbook_id());
        let bad = Code::InvalidSheet;
        self.xml(self.workbook_id(), |node| {
            match node {
                Node::Start(tag) => {
                    depth += 1;
                    if tag.ns != MAIN_NS {
                        return Ok(());
                    }
                    match (depth, tag.name.as_str()) {
                        (2, "sheets") => {
                            if found {
                                return Err(bad);
                            }
                            found = true;
                            inside = true;
                        }
                        (3, "sheet") if inside => {
                            let sheet_id = tag
                                .attr("sheetId")
                                .and_then(|s| s.parse::<u32>().ok())
                                .filter(|&n| n > 0)
                                .ok_or(bad)?;
                            let name = tag.attr("name").filter(|s| !s.is_empty()).ok_or(bad)?;
                            let rid = tag
                                .attr_ns(OFFICE_NS, "id")
                                .filter(|s| !s.is_empty())
                                .ok_or(bad)?;
                            left = left
                                .checked_sub(256 + name.len() * 4 + rid.len() * 2)
                                .ok_or(Code::IndexBudget)?;
                            if !ids.insert(sheet_id)
                                || !rels.insert(rid.to_owned())
                                || !names.insert(name.to_lowercase())
                            {
                                return Err(bad);
                            }
                            let state = match tag.attr("state").unwrap_or("visible") {
                                "visible" => SheetState::Visible,
                                "hidden" => SheetState::Hidden,
                                "veryHidden" => SheetState::VeryHidden,
                                _ => return Err(bad),
                            };
                            let part = catalog.graph().edge(source, rid).and_then(|edge| {
                                let Target::Part(n) = edge.target else {
                                    return None;
                                };
                                (edge.office_kind() == Some("worksheet")
                                    && catalog.item(n)?.kind == Kind::Worksheet)
                                    .then_some(n)
                            });
                            if part.is_some_and(|id| !bound.insert(id)) {
                                return Err(bad);
                            }
                            let order = u32::try_from(sheets.len() + 1).map_err(|_| bad)?;
                            sheets.push(Sheet {
                                order,
                                sheet_id,
                                relationship_id: rid.to_owned(),
                                name: name.to_owned(),
                                state,
                                part,
                            });
                        }
                        _ => {}
                    }
                }
                Node::End => {
                    if depth == 2 {
                        inside = false;
                    }
                    depth -= 1;
                }
                _ => {}
            }
            Ok(())
        })?;
        if sheets.is_empty() {
            return Err(Diagnostic {
                role: self.role(),
                code: bad,
            });
        }
        let unbound = catalog
            .candidates(Kind::Worksheet)
            .filter(|id| !bound.contains(id))
            .collect();
        Ok(SheetMap { sheets, unbound })
    }
}
