//! ZIP32 容器预检。成功只说明容器可继续盘点，不代表包是合法工作簿。
use super::part::{part_key, PartInfo};
use crate::engine::{Code, Diagnostic, Role, ScanControl};
use std::collections::HashSet;
use std::{
    io::{Read, Seek, SeekFrom},
    path::Path,
};

fn word(data: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([data[i], data[i + 1]])
}
fn dword(data: &[u8], i: usize) -> u64 {
    u64::from(word(data, i)) | (u64::from(word(data, i + 2)) << 16)
}

fn method(flags: u16, compression: u16) -> Result<(), Code> {
    if flags & (1 | 0x40 | 0x2000) != 0 || compression == 99 {
        return Err(Code::EncryptedEntry);
    }
    if !matches!(compression, 0 | 8) {
        return Err(Code::UnsupportedCompression);
    }
    // 仅接受 DEFLATE 选项、数据描述符、UTF-8 文件名标志。
    if flags & !0x080e != 0 {
        return Err(Code::UnsupportedZip);
    }
    Ok(())
}

fn read_at(reader: &mut (impl Read + Seek), pos: u64, out: &mut [u8]) -> Result<(), Code> {
    reader
        .seek(SeekFrom::Start(pos))
        .map_err(|_| Code::ReadFailed)?;
    reader.read_exact(out).map_err(|e| match e.kind() {
        std::io::ErrorKind::UnexpectedEof => Code::InvalidZip,
        _ => Code::ReadFailed,
    })
}

// 可变扩展区必须由完整的标记和负载组成。拒绝可能改变大小或名称解释的扩展。
fn check_extra(reader: &mut (impl Read + Seek), pos: u64, len: u16) -> Result<(), Code> {
    if len == 0 {
        return Ok(());
    }
    let mut extra = vec![0; usize::from(len)];
    read_at(reader, pos, &mut extra)?;
    let mut fields = extra.as_slice();
    while !fields.is_empty() {
        if fields.len() < 4 {
            return Err(Code::InvalidZip);
        }
        match word(fields, 0) {
            0x0001 | 0x7075 => return Err(Code::UnsupportedZip),
            0x9901 => return Err(Code::EncryptedEntry),
            _ => {}
        }
        fields = fields
            .get(4 + usize::from(word(fields, 2))..)
            .ok_or(Code::InvalidZip)?;
    }
    Ok(())
}

pub fn check_container(
    reader: &mut (impl Read + Seek),
    path: &Path,
    role: Role,
    control: &ScanControl,
) -> Result<(), Diagnostic> {
    inventory(reader, path, role, control).map(drop)
}

pub fn inventory(
    reader: &mut (impl Read + Seek),
    path: &Path,
    role: Role,
    control: &ScanControl,
) -> Result<Vec<PartInfo>, Diagnostic> {
    check(reader, path, role, control).map_err(|code| Diagnostic { role, code })
}

fn check(
    reader: &mut (impl Read + Seek),
    path: &Path,
    role: Role,
    control: &ScanControl,
) -> Result<Vec<PartInfo>, Code> {
    let checkpoint = || control.check(role).map_err(|d| d.code);
    checkpoint()?;
    if !path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("xlsx"))
    {
        return Err(Code::UnsupportedExtension);
    }
    let size = reader
        .seek(SeekFrom::End(0))
        .map_err(|_| Code::ReadFailed)?;
    if size > control.budget().input_bytes {
        return Err(Code::InputTooLarge);
    }
    let mut sig = [0; 8];
    read_at(reader, 0, &mut sig[..size.min(8) as usize])?;
    if sig == *b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1" {
        return Err(Code::CompoundDocument);
    }
    if &sig[..4] != b"PK\x03\x04" {
        return Err(Code::UnknownContainer);
    }
    if size < 22 {
        return Err(Code::InvalidZip);
    }

    // EOCD 固定头加最长 16 位注释。拒绝有多种尾部解释的文件。
    let start = size.saturating_sub(22 + 65535);
    let mut tail = vec![0; (size - start) as usize];
    read_at(reader, start, &mut tail)?;
    let mut matches = tail.windows(22).enumerate().filter(|(i, h)| {
        &h[..4] == b"PK\x05\x06" && i + 22 + usize::from(word(h, 20)) == tail.len()
    });
    let (at, end) = matches.next().ok_or(Code::InvalidZip)?;
    if matches.next().is_some() {
        return Err(Code::InvalidZip);
    }
    let count = word(end, 10);
    let dir = dword(end, 16);
    let limit = start + at as u64;
    if end[4..8] != [0; 4] || word(end, 8) != count || count == u16::MAX || dir == u32::MAX as u64 {
        return Err(Code::UnsupportedZip);
    }
    if count == 0 || dir + dword(end, 12) != limit {
        return Err(Code::InvalidZip);
    }
    if usize::from(count) > control.budget().entries {
        return Err(Code::TooManyEntries);
    }

    let mut pos = dir;
    let mut parts = Vec::new();
    let mut keys = HashSet::new();
    let mut spans = Vec::new();
    let mut remaining = control.budget().index_bytes;
    for ordinal in 1..=count {
        checkpoint()?;
        if pos + 46 > limit {
            return Err(Code::InvalidZip);
        }
        let mut h = [0; 46];
        read_at(reader, pos, &mut h)?;
        if &h[..4] != b"PK\x01\x02" {
            return Err(Code::InvalidZip);
        }
        if word(&h, 34) != 0
            || [20, 24, 42]
                .iter()
                .any(|&i| dword(&h, i) == u32::MAX as u64)
        {
            return Err(Code::UnsupportedZip);
        }
        method(word(&h, 8), word(&h, 10))?;
        let offset = dword(&h, 42);
        if offset + 30 > dir {
            return Err(Code::InvalidZip);
        }
        let mut local = [0; 30];
        read_at(reader, offset, &mut local)?;
        if &local[..4] != b"PK\x03\x04" {
            return Err(Code::InvalidZip);
        }
        method(word(&local, 6), word(&local, 8))?;
        if h[8..12] != local[6..10] || word(&h, 28) != word(&local, 26) {
            return Err(Code::InvalidZip);
        }
        let data = offset + 30 + u64::from(word(&local, 26)) + u64::from(word(&local, 28));
        if data + dword(&h, 20) > dir || (word(&h, 8) & 8 == 0 && h[16..28] != local[14..26]) {
            return Err(Code::InvalidZip);
        }
        let len = usize::from(word(&h, 28));
        if len == 0 || pos + 46 + len as u64 > limit {
            return Err(Code::InvalidZip);
        }
        // 同时限制原名、匹配键及条目元数据，分配前扣减。
        remaining = remaining
            .checked_sub(4 * len + 256)
            .ok_or(Code::IndexBudget)?;
        check_extra(reader, pos + 46 + len as u64, word(&h, 30))?;
        check_extra(reader, offset + 30 + len as u64, word(&local, 28))?;
        let mut raw = vec![0; len];
        let mut local_name = vec![0; len];
        read_at(reader, pos + 46, &mut raw)?;
        read_at(reader, offset + 30, &mut local_name)?;
        if raw != local_name {
            return Err(Code::InvalidZip);
        }
        if word(&h, 8) & 0x800 == 0 && !raw.is_ascii() {
            return Err(Code::UnsupportedZip);
        }
        let name = String::from_utf8(raw).map_err(|_| Code::InvalidPartName)?;
        if name.ends_with('/') && dword(&h, 24) != 0 {
            return Err(Code::InvalidPartName);
        }
        if !keys.insert(part_key(&name)?) {
            return Err(Code::DuplicatePart);
        }
        let compressed = dword(&h, 20);
        spans.push((offset, data + compressed));
        parts.push(PartInfo {
            ordinal: usize::from(ordinal),
            name,
            compressed,
            expanded: dword(&h, 24),
            method: word(&h, 10),
            data_offset: data,
        });
        pos += 46 + u64::from(word(&h, 28)) + u64::from(word(&h, 30)) + u64::from(word(&h, 32));
    }
    if pos != limit {
        return Err(Code::InvalidZip);
    }
    spans.sort_unstable();
    if spans.windows(2).any(|s| s[0].1 > s[1].0) {
        return Err(Code::InvalidZip);
    }
    reader.rewind().map_err(|_| Code::ReadFailed)?;
    checkpoint()?;
    Ok(parts)
}
