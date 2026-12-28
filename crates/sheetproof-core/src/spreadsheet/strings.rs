use super::CellPosition;
use crate::{
    engine::{Code, Diagnostic, Role},
    package::{
        xml::{append_text, Node},
        Catalog, Kind, Source, Target, Workbook, MAIN_NS,
    },
};
use std::io::{Read, Seek};

#[derive(Default)]
pub struct RichText {
    pub text: String,
    pub phonetic: String,
    pub has_extension: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Context {
    Root,
    Run,
    Text,
    Phonetic,
    Note,
    Style,
    Other,
}

/// 单个 si 或 is 的状态。样式及注音不得进入正文。
pub struct InlineText {
    stack: Vec<Context>,
    limit: usize,
    value: RichText,
    seen: bool,
}

impl InlineText {
    pub fn new(limit: usize) -> Self {
        Self {
            stack: Vec::new(),
            limit,
            value: RichText::default(),
            seen: false,
        }
    }
    pub fn push(&mut self, node: Node<'_>) -> Result<(), Code> {
        self.accept(node, "is")
    }
    pub(crate) fn accept(&mut self, node: Node<'_>, root: &str) -> Result<(), Code> {
        use Context::*;
        let bad = Code::InvalidStrings;
        match node {
            Node::Start(tag) => {
                let name = if tag.ns == MAIN_NS {
                    tag.name.as_str()
                } else {
                    ""
                };
                let context = match (self.stack.last().copied(), name) {
                    (None, n) if n == root && !self.seen => {
                        self.seen = true;
                        Root
                    }
                    (None, _) => return Err(bad),
                    (Some(Root), "r") => Run,
                    (Some(Root | Run), "t") => Text,
                    (Some(Root), "rPh") => Phonetic,
                    (Some(Phonetic), "t") => Note,
                    (Some(Root), "phoneticPr") | (Some(Run), "rPr") | (Some(Style), _) => Style,
                    (Some(Text | Note), _) => return Err(bad),
                    _ => {
                        self.value.has_extension = true;
                        Other
                    }
                };
                self.stack.push(context);
            }
            Node::Text(s) => match self.stack.last() {
                Some(Text) => append_text(&mut self.value.text, s, self.limit)?,
                Some(Note) => append_text(&mut self.value.phonetic, s, self.limit)?,
                Some(Style | Other) => {}
                _ if s.trim().is_empty() => {}
                _ => return Err(bad),
            },
            Node::End => {
                self.stack.pop().ok_or(bad)?;
            }
        }
        Ok(())
    }
    pub fn finish(self) -> Result<RichText, Code> {
        if !self.seen || !self.stack.is_empty() {
            return Err(Code::InvalidStrings);
        }
        Ok(self.value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextError {
    pub role: Role,
    pub part: usize,
    pub row: u32,
    pub column: u16,
    pub code: Code,
}

pub struct StringTable {
    role: Role,
    part: Option<usize>,
    values: Vec<RichText>,
}

impl StringTable {
    pub(crate) fn unavailable(role: Role) -> Self {
        Self {
            role,
            part: None,
            values: Vec::new(),
        }
    }
    pub fn part(&self) -> Option<usize> {
        self.part
    }
    pub fn values(&self) -> &[RichText] {
        &self.values
    }
    pub fn resolve(
        &self,
        index: &str,
        part: usize,
        pos: CellPosition,
    ) -> Result<&RichText, TextError> {
        let error = |code| TextError {
            role: self.role,
            part,
            row: pos.row,
            column: pos.column,
            code,
        };
        if self.part.is_none() {
            return Err(error(Code::MissingStrings));
        }
        let index = index.trim();
        if !index.bytes().all(|b| b.is_ascii_digit()) {
            return Err(error(Code::InvalidStringIndex));
        }
        let i = index
            .parse::<usize>()
            .map_err(|_| error(Code::InvalidStringIndex))?;
        self.values.get(i).ok_or(error(Code::StringOutOfRange))
    }
}

impl<R: Read + Seek> Workbook<'_, R> {
    /// 独立枚举指定字符串表，不根据 uniqueCount 分配内存或跳过未引用项。
    pub fn walk_strings(
        &mut self,
        part: usize,
        mut visit: impl FnMut(usize, RichText) -> Result<(), Code>,
    ) -> Result<(), Diagnostic> {
        let limit = self.control().budget().text_bytes;
        let mut depth = 0;
        let mut current = None;
        let mut index = 0;
        self.xml(part, |node| {
            let end = matches!(node, Node::End);
            if let Node::Start(ref tag) = node {
                depth += 1;
                if depth == 1 && (tag.ns != MAIN_NS || tag.name != "sst") {
                    return Err(Code::InvalidStrings);
                }
                if depth == 2 {
                    if tag.ns != MAIN_NS {
                        return Err(Code::InvalidStrings);
                    }
                    match tag.name.as_str() {
                        "si" => current = Some(InlineText::new(limit)),
                        "extLst" => {}
                        _ => return Err(Code::InvalidStrings),
                    }
                }
            }
            if let Some(builder) = current.as_mut() {
                builder.accept(node, "si")?;
                if end && depth == 2 {
                    let value = current.take().ok_or(Code::InvalidStrings)?.finish()?;
                    visit(index, value)?;
                    index += 1;
                }
            } else if depth == 1 && matches!(node,Node::Text(s) if !s.trim().is_empty()) {
                return Err(Code::InvalidStrings);
            }
            if end {
                depth -= 1;
            }
            Ok(())
        })
    }

    pub fn string_table(&mut self, catalog: &Catalog) -> Result<StringTable, Diagnostic> {
        let mut left = self.control().budget().index_bytes;
        self.string_table_limited(catalog, &mut left)
    }

    pub(crate) fn string_table_limited(
        &mut self,
        catalog: &Catalog,
        left: &mut usize,
    ) -> Result<StringTable, Diagnostic> {
        let role = self.role();
        let mut links = catalog
            .graph()
            .edges(Source::Part(self.workbook_id()))
            .filter(|(_, e)| e.office_kind() == Some("sharedStrings"));
        let part = match links.next().map(|(_, e)| e.target) {
            Some(Target::Part(n))
                if catalog
                    .item(n)
                    .is_some_and(|p| p.kind == Kind::SharedStrings) =>
            {
                Some(n)
            }
            _ => None,
        };
        if links.next().is_some() {
            return Err(Diagnostic {
                role,
                code: Code::InvalidRelationship,
            });
        }
        let mut values = Vec::new();
        if let Some(id) = part {
            self.walk_strings(id, |_, value| {
                let size = 2 * std::mem::size_of::<RichText>()
                    + value.text.capacity()
                    + value.phonetic.capacity();
                *left = left.checked_sub(size).ok_or(Code::IndexBudget)?;
                values.push(value);
                Ok(())
            })?;
        }
        Ok(StringTable { role, part, values })
    }
}
