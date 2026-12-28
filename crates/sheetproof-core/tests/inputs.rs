#![cfg(windows)]
use sheetproof_core::{
    engine::{Budget, Code, Role, ScanControl},
    package::{InputPair, SelectedInput},
};
use std::{
    fs::{self, File},
    os::windows::fs::OpenOptionsExt,
    path::Path,
};

#[test]
fn selected_workbook_holds_only_a_read_lease_and_checks_both_roles() {
    let dir = tempfile::tempdir_in(".").unwrap();
    let a = dir.path().join("a.xlsx");
    let copy = dir.path().join("copy.xlsx");
    let b = dir.path().join("b.xlsx");
    let bytes = include_bytes!("../../../fixtures/synthetic/m0-02-source.xlsx");
    fs::write(&a, bytes).unwrap();
    fs::copy(&a, &copy).unwrap();
    fs::write(
        &b,
        include_bytes!("../../../fixtures/synthetic/m0-02-published.xlsx"),
    )
    .unwrap();
    let control = ScanControl::default();
    let first = SelectedInput::open(&a, Role::Source, &control).unwrap();
    assert!(first.sheet_count() > 0);
    assert!(File::options().write(true).open(&a).is_err());
    for (path, expected) in [
        (&a, Err(Code::SameFile)),
        (&copy, Err(Code::SameContent)),
        (&b, Ok(())),
    ] {
        let other = SelectedInput::open(path, Role::Published, &control).unwrap();
        assert_eq!(first.distinct_from(&other), expected);
        assert_eq!(other.distinct_from(&first), expected);
    }
    drop(first);
    File::options().read(true).share_mode(0).open(&a).unwrap();
    assert_eq!(fs::read(&a).unwrap(), bytes);
}

#[test]
fn selection_refuses_disguised_input_without_leaking_path_or_holding_handle() {
    let dir = tempfile::tempdir_in(".").unwrap();
    let path = dir.path().join("MARKER.xlsx");
    fs::write(&path, b"this is not a workbook").unwrap();
    let err = SelectedInput::open(&path, Role::Published, &ScanControl::default())
        .err()
        .unwrap();
    assert_eq!(
        (err.role, err.code),
        (Role::Published, Code::UnknownContainer)
    );
    assert!(!format!("{err:?}").contains("MARKER"));
    File::options().read(true).share_mode(0).open(path).unwrap();
}

#[test]
fn alias_hardlink_and_copy() {
    let dir = tempfile::tempdir_in(".").unwrap();
    let source = dir.path().join("source.xlsx");
    let link = dir.path().join("link.xlsx");
    let copy = dir.path().join("copy.xlsx");
    fs::write(&source, b"source").unwrap();
    fs::hard_link(&source, &link).unwrap();
    fs::copy(&source, &copy).unwrap();
    let control = ScanControl::default();
    for (path, code) in [
        (&source, Code::SameFile),
        (&dir.path().join("./SOURCE.xlsx"), Code::SameFile),
        (&link, Code::SameFile),
        (&copy, Code::SameContent),
    ] {
        let error = InputPair::open(&source, path, &control).err().unwrap();
        assert_eq!((error.role, error.code), (Role::Published, code));
        File::options()
            .read(true)
            .share_mode(0)
            .open(&source)
            .unwrap();
    }
}

#[test]
fn readonly_handles_released_after_use() {
    let dir = tempfile::tempdir_in(".").unwrap();
    let a = dir.path().join("source.xlsx");
    let b = dir.path().join("published.xlsx");
    fs::write(&a, b"original").unwrap();
    fs::write(&b, b"released").unwrap();
    let control = ScanControl::default();
    let inputs = InputPair::open(&a, &b, &control).unwrap();
    for path in [&a, &b] {
        assert!(File::options().write(true).open(path).is_err());
    }
    drop(inputs);
    for path in [&a, &b] {
        File::options().read(true).share_mode(0).open(path).unwrap();
    }
    assert_eq!(fs::read(&a).unwrap(), b"original");
    assert_eq!(fs::read(&b).unwrap(), b"released");
    let tiny = ScanControl::new(Budget {
        input_bytes: 7,
        ..Budget::default()
    });
    assert_eq!(
        InputPair::open(&a, &b, &tiny).err().unwrap().code,
        Code::InputTooLarge
    );
    control.cancellation().cancel();
    assert_eq!(
        InputPair::open(&a, &b, &control).err().unwrap().code,
        Code::Cancelled
    );
}

#[test]
fn reject_nonlocal_before_io() {
    for path in [
        r"\\invalid.invalid\share\MARKER",
        r"\\?\UNC\invalid.invalid\share\MARKER",
        r"\\.\pipe\MARKER",
        r"//invalid.invalid/share/MARKER",
    ] {
        let err = InputPair::open(
            Path::new(path),
            Path::new("unused"),
            &ScanControl::default(),
        )
        .err()
        .unwrap();
        assert_eq!(err.code, Code::NonLocal);
        assert!(!format!("{err:?}").contains("MARKER"));
    }
}

#[test]
#[ignore = "需要 Windows 临时目录 ACL 修改权限，显式运行 --include-ignored"]
fn no_directory_write_access_required() {
    use std::{io::Read, process::Command};
    let dir = tempfile::tempdir_in(".").unwrap();
    let a = dir.path().join("source.xlsx");
    let b = dir.path().join("published.xlsx");
    fs::write(&a, b"ABC").unwrap();
    fs::write(&b, b"DEF").unwrap();
    // 仅拒绝在新建的测试目录本身创建文件和子目录，不向子项继承。
    let result = Command::new("icacls.exe")
        .arg(dir.path())
        .args(["/deny", "*S-1-1-0:(WD,AD)"])
        .output()
        .unwrap();
    assert!(result.status.success());
    assert_eq!(
        File::create(dir.path().join("forbidden"))
            .unwrap_err()
            .kind(),
        std::io::ErrorKind::PermissionDenied
    );
    let mut pair = InputPair::open(&a, &b, &ScanControl::default()).unwrap();
    for (role, expected) in [(Role::Source, b"ABC"), (Role::Published, b"DEF")] {
        let mut data = [0; 3];
        pair.reader(role).read_exact(&mut data).unwrap();
        assert_eq!(&data, expected);
    }
    drop(pair);
    dir.close().unwrap();
}

#[test]
fn finish_requires_stable_inputs() {
    let dir = tempfile::tempdir_in(".").unwrap();
    let a = dir.path().join("a.xlsx");
    let b = dir.path().join("b.xlsx");
    fs::write(&a, b"before").unwrap();
    fs::write(&b, b"public").unwrap();
    let control = ScanControl::default();
    let inputs = InputPair::open(&a, &b, &control).unwrap();
    assert!(fs::rename(&a, dir.path().join("renamed")).is_err());
    assert!(fs::write(&b, b"mutate").is_err());
    assert_eq!(inputs.finish(42, &control), Ok(42));
    let inputs = InputPair::open(&a, &b, &control).unwrap();
    control.cancellation().cancel();
    assert_eq!(
        inputs.finish(42, &control).unwrap_err().code,
        Code::Cancelled
    );
}
