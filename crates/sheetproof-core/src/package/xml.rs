//! UTF-8 XML 1.0 事件流。禁止 DTD，读事件前限制可消费的字节数。
use crate::engine::{Code, Role, ScanControl};
use quick_xml::{events::Event, name::ResolveResult, NsReader, XmlVersion};
use std::{
    collections::HashMap,
    io::{BufReader, Read},
};

pub struct Tag {
    pub ns: String,
    pub name: String,
    attrs: HashMap<String, HashMap<String, String>>,
}

impl Tag {
    pub(crate) fn attr_count(&self) -> usize {
        self.attrs.values().map(HashMap::len).sum()
    }
    pub fn attr(&self, key: &str) -> Option<&str> {
        self.attr_ns("", key)
    }
    pub fn attr_ns(&self, ns: &str, key: &str) -> Option<&str> {
        self.attrs.get(ns)?.get(key).map(String::as_str)
    }
}

pub enum Node<'a> {
    Start(Tag),
    Text(&'a str),
    End,
}

fn utf8(bytes: &[u8]) -> Result<&str, Code> {
    std::str::from_utf8(bytes).map_err(|_| Code::InvalidXml)
}

fn namespace(ns: ResolveResult<'_>) -> Result<String, Code> {
    match ns {
        ResolveResult::Bound(n) if n.0.len() <= 4096 => Ok(utf8(n.0)?.to_owned()),
        ResolveResult::Unbound => Ok(String::new()),
        _ => Err(Code::InvalidXml),
    }
}

fn valid(text: &str) -> bool {
    text.chars().all(|c|matches!(c,'\t'|'\n'|'\r'|'\u{20}'..='\u{d7ff}'|'\u{e000}'..='\u{fffd}'|'\u{10000}'..='\u{10ffff}'))
}

/// 用于富文本等跨子元素的单项内容，追加之前检查总长。
pub fn append_text(target: &mut String, value: &str, limit: usize) -> Result<(), Code> {
    if value.len() > limit.saturating_sub(target.len()) {
        return Err(Code::TextLimit);
    }
    target.push_str(value);
    Ok(())
}

pub fn walk(
    input: &mut dyn Read,
    role: Role,
    control: &ScanControl,
    mut emit: impl FnMut(Node<'_>) -> Result<(), Code>,
) -> Result<(), Code> {
    let budget = control.budget();
    let mut reader = NsReader::from_reader(BufReader::new(input).take(0));
    reader.config_mut().expand_empty_elements = true;
    reader.config_mut().check_comments = true;
    let mut buf = Vec::new();
    let mut depth = 0usize;
    let mut root = false;
    let mut events_left = budget.xml_events;
    let mut text_bytes = 0usize;
    loop {
        control.check(role).map_err(|d| d.code)?;
        buf.clear();
        // quick-xml 可能预读下一个分隔符，另用逻辑位置校验事件的精确长度。
        let before = reader.buffer_position();
        reader
            .get_mut()
            .set_limit((budget.event_bytes as u64).saturating_add(2));
        let event = reader.read_event_into(&mut buf);
        if reader.get_mut().limit() == 0
            || reader.buffer_position() - before > budget.event_bytes as u64
        {
            return Err(Code::EventLimit);
        }
        let event = event.map_err(|_| Code::InvalidXml)?;
        if !matches!(event, Event::Eof) {
            events_left = events_left.checked_sub(1).ok_or(Code::EventLimit)?;
        }
        let mut text = |s: &str| -> Result<(), Code> {
            if !valid(s) {
                return Err(Code::InvalidXml);
            }
            if depth == 0 {
                if s.trim_matches([' ', '\t', '\n', '\r']).is_empty() {
                    return Ok(());
                }
                return Err(Code::InvalidXml);
            }
            text_bytes = text_bytes
                .checked_add(s.len())
                .filter(|len| *len <= budget.text_bytes)
                .ok_or(Code::TextLimit)?;
            emit(Node::Text(s))
        };
        match event {
            Event::Start(e) => {
                if depth == 0 && root {
                    return Err(Code::InvalidXml);
                }
                root = true;
                depth += 1;
                if depth > budget.xml_depth {
                    return Err(Code::XmlDepth);
                }
                text_bytes = 0;
                let (ns, local) = reader.resolver().resolve_element(e.name());
                let mut tag = Tag {
                    ns: namespace(ns)?,
                    name: utf8(local.as_ref())?.to_owned(),
                    attrs: HashMap::new(),
                };
                for (index, attr) in e.attributes().enumerate() {
                    if index >= 1024 {
                        return Err(Code::EventLimit);
                    }
                    let attr = attr.map_err(|_| Code::InvalidXml)?;
                    if attr.value.contains(&b'<') {
                        return Err(Code::InvalidXml);
                    }
                    let value = attr
                        .normalized_value(XmlVersion::Explicit1_0)
                        .map_err(|_| Code::InvalidXml)?;
                    if !valid(&value) {
                        return Err(Code::InvalidXml);
                    }
                    if attr.key.as_namespace_binding().is_some() {
                        continue;
                    }
                    if value.len() > budget.text_bytes {
                        return Err(Code::TextLimit);
                    }
                    let (ns, key) = reader.resolver().resolve_attribute(attr.key);
                    let attrs = tag.attrs.entry(namespace(ns)?).or_default();
                    if attrs
                        .insert(utf8(key.as_ref())?.to_owned(), value.into_owned())
                        .is_some()
                    {
                        return Err(Code::InvalidXml);
                    }
                }
                emit(Node::Start(tag))?;
            }
            Event::End(_) => {
                depth = depth.checked_sub(1).ok_or(Code::InvalidXml)?;
                text_bytes = 0;
                emit(Node::End)?;
            }
            Event::Text(t) => text(&t.xml10_content().map_err(|_| Code::InvalidXml)?)?,
            Event::CData(t) if depth > 0 => {
                text(&t.xml10_content().map_err(|_| Code::InvalidXml)?)?
            }
            Event::GeneralRef(r) if depth > 0 => {
                if let Some(c) = r.resolve_char_ref().map_err(|_| Code::InvalidXml)? {
                    text(c.encode_utf8(&mut [0; 4]))?;
                } else {
                    let name = utf8(r.as_ref())?;
                    text(
                        quick_xml::escape::resolve_predefined_entity(name)
                            .ok_or(Code::InvalidXml)?,
                    )?;
                }
            }
            Event::DocType(_) => return Err(Code::DtdForbidden),
            Event::Decl(decl) if before == 0 => {
                if decl.version().map_err(|_| Code::InvalidXml)?.as_ref() != b"1.0" {
                    return Err(Code::InvalidXml);
                }
                if let Some(enc) = decl.encoding() {
                    if !enc
                        .map_err(|_| Code::InvalidXml)?
                        .eq_ignore_ascii_case(b"UTF-8")
                    {
                        return Err(Code::InvalidXml);
                    }
                }
            }
            Event::Comment(_) | Event::PI(_) => {}
            Event::Eof if root && depth == 0 => return control.check(role).map_err(|d| d.code),
            _ => return Err(Code::InvalidXml),
        }
    }
}
