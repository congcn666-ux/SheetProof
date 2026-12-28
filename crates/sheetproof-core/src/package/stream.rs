//! 预检后按已绑定的物理序号读取。回调的返回值在校验 EOF 前不得交付。
use super::{inventory, PartInfo};
use crate::engine::{Code, Diagnostic, Role, ScanControl};
use std::{
    io::{self, Read, Seek},
    path::Path,
};
use zip::ZipArchive;

pub struct Package<'a, R> {
    zip: ZipArchive<R>,
    parts: Vec<PartInfo>,
    role: Role,
    control: &'a ScanControl,
    remaining: u64,
}

impl<'a, R: Read + Seek> Package<'a, R> {
    pub fn open(
        mut reader: R,
        path: &Path,
        role: Role,
        control: &'a ScanControl,
    ) -> Result<Self, Diagnostic> {
        let parts = inventory(&mut reader, path, role, control)?;
        let err = |code| Diagnostic { role, code };
        let mut left = control.budget().expanded_bytes;
        for part in &parts {
            if part.expanded_bytes() > control.budget().part_bytes {
                return Err(err(Code::PartLimit));
            }
            left = left
                .checked_sub(part.expanded_bytes())
                .ok_or(err(Code::ExpandedLimit))?;
        }
        let mut zip = ZipArchive::new(reader).map_err(|_| err(Code::InvalidZip))?;
        if zip.len() != parts.len() {
            return Err(err(Code::InvalidZip));
        }
        for part in &parts {
            control.check(role)?;
            let file = zip
                .by_index_raw(part.ordinal() - 1)
                .map_err(|_| err(Code::InvalidZip))?;
            if file.name_raw() != part.name().as_bytes()
                || file.name() != part.name()
                || file.size() != part.expanded_bytes()
                || file.compressed_size() != part.compressed_bytes()
                || file.data_start() != part.data_offset()
            {
                return Err(err(Code::InvalidZip));
            }
        }
        Ok(Self {
            zip,
            parts,
            role,
            control,
            remaining: control.budget().work_bytes,
        })
    }

    pub fn role(&self) -> Role {
        self.role
    }
    pub fn control(&self) -> &'a ScanControl {
        self.control
    }

    pub fn xml(
        &mut self,
        ordinal: usize,
        emit: impl FnMut(super::xml::Node<'_>) -> Result<(), Code>,
    ) -> Result<(), Diagnostic> {
        let role = self.role;
        let control = self.control;
        self.consume(ordinal, |r| super::xml::walk(r, role, control, emit))
    }

    pub fn parts(&self) -> &[PartInfo] {
        &self.parts
    }

    pub fn drain(&mut self, ordinal: usize) -> Result<(), Diagnostic> {
        self.consume(ordinal, |reader| {
            io::copy(reader, &mut io::sink())
                .map(|_| ())
                .map_err(|_| Code::ReadFailed)
        })
    }

    pub fn consume<T>(
        &mut self,
        ordinal: usize,
        visit: impl FnOnce(&mut dyn Read) -> Result<T, Code>,
    ) -> Result<T, Diagnostic> {
        let role = self.role;
        self.control.check(role)?;
        let err = |code| Diagnostic { role, code };
        let idx = ordinal.checked_sub(1).ok_or(err(Code::InvalidZip))?;
        let part = self.parts.get(idx).ok_or(err(Code::InvalidZip))?;
        if part.expanded_bytes() > self.remaining {
            return Err(err(Code::WorkLimit));
        }
        let file = self.zip.by_index(idx).map_err(|_| err(Code::InvalidZip))?;
        let mut stream = Meter {
            file,
            role,
            control: self.control,
            remaining: &mut self.remaining,
            expected: part.expanded_bytes(),
            failed: None,
        };
        let tentative = visit(&mut stream);
        if let Some(code) = stream.failed {
            return Err(err(code));
        }
        self.control.check(role)?;
        let value = tentative.map_err(err)?;
        // 读到真正 EOF，让底层验证 CRC，防止消费者只读前缀就声称完成。
        match stream.read_chunk(&mut [0]).map_err(err)? {
            0 => Ok(value),
            _ => Err(err(Code::UnreadTail)),
        }
    }
}

struct Meter<'a, R> {
    file: R,
    role: Role,
    control: &'a ScanControl,
    remaining: &'a mut u64,
    expected: u64,
    failed: Option<Code>,
}

impl<R: Read> Meter<'_, R> {
    fn read_chunk(&mut self, buf: &mut [u8]) -> Result<usize, Code> {
        self.control.check(self.role).map_err(|d| d.code)?;
        if buf.is_empty() {
            return Ok(0);
        }
        let limit = buf.len().min(32 * 1024).min(self.expected.max(1) as usize);
        let n = self
            .file
            .read(&mut buf[..limit])
            .map_err(|_| Code::InvalidZip)?;
        if n == 0 && self.expected != 0 {
            return Err(Code::InvalidZip);
        }
        self.expected = self
            .expected
            .checked_sub(n as u64)
            .ok_or(Code::InvalidZip)?;
        *self.remaining = self
            .remaining
            .checked_sub(n as u64)
            .ok_or(Code::WorkLimit)?;
        self.control.record_read(n);
        Ok(n)
    }
}

impl<R: Read> Read for Meter<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.failed.is_some() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        self.read_chunk(buf).map_err(|code| {
            self.failed = Some(code);
            io::ErrorKind::InvalidData.into()
        })
    }
}
