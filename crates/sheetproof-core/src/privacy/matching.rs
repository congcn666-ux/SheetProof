//! 规则 v1。按用户已确认的语义选择转换，保留原值之间的冲突。
use super::{charge, precision_risk, Semantic, SourceFields, ValueKind};
use crate::engine::{Code, Role, ScanControl};
use std::collections::{BTreeMap, HashMap};
use unicode_normalization::UnicodeNormalization;

#[derive(Clone, Copy, Default, Debug)]
pub struct Changes {
    pub nfc: bool,
    pub width: bool,
    pub final_x: bool,
    pub phone: bool,
    pub domain: bool,
}
impl Changes {
    fn union(self, b: Self) -> Self {
        Self {
            nfc: self.nfc || b.nfc,
            width: self.width || b.width,
            final_x: self.final_x || b.final_x,
            phone: self.phone || b.phone,
            domain: self.domain || b.domain,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Strength {
    Exact,
    Review,
}
/// 值编号只用于本次会话内去重，不属于外发报告。
#[derive(Clone, Copy)]
pub struct Hit {
    pub field: u16,
    pub value_id: u32,
    pub strength: Strength,
    pub exact: bool,
    pub version: u8,
    pub changes: Changes,
    pub collision: bool,
    pub precision_risk: bool,
    pub cached: bool,
    pub short: bool,
}
fn normalize(semantic: Semantic, raw: &str) -> (String, Changes) {
    let mut flags = Changes::default();
    let mut out = match semantic {
        Semantic::Text | Semantic::Name => {
            let n: String = raw.nfc().collect();
            flags.nfc = n != raw;
            n
        }
        Semantic::Identifier | Semantic::Phone => raw
            .chars()
            .map(|c| {
                if ('０'..='９').contains(&c) {
                    flags.width = true;
                    char::from(b'0' + (c as u32 - '０' as u32) as u8)
                } else {
                    c
                }
            })
            .collect(),
        Semantic::Email => raw.to_owned(),
    };
    match semantic {
        Semantic::Identifier if out.ends_with('x') => {
            flags.final_x = true;
            out.pop();
            out.push('X');
        }
        Semantic::Phone => {
            let digits: String = out
                .chars()
                .filter(|c| !matches!(c, ' ' | '-' | '(' | ')'))
                .collect();
            let number = digits.strip_prefix('+').unwrap_or(&digits);
            if !number.is_empty() && number.bytes().all(|c| c.is_ascii_digit()) {
                flags.phone = digits != out;
                out = digits;
            }
        }
        Semantic::Email => {
            if let Some((local, domain)) = out.split_once('@') {
                if !local.is_empty() && !domain.is_empty() && !domain.contains('@') {
                    flags.domain = domain.bytes().any(|c| c.is_ascii_uppercase());
                    let start = local.len() + 1;
                    out[start..].make_ascii_lowercase();
                }
            }
        }
        _ => {}
    }
    (out, flags)
}

#[derive(Clone, Copy)]
struct Pattern<'a> {
    raw: &'a str,
    field: u16,
    value_id: u32,
    changes: Changes,
    cached: bool,
}
impl Pattern<'_> {
    fn hit(
        &self,
        semantic: Semantic,
        kind: ValueKind,
        raw: &str,
        changes: Changes,
        collision: bool,
    ) -> Hit {
        let exact = self.raw == raw;
        let precision_risk = precision_risk(kind, raw);
        let short = self.raw.chars().take(6).count() < 6;
        let specific = match semantic {
            Semantic::Identifier => kind == ValueKind::Text && !raw.contains(['*', '•', '…']),
            Semantic::Phone => {
                let (s, _) = normalize(semantic, raw);
                let digits = s.strip_prefix('+').unwrap_or(&s);
                kind == ValueKind::Text
                    && digits.len() >= 7
                    && digits.bytes().all(|b| b.is_ascii_digit())
            }
            Semantic::Email => {
                kind == ValueKind::Text
                    && raw.split_once('@').is_some_and(|(l, d)| {
                        !l.is_empty()
                            && !d.is_empty()
                            && !d.contains('@')
                            && !raw.contains('*')
                            && !raw.contains(char::is_whitespace)
                    })
            }
            Semantic::Text | Semantic::Name => false,
        };
        let reliable = exact && !short && specific && !self.cached && !precision_risk && !collision;
        Hit {
            field: self.field,
            value_id: self.value_id,
            strength: if reliable {
                Strength::Exact
            } else {
                Strength::Review
            },
            exact,
            version: 1,
            changes: if exact {
                Changes::default()
            } else {
                self.changes.union(changes)
            },
            collision,
            precision_risk,
            cached: self.cached,
            short,
        }
    }
}

type Patterns<'a> = BTreeMap<Semantic, HashMap<Box<str>, Vec<Pattern<'a>>>>;
#[path = "mixed.rs"]
mod mixed;
pub struct Matcher<'a> {
    search: Vec<mixed::Search>,
    pub(super) bytes_left: usize,
    fields: &'a SourceFields,
    groups: Patterns<'a>,
    control: &'a ScanControl,
}
impl SourceFields {
    pub fn matcher<'a>(&'a self, control: &'a ScanControl) -> Result<Matcher<'a>, Code> {
        if !self.can_index() {
            return Err(Code::EmptySelection);
        }
        let mut left = self.bytes_left;
        let mut groups = Patterns::new();
        if let Some(text) = self.values.get(&ValueKind::Text) {
            for (raw, value) in text {
                control.check(Role::Source).map_err(|e| e.code)?;
                for (&field, origin) in &value.origins {
                    let semantic = self.reviews[field as usize - 1].semantic;
                    let (key, changes) = normalize(semantic, raw);
                    charge(&mut left, 256 + key.len())?;
                    groups
                        .entry(semantic)
                        .or_default()
                        .entry(key.into_boxed_str())
                        .or_default()
                        .push(Pattern {
                            field,
                            raw,
                            value_id: value.id,
                            changes,
                            cached: origin.cached > 0,
                        });
                }
            }
        }
        let search = mixed::build(&groups, &mut left, control)?;
        Ok(Matcher {
            search,
            bytes_left: left,
            fields: self,
            groups,
            control,
        })
    }
}
impl Matcher<'_> {
    pub fn whole(&self, kind: ValueKind, raw: &str) -> Result<Vec<Hit>, Code> {
        self.control.check(Role::Published).map_err(|e| e.code)?;
        if raw.len() > self.control.budget().text_bytes {
            return Err(Code::TextLimit);
        }
        let mut hits = Vec::new();
        if kind == ValueKind::Text {
            for (&semantic, map) in &self.groups {
                let (key, changes) = normalize(semantic, raw);
                if let Some(patterns) = map.get(key.as_str()) {
                    let collision = patterns.iter().any(|p| p.value_id != patterns[0].value_id);
                    if hits.len() + patterns.len() > self.control.budget().match_candidates {
                        return Err(Code::CandidateLimit);
                    }
                    for p in patterns {
                        hits.push(p.hit(semantic, kind, raw, changes, collision));
                    }
                }
            }
        } else if let Some(v) = self.fields.values.get(&kind).and_then(|m| m.get(raw)) {
            if v.origins.len() > self.control.budget().match_candidates {
                return Err(Code::CandidateLimit);
            }
            for (&field, o) in &v.origins {
                let p = Pattern {
                    raw,
                    field,
                    value_id: v.id,
                    changes: Changes::default(),
                    cached: o.cached > 0,
                };
                hits.push(p.hit(
                    self.fields.reviews[field as usize - 1].semantic,
                    kind,
                    raw,
                    Changes::default(),
                    false,
                ));
            }
        }
        hits.sort_unstable_by_key(|h| (h.field, h.value_id));
        Ok(hits)
    }
}
