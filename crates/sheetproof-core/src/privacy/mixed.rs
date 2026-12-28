//! 单个文本节点内的有界搜索。粗筛后重查原文跨度，避免放宽邮箱本地部分等规则。
use super::{
    charge, normalize, Code, Hit, Matcher, Patterns, Role, ScanControl, Semantic, ValueKind,
};
use aho_corasick::{AhoCorasick, AhoCorasickKind};
use std::collections::BTreeMap;

pub(super) struct Search {
    semantic: Semantic,
    ac: AhoCorasick,
}
pub(super) fn build(
    groups: &Patterns<'_>,
    left: &mut usize,
    control: &ScanControl,
) -> Result<Vec<Search>, Code> {
    let mut search = Vec::new();
    for (&semantic, map) in groups {
        let mut keys = Vec::new();
        let mut estimate = 0;
        for k in map.keys() {
            if k.chars().take(6).count() < 6 {
                continue;
            }
            if keys.len() % 1024 == 0 {
                control.check(Role::Source).map_err(|e| e.code)?
            }
            estimate += 128 + 48 * k.len();
            if estimate > *left {
                return Err(Code::IndexBudget);
            }
            keys.push(k.as_ref());
        }
        if keys.is_empty() {
            continue;
        }
        let ac = AhoCorasick::builder()
            .kind(Some(AhoCorasickKind::ContiguousNFA))
            .ascii_case_insensitive(matches!(semantic, Semantic::Email | Semantic::Identifier))
            .build(keys)
            .map_err(|_| Code::IndexBudget)?;
        charge(left, ac.memory_usage())?;
        search.push(Search { semantic, ac });
    }
    Ok(search)
}

// 每个输出字节保存对应原字符的起止位置。匹配跨度不会越过单元格边界。
fn project(semantic: Semantic, text: &str) -> (String, Vec<(usize, usize)>) {
    let mut out = String::with_capacity(text.len());
    let mut positions = Vec::with_capacity(text.len());
    for (start, c) in text.char_indices() {
        if semantic == Semantic::Phone && matches!(c, ' ' | '-' | '(' | ')') {
            continue;
        }
        let end = start + c.len_utf8();
        let ch = if matches!(semantic, Semantic::Phone | Semantic::Identifier)
            && ('０'..='９').contains(&c)
        {
            char::from(b'0' + (c as u32 - '０' as u32) as u8)
        } else {
            c
        };
        out.push(ch);
        positions.resize(out.len(), (start, end));
    }
    (out, positions)
}
fn joins(semantic: Semantic, c: char) -> bool {
    (c.is_ascii_alphanumeric() && (semantic != Semantic::Phone || c.is_ascii_digit()))
        || ('０'..='９').contains(&c)
        || matches!(c, '_' | '*' | '•' | '…' | '＊')
        || (semantic == Semantic::Email && matches!(c, '@' | '+' | '.' | '-'))
        || (semantic == Semantic::Phone && c == '+')
}
impl Matcher<'_> {
    /// 每个字段和原值在同一物理位置只记一次。精确出现优先。
    pub fn text(&self, raw: &str) -> Result<Vec<Hit>, Code> {
        let mut found = BTreeMap::new();
        for hit in self.whole(ValueKind::Text, raw)? {
            found.insert((hit.field, hit.value_id), hit);
        }
        let mut remaining = self.control.budget().match_candidates;
        for Search { semantic, ac } in &self.search {
            if raw.len() < ac.min_pattern_len() {
                continue;
            }
            let (haystack, positions) = project(*semantic, raw);
            for m in ac.find_overlapping_iter(&haystack) {
                self.control.check(Role::Published).map_err(|e| e.code)?;
                remaining = remaining.checked_sub(1).ok_or(Code::CandidateLimit)?;
                if haystack[..m.start()]
                    .chars()
                    .next_back()
                    .is_some_and(|c| joins(*semantic, c))
                    || haystack[m.end()..]
                        .chars()
                        .next()
                        .is_some_and(|c| joins(*semantic, c))
                {
                    continue;
                }
                let start = positions[m.start()].0;
                let end = positions[m.end() - 1].1;
                // 英文标签和电话之间的空格是边界，直接贴住字母时仍需拒绝。
                if *semantic == Semantic::Phone
                    && (raw[..start]
                        .chars()
                        .next_back()
                        .is_some_and(|c| c.is_ascii_alphabetic())
                        || raw[end..]
                            .chars()
                            .next()
                            .is_some_and(|c| c.is_ascii_alphabetic()))
                {
                    continue;
                }
                let span = &raw[start..end];
                let (key, changes) = normalize(*semantic, span);
                let Some(patterns) = self.groups[semantic].get(key.as_str()) else {
                    continue;
                };
                remaining = remaining
                    .checked_sub(patterns.len() - 1)
                    .ok_or(Code::CandidateLimit)?;
                let collision = patterns.iter().any(|p| p.value_id != patterns[0].value_id);
                for pattern in patterns {
                    let hit = pattern.hit(*semantic, ValueKind::Text, span, changes, collision);
                    let prev = found.entry((hit.field, hit.value_id)).or_insert(hit);
                    if hit.exact && !prev.exact {
                        *prev = hit
                    }
                }
            }
        }
        Ok(found.into_values().collect())
    }
}
