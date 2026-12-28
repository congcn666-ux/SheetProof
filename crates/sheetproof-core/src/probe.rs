//! M0-07 探针。验证 zip 物理枚举与 quick-xml 命名空间读取。
use std::io::Cursor;
use zip::ZipArchive;

const DUP: &[u8] = include_bytes!("../../../fixtures/synthetic/m0-06-dup-entry.xlsx");
const RENAMED: &[u8] = include_bytes!("../../../fixtures/synthetic/m0-06-renamed-parts.xlsx");

use std::collections::HashSet;

#[derive(Debug, PartialEq)]
enum Error {
    Directory,
    Duplicate,
    Budget,
}

// 仅针对台账中的普通单卷、无注释 ZIP32。按实际目录长度遍历，另核对声明数。
fn physical_names(bytes: &[u8]) -> Result<Vec<&[u8]>, Error> {
    let (body, end) = bytes
        .split_at_checked(bytes.len().saturating_sub(22))
        .ok_or(Error::Directory)?;
    if end.len() != 22 || &end[..8] != b"PK\x05\x06\0\0\0\0" || end[20..] != [0, 0] {
        return Err(Error::Directory);
    }
    let word = |s: &[u8], i: usize| u16::from_le_bytes([s[i], s[i + 1]]) as usize;
    let dword = |i| word(end, i) | word(end, i + 2) << 16;
    let mut dir = body.get(dword(16)..).ok_or(Error::Directory)?;
    if dir.len() != dword(12) || word(end, 8) != word(end, 10) {
        return Err(Error::Directory);
    }
    let mut names = Vec::new();
    while !dir.is_empty() {
        let (header, rest) = dir.split_at_checked(46).ok_or(Error::Directory)?;
        if &header[..4] != b"PK\x01\x02" {
            return Err(Error::Directory);
        }
        let (name, tail) = rest
            .split_at_checked(word(header, 28))
            .ok_or(Error::Directory)?;
        names.push(name);
        dir = tail
            .get(word(header, 30) + word(header, 32)..)
            .ok_or(Error::Directory)?;
    }
    if names.len() != word(end, 10) {
        return Err(Error::Directory);
    }
    Ok(names)
}

fn open(bytes: &[u8]) -> Result<ZipArchive<Cursor<&[u8]>>, Error> {
    let names = physical_names(bytes)?;
    let mut seen = HashSet::new();
    if names.iter().any(|name| !seen.insert(*name)) {
        return Err(Error::Duplicate);
    }
    let mut zip = ZipArchive::new(Cursor::new(bytes)).map_err(|_| Error::Directory)?;
    if names.len() != zip.len() {
        return Err(Error::Directory);
    }
    for (i, name) in names.iter().enumerate() {
        let part = zip.by_index_raw(i).map_err(|_| Error::Directory)?;
        if part.name_raw() != *name {
            return Err(Error::Directory);
        }
        if part.size() > 1 << 20 {
            return Err(Error::Budget);
        }
    }
    Ok(zip)
}

#[test]
fn duplicate_is_visible() {
    assert_eq!(ZipArchive::new(Cursor::new(DUP)).unwrap().len(), 15);
    assert_eq!(physical_names(DUP).unwrap().len(), 16);
    assert_eq!(open(DUP).err(), Some(Error::Duplicate));
    assert_eq!(open(RENAMED).unwrap().len(), 15);
}

#[test]
fn truncated_inconsistent_and_large() {
    assert_eq!(open(&DUP[..DUP.len() - 1]).err(), Some(Error::Directory));
    let mut wrong = DUP.to_vec();
    wrong[DUP.len() - 14..DUP.len() - 10].copy_from_slice(&[15, 0, 15, 0]);
    assert_eq!(open(&wrong).err(), Some(Error::Directory));
    assert_eq!(
        open(include_bytes!(
            "../../../fixtures/synthetic/m0-06-oversize-part.xlsx"
        ))
        .err(),
        Some(Error::Budget)
    );
}

// 只对仓库合成样本做断言，不对用户输入开放。
use quick_xml::{
    events::Event,
    name::{Namespace, ResolveResult::Bound},
    NsReader, XmlVersion,
};
use std::{collections::HashMap, io::Read};

const MAIN: &[u8] = b"http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const REL: &[u8] = b"http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const PKG: &[u8] = b"http://schemas.openxmlformats.org/package/2006/relationships";

#[derive(Debug, Default, PartialEq)]
struct Part {
    fields: Vec<Vec<String>>,
    rows: Vec<Vec<Cell>>,
    link: Option<String>,
    targets: HashMap<String, String>,
}

#[derive(Debug, Clone, PartialEq)]
enum Cell {
    Direct(String),
    Index(usize),
    Missing,
}

const RECORD_TYPE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/pivotCacheRecords";

fn parse(bytes: &[u8]) -> Part {
    let mut reader = NsReader::from_reader(bytes);
    reader.config_mut().expand_empty_elements = true;
    let mut stack = Vec::<String>::new();
    let mut part = Part::default();
    loop {
        match reader.read_resolved_event().unwrap() {
            (ns, Event::Start(e)) => {
                let tag = match ns {
                    Bound(Namespace(MAIN)) => {
                        String::from_utf8(e.local_name().as_ref().to_vec()).unwrap()
                    }
                    Bound(Namespace(PKG)) => format!(
                        "pkg:{}",
                        std::str::from_utf8(e.local_name().as_ref()).unwrap()
                    ),
                    _ => String::new(),
                };
                let attr = |key: &str| {
                    e.try_get_attribute(key).unwrap().map(|a| {
                        a.normalized_value(XmlVersion::Explicit1_0)
                            .unwrap()
                            .into_owned()
                    })
                };
                let value = || attr("v").unwrap();
                match (stack.join("/").as_str(), tag.as_str()) {
                    ("", "pivotCacheDefinition") => {
                        for a in e.attributes() {
                            let a = a.unwrap();
                            let (ns, key) = reader.resolver().resolve_attribute(a.key);
                            if ns == Bound(Namespace(REL)) && key.as_ref() == b"id" {
                                part.link = Some(
                                    a.normalized_value(XmlVersion::Explicit1_0)
                                        .unwrap()
                                        .into_owned(),
                                );
                            }
                        }
                    }
                    ("pkg:Relationships", "pkg:Relationship")
                        if attr("Type").as_deref() == Some(RECORD_TYPE)
                            && attr("TargetMode").as_deref().unwrap_or("Internal")
                                == "Internal" =>
                    {
                        assert!(part
                            .targets
                            .insert(attr("Id").unwrap(), attr("Target").unwrap())
                            .is_none());
                    }
                    ("pivotCacheDefinition/cacheFields", "cacheField") => part.fields.push(vec![]),
                    ("pivotCacheDefinition/cacheFields/cacheField/sharedItems", "s") => {
                        part.fields.last_mut().unwrap().push(value())
                    }
                    ("pivotCacheDefinition/cacheFields/cacheField/sharedItems", _) => {
                        panic!("样本字典不再仅含文本")
                    }
                    ("pivotCacheRecords", "r") => part.rows.push(vec![]),
                    ("pivotCacheRecords/r", kind) => {
                        part.rows.last_mut().unwrap().push(match kind {
                            "x" => Cell::Index(value().parse().unwrap()),
                            "s" | "n" => Cell::Direct(value()),
                            "m" => Cell::Missing,
                            _ => panic!("样本记录出现未覆盖类型"),
                        })
                    }
                    _ => {}
                }
                stack.push(tag);
            }
            (_, Event::End(_)) => {
                stack.pop().unwrap();
            }
            (_, Event::DocType(_)) => panic!("不支持 DTD"),
            (_, Event::Eof) => break,
            _ => {}
        }
    }
    assert!(stack.is_empty());
    part
}

fn cache(bytes: &[u8]) -> Part {
    let mut zip = open(bytes).unwrap();
    let mut parts = HashMap::new();
    for i in 0..zip.len() {
        let mut file = zip.by_index(i).unwrap();
        if file.name().ends_with(".xml") || file.name().ends_with(".rels") {
            let mut buf = Vec::new();
            file.read_to_end(&mut buf).unwrap();
            parts.insert(file.name().to_owned(), parse(&buf));
        }
    }
    let defs: Vec<_> = parts.iter().filter(|(_, p)| !p.fields.is_empty()).collect();
    assert_eq!(defs.len(), 1);
    let (path, definition) = defs[0];
    let (dir, file) = path.rsplit_once('/').unwrap();
    let rels = &parts[&format!("{dir}/_rels/{file}.rels")];
    let target = definition.link.as_ref().and_then(|id| rels.targets.get(id));
    let rows = target.map(|t| {
        assert!(!t.contains('/')); // 台账中只引用同目录记录
        let records = &parts[&format!("{dir}/{t}")];
        assert!(records
            .rows
            .iter()
            .all(|r| r.len() == definition.fields.len()));
        &records.rows
    });
    Part {
        fields: definition.fields.clone(),
        rows: rows.cloned().unwrap_or_default(),
        link: definition.link.clone(),
        ..Part::default()
    }
}

impl Part {
    fn column(&self, col: usize) -> Vec<Option<&str>> {
        self.rows
            .iter()
            .map(|row| match &row[col] {
                Cell::Index(i) => self.fields[col].get(*i).map(String::as_str),
                Cell::Direct(s) => Some(s.as_str()),
                Cell::Missing => None,
            })
            .collect()
    }
}

#[test]
fn excel_direct_and_index() {
    let direct = cache(include_bytes!(
        "../../../fixtures/synthetic/m0-03-pivot-deleted.xlsx"
    ));
    let indexed = cache(include_bytes!(
        "../../../fixtures/synthetic/m0-03-pivot-idfield.xlsx"
    ));
    assert!(direct.fields[1].is_empty());
    assert!(direct.rows.iter().all(|r| matches!(r[1], Cell::Direct(_))));
    assert!(indexed.rows.iter().all(|r| matches!(r[1], Cell::Index(_))));
    assert_eq!(
        indexed.column(1),
        [Some("S001"), Some("S001"), Some("S002"), Some("S002")]
    );
    assert_eq!(direct.column(1), indexed.column(1));
    assert_eq!(direct.column(2)[0], Some("0.1"));
    let absent = cache(include_bytes!(
        "../../../fixtures/synthetic/m0-03-pivot-nosave.xlsx"
    ));
    assert!(absent.link.is_none() && absent.rows.is_empty() && absent.fields[1].is_empty());
}

#[test]
fn field_local_indices_and_missing_slot() {
    let shared = cache(include_bytes!(
        "../../../fixtures/synthetic/m0-05-shared-cache.xlsx"
    ));
    assert_eq!(shared, cache(RENAMED));
    assert_eq!(shared.fields[1], ["S001", "S002", "S003"]);
    assert_eq!(shared.column(0), [Some("甲院"), Some("甲院"), Some("乙院")]);
    assert_eq!(shared.column(1), [Some("S002"), Some("S002"), Some("S001")]);
    let mixed = cache(include_bytes!(
        "../../../fixtures/synthetic/m0-05-mixed-cache.xlsx"
    ));
    assert_eq!(mixed.column(2), [Some("S001"), None, Some("无")]);
    assert_eq!(mixed.column(3)[1], Some("2"));
    let allowed = cache(include_bytes!(
        "../../../fixtures/synthetic/m0-05-allowed-only.xlsx"
    ));
    assert_eq!(allowed.fields.len(), 2);
    assert_eq!(allowed.rows.len(), 3);
    for col in 0..2 {
        assert!(allowed.fields[col]
            .iter()
            .map(String::as_str)
            .chain(allowed.column(col).into_iter().map(Option::unwrap))
            .all(|s| !["S001", "S002", "S003"].contains(&s)));
    }
}

#[test]
fn broken_links_and_indices_do_not_guess() {
    let bad = cache(include_bytes!(
        "../../../fixtures/synthetic/m0-06-index-99.xlsx"
    ));
    assert_eq!(bad.rows[0][1], Cell::Index(99));
    assert_eq!(bad.column(1), [None, Some("S002"), Some("S001")]);
    let broken = cache(include_bytes!(
        "../../../fixtures/synthetic/m0-06-broken-link.xlsx"
    ));
    assert_eq!(broken.link.as_deref(), Some("rId9"));
    assert!(broken.rows.is_empty());
    assert_eq!(broken.fields[1], ["S001", "S002", "S003"]);
}

#[test]
fn namespace_not_spelling() {
    let p = parse(br#"<a:pivotCacheRecords xmlns:a="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:b="urn:other"><b:r><a:s v="ignore"/></b:r><a:r><a:s v="A&amp;B"/></a:r></a:pivotCacheRecords>"#);
    assert_eq!(p.rows, [vec![Cell::Direct("A&B".into())]]);
}
