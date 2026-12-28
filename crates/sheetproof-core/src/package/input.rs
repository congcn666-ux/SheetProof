//! Windows 首版仅接受普通本地路径。会话持有句柄，不导出路径、原始错误或内容标记。
use crate::engine::{Code, Diagnostic, Role, ScanControl};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Read, Seek},
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle},
    path::{Component, Path, PathBuf, Prefix},
};
use windows_sys::Win32::{
    Storage::FileSystem::{
        GetDriveTypeW, GetFileAttributesW, GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
        FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
        FILE_ATTRIBUTE_RECALL_ON_OPEN, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_NO_RECALL,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, INVALID_FILE_ATTRIBUTES,
    },
    System::WindowsProgramming::{DRIVE_CDROM, DRIVE_FIXED, DRIVE_RAMDISK, DRIVE_REMOVABLE},
};

fn attributes(flags: u32) -> Result<(), Code> {
    if flags == INVALID_FILE_ATTRIBUTES {
        return Err(Code::ReadFailed);
    }
    if flags
        & (FILE_ATTRIBUTE_OFFLINE
            | FILE_ATTRIBUTE_RECALL_ON_OPEN
            | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS)
        != 0
    {
        return Err(Code::NeedsDownload);
    }
    // 暂不跟随目录联接、符号链接及其他重解析点。
    if flags & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(Code::UnsupportedPath);
    }
    Ok(())
}

pub(crate) fn local_path(path: &Path) -> Result<PathBuf, Code> {
    if let Some(Component::Prefix(p)) = path.components().next() {
        if !matches!(p.kind(), Prefix::Disk(_)) {
            return Err(Code::NonLocal);
        }
    }
    let full = std::path::absolute(path).map_err(|_| Code::UnsupportedPath)?;
    let mut components = full.components();
    let Some(Component::Prefix(p)) = components.next() else {
        return Err(Code::NonLocal);
    };
    let Prefix::Disk(drive) = p.kind() else {
        return Err(Code::NonLocal);
    };
    let root = [drive as u16, b':' as u16, b'\\' as u16, 0];
    // SAFETY: root 为以 NUL 结尾的固定盘符根路径，调用期间有效。
    let kind = unsafe { GetDriveTypeW(root.as_ptr()) };
    if !matches!(
        kind,
        DRIVE_FIXED | DRIVE_REMOVABLE | DRIVE_CDROM | DRIVE_RAMDISK
    ) {
        return Err(Code::NonLocal);
    }
    let mut current = PathBuf::from(p.as_os_str());
    for component in components {
        if let Component::Normal(name) = component {
            if name.encode_wide().any(|u| u == 0 || u == b':' as u16) {
                return Err(Code::UnsupportedPath);
            }
        } else if component != Component::RootDir {
            return Err(Code::UnsupportedPath);
        }
        current.push(component);
        let path: Vec<_> = current.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: path 是调用期间保持有效的 NUL 结尾 UTF-16 缓冲区。
        attributes(unsafe { GetFileAttributesW(path.as_ptr()) })?;
    }
    Ok(full)
}

#[derive(PartialEq, Eq)]
struct Identity {
    volume: u32,
    index: u64,
}

fn identity(file: &File) -> Result<Identity, Code> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: file 保持句柄打开，info 是独占、对齐且可写的输出结构。
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(Code::ReadFailed);
    }
    attributes(info.dwFileAttributes)?;
    Ok(Identity {
        volume: info.dwVolumeSerialNumber,
        index: (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
    })
}

struct Input {
    file: File,
    path: PathBuf,
    length: u64,
    modified: std::time::SystemTime,
    id: Identity,
    mark: [u8; 32],
}

impl Input {
    fn open(path: &Path, role: Role, control: &ScanControl) -> Result<Self, Diagnostic> {
        control.check(role)?;
        let fail = |code| Diagnostic { role, code };
        let read = |e| Diagnostic::read(role, e);
        let path = local_path(path).map_err(fail)?;
        let mut file = File::options()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_NO_RECALL | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&path)
            .map_err(read)?;
        let id = identity(&file).map_err(fail)?;
        let metadata = file.metadata().map_err(read)?;
        if !metadata.is_file() {
            return Err(fail(Code::UnsupportedPath));
        }
        let length = metadata.len();
        if length > control.budget().input_bytes {
            return Err(fail(Code::InputTooLarge));
        }
        let mut hash = Sha256::new();
        let mut buf = [0; 64 * 1024];
        let mut remaining = length;
        while remaining > 0 {
            control.check(role)?;
            let n = remaining.min(buf.len() as u64) as usize;
            super::read_exact(&mut file, role, &mut buf[..n])?;
            hash.update(&buf[..n]);
            remaining -= n as u64;
        }
        file.rewind().map_err(read)?;
        control.check(role)?;
        Ok(Self {
            file,
            path,
            length,
            modified: metadata.modified().map_err(read)?,
            id,
            mark: hash.finalize().into(),
        })
    }
}

impl Input {
    fn distinct_from(&self, other: &Self) -> Result<(), Code> {
        if self.id == other.id {
            Err(Code::SameFile)
        } else if self.mark == other.mark {
            Err(Code::SameContent)
        } else {
            Ok(())
        }
    }

    fn validate(&self, role: Role, control: &ScanControl) -> Result<(), Diagnostic> {
        self.reopen(role, control).map(drop)
    }

    fn reopen(&self, role: Role, control: &ScanControl) -> Result<Self, Diagnostic> {
        control.check(role)?;
        let changed = Diagnostic {
            role,
            code: Code::InputChanged,
        };
        let info = self.file.metadata().map_err(|_| changed)?;
        if identity(&self.file).map_err(|_| changed)? != self.id
            || info.len() != self.length
            || info.modified().map_err(|_| changed)? != self.modified
        {
            return Err(changed);
        }
        // 重新从原路径打开并读取，相同字节的替换也必须因身份变化而失效。
        let fresh = Self::open(&self.path, role, control).map_err(|e| match e.code {
            Code::Cancelled | Code::Timeout => e,
            _ => changed,
        })?;
        if fresh.id != self.id
            || fresh.length != self.length
            || fresh.modified != self.modified
            || fresh.mark != self.mark
        {
            return Err(changed);
        }
        Ok(fresh)
    }
}

/// 桌面选取后持有的单份工作簿。只验证包结构和表清单，尚未核验内容。
/// 不向适配器导出路径、指纹或文件句柄。角色由当前窗口的绑定决定。
pub struct SelectedInput {
    input: Input,
    sheet_count: usize,
}

impl SelectedInput {
    pub(crate) fn path(&self) -> &Path {
        &self.input.path
    }

    pub(crate) fn source_mark(&self) -> [u8; 32] {
        self.input.mark
    }

    pub fn open(path: &Path, role: Role, control: &ScanControl) -> Result<Self, Diagnostic> {
        let mut input = Input::open(path, role, control)?;
        let sheet_count = {
            let mut book =
                super::Package::open(&mut input.file, &input.path, role, control)?.workbook()?;
            let catalog = book.catalog()?;
            book.sheet_map(&catalog)?.sheets.len()
        };
        input.validate(role, control)?;
        Ok(Self { input, sheet_count })
    }

    pub fn sheet_count(&self) -> usize {
        self.sheet_count
    }

    pub fn distinct_from(&self, other: &Self) -> Result<(), Code> {
        self.input.distinct_from(&other.input)
    }

    /// 每次探测使用独立游标，开始和交付前均对照选取时的身份与内容。
    pub fn with_workbook<T>(
        &self,
        role: Role,
        control: &ScanControl,
        read: impl FnOnce(&mut super::Workbook<'_, &mut File>, &super::Catalog) -> Result<T, Diagnostic>,
    ) -> Result<T, Diagnostic> {
        let mut current = self.input.reopen(role, control)?;
        let result = {
            let mut book = super::Package::open(&mut current.file, &current.path, role, control)?
                .workbook()?;
            let catalog = book.catalog()?;
            read(&mut book, &catalog)?
        };
        self.input.validate(role, control)?;
        Ok(result)
    }
}

pub struct InputPair {
    source: Input,
    published: Input,
}

pub(crate) fn read_policy(path: &Path, limit: usize) -> Result<Vec<u8>, Code> {
    let control = ScanControl::new(crate::engine::Budget {
        input_bytes: limit as u64,
        ..Default::default()
    });
    let mut input = Input::open(path, Role::Source, &control).map_err(|e| e.code)?;
    let mut bytes = vec![0; input.length as usize];
    input
        .file
        .read_exact(&mut bytes)
        .map_err(|_| Code::ReadFailed)?;
    input.validate(Role::Source, &control).map_err(|e| e.code)?;
    Ok(bytes)
}

impl InputPair {
    pub(crate) fn from_selected(
        source: &SelectedInput,
        published: &SelectedInput,
        control: &ScanControl,
    ) -> Result<Self, Diagnostic> {
        source.distinct_from(published).map_err(|code| Diagnostic {
            role: Role::Published,
            code,
        })?;
        Ok(Self {
            source: source.input.reopen(Role::Source, control)?,
            published: published.input.reopen(Role::Published, control)?,
        })
    }

    pub fn open(
        source: &Path,
        published: &Path,
        control: &ScanControl,
    ) -> Result<Self, Diagnostic> {
        let source = Input::open(source, Role::Source, control)?;
        let published = Input::open(published, Role::Published, control)?;
        source
            .distinct_from(&published)
            .map_err(|code| Diagnostic {
                role: Role::Published,
                code,
            })?;
        Ok(Self { source, published })
    }

    /// 消耗会话和临时结果。任一输入已变更、无法复核或任务取消时丢弃结果。
    pub fn finish<T>(self, tentative: T, control: &ScanControl) -> Result<T, Diagnostic> {
        self.source.validate(Role::Source, control)?;
        self.published.validate(Role::Published, control)?;
        control.check(Role::Published)?;
        Ok(tentative)
    }

    // 仅测试中模拟共享限制未生效的文件系统，验证最后的身份复核独立有效。
    #[cfg(test)]
    pub(crate) fn allow_test_replacement(&mut self) {
        self.published.file = File::open(&self.published.path).unwrap();
    }

    pub(crate) fn readers(&mut self) -> (impl Read + Seek + '_, impl Read + Seek + '_) {
        (&mut self.source.file, &mut self.published.file)
    }
    /// 只借出读取和定位能力，不转交句柄所有权。
    pub fn reader(&mut self, role: Role) -> impl Read + Seek + '_ {
        match role {
            Role::Source => &mut self.source.file,
            Role::Published => &mut self.published.file,
        }
    }
}

#[test]
fn reject_offline_flags_before_read() {
    assert_eq!(attributes(0), Ok(()));
    for flag in [
        FILE_ATTRIBUTE_OFFLINE,
        FILE_ATTRIBUTE_RECALL_ON_OPEN,
        FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
    ] {
        assert_eq!(
            attributes(flag | FILE_ATTRIBUTE_REPARSE_POINT),
            Err(Code::NeedsDownload)
        );
    }
    assert_eq!(
        attributes(FILE_ATTRIBUTE_REPARSE_POINT),
        Err(Code::UnsupportedPath)
    );
}

#[cfg(test)]
mod stability {
    use super::*;
    use std::fs;

    #[test]
    fn replacement_and_same_length_edit_invalidate_results() {
        let dir = tempfile::tempdir_in(".").unwrap();
        let a = dir.path().join("a.xlsx");
        let b = dir.path().join("b.xlsx");
        fs::write(&a, b"first").unwrap();
        fs::write(&b, b"other").unwrap();
        let control = ScanControl::default();
        // 仅在测试中换成允许写入和重命名的句柄，模拟共享限制未生效的环境。
        let mut pair = InputPair::open(&a, &b, &control).unwrap();
        pair.source.file = File::open(&a).unwrap();
        fs::rename(&a, dir.path().join("old")).unwrap();
        fs::write(&a, b"first").unwrap();
        assert_eq!(
            pair.finish(42, &control),
            Err(Diagnostic {
                role: Role::Source,
                code: Code::InputChanged
            })
        );

        let mut pair = InputPair::open(&a, &b, &control).unwrap();
        pair.published.file = File::open(&b).unwrap();
        let mut writer = File::options().write(true).open(&b).unwrap();
        use std::io::Write;
        writer.write_all(b"alter").unwrap();
        writer.set_modified(pair.published.modified).unwrap();
        drop(writer);
        assert_eq!(
            pair.published.modified,
            fs::metadata(&b).unwrap().modified().unwrap()
        );
        assert_eq!(
            pair.finish(42, &control),
            Err(Diagnostic {
                role: Role::Published,
                code: Code::InputChanged
            })
        );
    }
}
