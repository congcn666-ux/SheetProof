#![allow(dead_code)]
use sheetproof_core::{
    engine::{Code, Role, ScanControl},
    package::{Package, Workbook},
};
use std::{
    io::{Cursor, Write},
    path::Path,
};
use zip::{write::SimpleFileOptions, ZipWriter};

pub const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
pub const OFFICE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
pub const BOOK: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml";

pub fn zip(parts: &[(&str, &str)]) -> Vec<u8> {
    let mut out = ZipWriter::new(Cursor::new(vec![]));
    for (name, content) in parts {
        out.start_file(*name, SimpleFileOptions::default()).unwrap();
        out.write_all(content.as_bytes()).unwrap();
    }
    out.finish().unwrap().into_inner()
}

pub fn types(extra: &str) -> String {
    format!(
        r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
    <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
    <Default Extension="xml" ContentType="application/xml"/>{extra}</Types>"#
    )
}

pub fn rels(children: &str) -> String {
    format!(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{children}</Relationships>"#
    )
}

pub fn link(id: &str, kind: &str, target: &str) -> String {
    format!(r#"<Relationship Id="{id}" Type="{OFFICE}/{kind}" Target="{target}"/>"#)
}

pub fn main_type() -> String {
    format!(r#"<Override PartName="/custom/book.xml" ContentType="{BOOK}"/>"#)
}

pub fn root() -> String {
    rels(&link("same", "officeDocument", "/custom/book.xml"))
}
pub fn book() -> String {
    format!(r#"<w:workbook xmlns:w="{MAIN}"/>"#)
}

pub fn open<'a>(
    data: &'a [u8],
    control: &'a ScanControl,
) -> Result<Workbook<'a, Cursor<&'a [u8]>>, Code> {
    Package::open(
        Cursor::new(data),
        Path::new("a.xlsx"),
        Role::Published,
        control,
    )
    .and_then(Package::workbook)
    .map_err(|err| err.code)
}

pub fn sheets(declarations: &str, edges: &str, extra: &[(&str, &str)]) -> Vec<u8> {
    let types = types(&main_type());
    let root = root();
    let xml = format!(
        r#"<workbook xmlns="{MAIN}" xmlns:r="{OFFICE}"><sheets>{declarations}</sheets></workbook>"#
    );
    let links = rels(edges);
    let mut parts = vec![
        ("[Content_Types].xml", types.as_str()),
        ("_rels/.rels", &root),
        ("custom/book.xml", &xml),
        ("custom/_rels/book.xml.rels", &links),
    ];
    parts.extend_from_slice(extra);
    zip(&parts)
}
