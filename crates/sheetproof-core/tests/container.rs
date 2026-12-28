use sheetproof_core::{
    engine::{Code, Role, ScanControl},
    package::check_container,
};
use std::{
    io::{Cursor, Write},
    path::Path,
};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

fn check(data: &[u8], name: &str) -> Result<(), Code> {
    let mut reader = Cursor::new(data);
    let result = check_container(
        &mut reader,
        Path::new(name),
        Role::Published,
        &ScanControl::default(),
    );
    if let Err(error) = result {
        assert_eq!(error.role, Role::Published);
        return Err(error.code);
    }
    assert_eq!(reader.position(), 0);
    Ok(())
}

const CLEAN: &[u8] = include_bytes!("../../../fixtures/synthetic/m0-02-published.xlsx");

#[test]
fn extension_signature_and_structure() {
    assert_eq!(check(CLEAN, "a.XLSX"), Ok(()));
    assert_eq!(check(CLEAN, "a.xlsm"), Err(Code::UnsupportedExtension));
    assert_eq!(check(b"text", "a.xlsx"), Err(Code::UnknownContainer));
    assert_eq!(
        check(b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1", "a.xlsx"),
        Err(Code::CompoundDocument)
    );
    assert_eq!(check(b"PK\x03\x04fake", "a.xlsx"), Err(Code::InvalidZip));
    assert_eq!(
        check(&CLEAN[..CLEAN.len() - 1], "a.xlsx"),
        Err(Code::InvalidZip)
    );
}

#[test]
fn sheet_protection_is_not_file_encryption() {
    let mut zip = ZipWriter::new(Cursor::new(vec![]));
    zip.start_file(
        "xl/worksheets/sheet1.xml",
        SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
    )
    .unwrap();
    zip.write_all(br#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData/><sheetProtection sheet="1"/></worksheet>"#).unwrap();
    let data = zip.finish().unwrap().into_inner();
    assert_eq!(check(&data, "a.xlsx"), Ok(()));
}

#[test]
fn inspect_both_headers_for_every_entry() {
    let pos = CLEAN.windows(4).rposition(|s| s == b"PK\x01\x02").unwrap();
    let local = u32::from_le_bytes(CLEAN[pos + 42..pos + 46].try_into().unwrap()) as usize;
    for offset in [pos + 8, local + 6] {
        let mut data = CLEAN.to_vec();
        data[offset] |= 1;
        assert_eq!(check(&data, "a.xlsx"), Err(Code::EncryptedEntry));
        let mut data = CLEAN.to_vec();
        data[offset + 2] = 12;
        assert_eq!(check(&data, "a.xlsx"), Err(Code::UnsupportedCompression));
    }
}

use sheetproof_core::{engine::Budget, package::inventory};

fn names(entries: &[&str]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(vec![]));
    for name in entries {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(b"123").unwrap();
    }
    zip.finish().unwrap().into_inner()
}

#[test]
fn path_conflicts_and_unsafe_names() {
    for bytes in [
        include_bytes!("../../../fixtures/synthetic/m0-06-dup-entry.xlsx").to_vec(),
        names(&["xl/A.xml", "XL/a.xml"]),
        names(&["xl/test.xml", "xl/%74est.xml"]),
        names(&["xl/caf\u{e9}.xml", "xl/cafe\u{301}.xml"]),
    ] {
        assert_eq!(check(&bytes, "a.xlsx"), Err(Code::DuplicatePart));
    }
    for name in [
        "../a",
        "xl//a",
        "/a",
        "xl\\a",
        "xl/%2f",
        "xl/%2e%2e/a",
        "a?b",
        "C:/a",
        "a%",
        "a#b",
        "a%00",
    ] {
        assert_eq!(
            check(&names(&[name]), "a.xlsx"),
            Err(Code::InvalidPartName),
            "{name}"
        );
    }
    let mut mismatch = names(&["abc.xml"]);
    mismatch[30] = b'd';
    assert_eq!(check(&mismatch, "a.xlsx"), Err(Code::InvalidZip));
}

#[test]
fn bounded_inventory() {
    let bytes = include_bytes!("../../../fixtures/synthetic/m0-06-renamed-parts.xlsx");
    let list = |entries, input_bytes| {
        inventory(
            &mut Cursor::new(bytes),
            Path::new("a.xlsx"),
            Role::Published,
            &ScanControl::new(Budget {
                entries,
                input_bytes,
                ..Budget::default()
            }),
        )
    };
    let length = bytes.len() as u64;
    let parts = list(15, length).unwrap();
    assert_eq!(parts.len(), 15);
    assert!(parts
        .iter()
        .enumerate()
        .all(|(i, p)| p.ordinal() == i + 1 && p.compressed_bytes() > 0 && p.expanded_bytes() > 0));
    assert!(parts
        .iter()
        .any(|p| p.name() == "xl/pivotCache/zz_records_a.xml"));
    assert_eq!(list(14, length).err().unwrap().code, Code::TooManyEntries);
    assert_eq!(
        list(15, length - 1).err().unwrap().code,
        Code::InputTooLarge
    );
}

#[test]
fn explicit_directory_and_ambiguous_extra() {
    let mut zip = ZipWriter::new(Cursor::new(vec![]));
    zip.add_directory("xl/", SimpleFileOptions::default())
        .unwrap();
    zip.start_file("xl/a.xml", SimpleFileOptions::default())
        .unwrap();
    let data = zip.finish().unwrap().into_inner();
    let parts = inventory(
        &mut Cursor::new(data),
        Path::new("a.xlsx"),
        Role::Source,
        &ScanControl::default(),
    )
    .unwrap();
    assert!(parts[0].is_directory());
    assert!(!parts[1].is_directory());
    assert_eq!(
        check(&names(&["xl/"]), "a.xlsx"),
        Err(Code::InvalidPartName)
    );
    // Excel 首项本地扩展区含填充字段，在内存副本中替换其标记。
    let mut modified = CLEAN.to_vec();
    let extra = 30 + usize::from(u16::from_le_bytes([modified[26], modified[27]]));
    assert!(u16::from_le_bytes([modified[28], modified[29]]) >= 4);
    modified[extra..extra + 2].copy_from_slice(&0x7075u16.to_le_bytes());
    assert_eq!(check(&modified, "a.xlsx"), Err(Code::UnsupportedZip));
}
