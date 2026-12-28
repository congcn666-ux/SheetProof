use crate::engine::Code;
use unicode_normalization::UnicodeNormalization;

/// 物理序号从 1 开始。名称为受限本地信息，禁止带入默认摘要。
pub struct PartInfo {
    pub(super) ordinal: usize,
    pub(super) name: String,
    pub(super) compressed: u64,
    pub(super) expanded: u64,
    pub(super) method: u16,
    pub(super) data_offset: u64,
}

impl PartInfo {
    pub fn is_directory(&self) -> bool {
        self.name.ends_with('/')
    }
    pub fn ordinal(&self) -> usize {
        self.ordinal
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn compressed_bytes(&self) -> u64 {
        self.compressed
    }
    pub fn expanded_bytes(&self) -> u64 {
        self.expanded
    }
    pub fn compression_method(&self) -> u16 {
        self.method
    }
    pub fn data_offset(&self) -> u64 {
        self.data_offset
    }
}

// 只构造碰撞检测键。保留原名用于精确读取，绝不把它作为文件系统路径。
pub(super) fn part_key(name: &str) -> Result<String, Code> {
    let name = name.strip_suffix('/').unwrap_or(name);
    let mut decoded = Vec::with_capacity(name.len());
    let mut bytes = name.bytes();
    while let Some(b) = bytes.next() {
        if b != b'%' {
            decoded.push(b);
            continue;
        }
        let mut digit = || {
            bytes
                .next()
                .and_then(|v| (v as char).to_digit(16))
                .ok_or(Code::InvalidPartName)
        };
        let escaped = (digit()? * 16 + digit()?) as u8;
        if matches!(escaped, b'/' | b'%' | b'\\') {
            return Err(Code::InvalidPartName);
        }
        decoded.push(escaped);
    }
    let decoded = std::str::from_utf8(&decoded).map_err(|_| Code::InvalidPartName)?;
    if decoded
        .chars()
        .any(|c| c.is_control() || matches!(c, '\\' | '?' | '#' | ':'))
        || decoded
            .split('/')
            .any(|part| part.is_empty() || part.ends_with(['.', ' ']))
    {
        return Err(Code::InvalidPartName);
    }
    Ok(decoded.nfc().collect::<String>().to_ascii_lowercase())
}
