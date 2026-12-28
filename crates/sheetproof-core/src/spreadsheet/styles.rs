//! 按单元格样式解释数字语义，不渲染显示值，也不计算公式或转换浮点数。
use super::{Cell, Storage};
use crate::{
    engine::{Code, Diagnostic},
    package::{xml::Node, Catalog, Kind, Source, Target, Workbook, MAIN_NS},
};
use std::{
    collections::HashMap,
    io::{Read, Seek},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DateSystem {
    Excel1900,
    Excel1904,
}

pub enum Scalar<'a> {
    Blank,
    Text(&'a str),
    Number(&'a str),
    DateSerial(&'a str, DateSystem),
    IsoDate(&'a str),
    Boolean(bool),
    Error(&'a str),
    Uncertain,
}

#[derive(Clone, Copy)]
enum Format {
    Numeric,
    Date,
    Unknown,
}

pub struct Styles {
    pub date_system: DateSystem,
    // 保存样式表实际顺序，不用声明的 count 扩容。
    formats: Vec<(u32, Format)>,
}

impl Styles {
    pub fn format_id(&self, style: u32) -> Option<u32> {
        self.formats.get(style as usize).map(|f| f.0)
    }
}

// 内置编号对应表见 Microsoft Learn 的 Spreadsheet.NumberingFormat（含中日韩地区格式）。
fn builtin(id: u32) -> Format {
    match id {
        14..=22 | 27..=36 | 45..=47 | 50..=58 => Format::Date,
        0..=13 | 37..=44 | 48 | 49 => Format::Numeric,
        _ => Format::Unknown,
    }
}

fn custom(code: &str) -> Format {
    let mut chars = code.chars();
    let mut quoted = false;
    let mut date = false;
    if code.is_empty() {
        return Format::Unknown;
    }
    while let Some(c) = chars.next() {
        match c {
            '"' => quoted = !quoted,
            _ if quoted => {}
            '\\' | '_' | '*' => {
                if chars.next().is_none() {
                    return Format::Unknown;
                }
            }
            '[' => {
                let tail = chars.as_str();
                let Some((token, rest)) = tail.split_once(']') else {
                    return Format::Unknown;
                };
                if matches!(
                    token.to_ascii_lowercase().as_str(),
                    "h" | "hh" | "m" | "mm" | "s" | "ss"
                ) {
                    date = true;
                }
                chars = rest.chars();
            }
            _ if matches!(c.to_ascii_lowercase(), 'y' | 'm' | 'd' | 'h' | 's') => date = true,
            _ => {}
        }
    }
    if quoted {
        Format::Unknown
    } else if date {
        Format::Date
    } else {
        Format::Numeric
    }
}

pub(crate) fn numeric(raw: &str) -> bool {
    let digits = |s: &str| s.bytes().all(|c| c.is_ascii_digit());
    let raw = raw.trim();
    let unsigned = raw.strip_prefix(['+', '-']).unwrap_or(raw);
    let mantissa = match unsigned.split_once(['E', 'e']) {
        None => unsigned,
        Some((m, e)) => {
            let e = e.strip_prefix(['+', '-']).unwrap_or(e);
            if e.is_empty() || !digits(e) {
                return false;
            }
            m
        }
    };
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    !(whole.is_empty() && fraction.is_empty()) && digits(whole) && digits(fraction)
}

impl Cell<'_> {
    /// 公式只解释保存的缓存，是否允许使用须由上层结合 cache_state 与策略决定。
    pub fn scalar(&self, styles: &Styles) -> Scalar<'_> {
        if self.issue.is_some() {
            return Scalar::Uncertain;
        }
        let Some(value) = self.value() else {
            return if self.formula.is_some() {
                Scalar::Uncertain
            } else {
                Scalar::Blank
            };
        };
        match self.storage {
            Storage::Number if numeric(value) => {
                match styles.formats.get(self.style.unwrap_or(0) as usize) {
                    Some((_, Format::Date)) => Scalar::DateSerial(value, styles.date_system),
                    Some((_, Format::Numeric)) => Scalar::Number(value),
                    _ => Scalar::Uncertain,
                }
            }
            Storage::Date if !value.is_empty() => Scalar::IsoDate(value),
            Storage::Boolean => self.boolean().map_or(Scalar::Uncertain, Scalar::Boolean),
            Storage::Error => Scalar::Error(value),
            Storage::Shared | Storage::Inline | Storage::Text => Scalar::Text(value),
            _ => Scalar::Uncertain,
        }
    }
}

fn flag(value: Option<&str>) -> Result<Option<bool>, Code> {
    match value {
        Some("true" | "1") => Ok(Some(true)),
        Some("false" | "0") => Ok(Some(false)),
        None => Ok(None),
        _ => Err(Code::InvalidStyles),
    }
}

impl<R: Read + Seek> Workbook<'_, R> {
    pub fn styles(&mut self, catalog: &Catalog) -> Result<Styles, Diagnostic> {
        let bad = Code::InvalidStyles;
        let error = Diagnostic {
            role: self.role(),
            code: bad,
        };
        let mut depth = 0;
        let mut date_system = None;
        self.xml(self.workbook_id(), |node| {
            match node {
                Node::Start(tag) => {
                    depth += 1;
                    if depth == 2 && tag.ns == MAIN_NS && tag.name == "workbookPr" {
                        if date_system.is_some() {
                            return Err(bad);
                        }
                        date_system = Some(if flag(tag.attr("date1904"))? == Some(true) {
                            DateSystem::Excel1904
                        } else {
                            DateSystem::Excel1900
                        });
                    }
                }
                Node::End => depth -= 1,
                _ => {}
            }
            Ok(())
        })?;
        let date_system = date_system.unwrap_or(DateSystem::Excel1900);
        let mut links = catalog
            .graph()
            .edges(Source::Part(self.workbook_id()))
            .filter(|(_, e)| e.office_kind() == Some("styles"));
        let Some((_, link)) = links.next() else {
            return Ok(Styles {
                date_system,
                formats: vec![(0, Format::Numeric)],
            });
        };
        let Target::Part(part) = link.target else {
            return Err(error);
        };
        if links.next().is_some() || catalog.item(part).map(|i| i.kind) != Some(Kind::Styles) {
            return Err(error);
        }
        let mut left = self.control().budget().index_bytes;
        let mut custom_formats = HashMap::new();
        let mut base = Vec::new();
        let mut cells = Vec::new();
        let mut section = String::new();
        self.xml(part, |node| {
            match node {
                Node::Start(tag) => {
                    depth += 1;
                    if depth == 2 {
                        section = if tag.ns == MAIN_NS {
                            tag.name
                        } else {
                            String::new()
                        };
                    } else if depth == 3 && tag.ns == MAIN_NS {
                        let id = |k| {
                            tag.attr(k)
                                .map(str::parse::<u32>)
                                .transpose()
                                .map_err(|_| bad)
                        };
                        match (section.as_str(), tag.name.as_str()) {
                            ("numFmts", "numFmt") => {
                                left = left.checked_sub(64).ok_or(Code::IndexBudget)?;
                                let format = custom(tag.attr("formatCode").ok_or(bad)?);
                                if custom_formats
                                    .insert(id("numFmtId")?.ok_or(bad)?, format)
                                    .is_some()
                                {
                                    return Err(bad);
                                }
                            }
                            ("cellStyleXfs", "xf") => {
                                left = left.checked_sub(8).ok_or(Code::IndexBudget)?;
                                base.push(id("numFmtId")?.unwrap_or(0));
                            }
                            ("cellXfs", "xf") => {
                                left = left.checked_sub(64).ok_or(Code::IndexBudget)?;
                                cells.push((
                                    id("numFmtId")?,
                                    id("xfId")?,
                                    flag(tag.attr("applyNumberFormat"))?,
                                ));
                            }
                            _ => {}
                        }
                    }
                }
                Node::End => depth -= 1,
                _ => {}
            }
            Ok(())
        })?;
        if cells.is_empty() {
            return Err(error);
        }
        let mut formats = Vec::with_capacity(cells.len());
        for (format, parent, apply) in cells {
            let id = match (format, apply) {
                (Some(id), None | Some(true)) => id,
                _ => match parent {
                    Some(i) => *base.get(i as usize).ok_or(error)?,
                    None => 0,
                },
            };
            let kind = custom_formats
                .get(&id)
                .copied()
                .unwrap_or_else(|| builtin(id));
            formats.push((id, kind));
        }
        Ok(Styles {
            date_system,
            formats,
        })
    }
}
