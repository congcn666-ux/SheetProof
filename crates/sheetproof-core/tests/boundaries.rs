use sheetproof_core::{
    engine::{Budget, Code, Diagnostic, Role, ScanControl},
    package::read_exact,
    spreadsheet::CellLocation,
};
use std::{
    io::{self, Read},
    time::Duration,
};

#[test]
fn io_details_never_escape() {
    let mut reader = io::repeat(0).take(0);
    let mut buf = [0; 1];
    let err = read_exact(&mut reader, Role::Source, &mut buf).unwrap_err();
    assert_eq!(
        err,
        Diagnostic {
            role: Role::Source,
            code: Code::ReadFailed
        }
    );
    let private = io::Error::other("C:/MARKER/input.xlsx");
    let diag = Diagnostic::read(Role::Published, private);
    assert_eq!(diag.to_string(), "Published: ReadFailed");
    assert!(!format!("{diag:?}").contains("MARKER"));
    assert!(std::error::Error::source(&diag).is_none());
}

#[test]
fn shared_cancel_and_deadline_are_distinct() {
    let control = ScanControl::default();
    let role = Role::Published;
    assert_eq!(control.check(role), Ok(()));
    let handle = control.cancellation();
    std::thread::spawn(move || handle.cancel()).join().unwrap();
    assert_eq!(control.check(role).unwrap_err().code, Code::Cancelled);
    let expired = ScanControl::new(Budget {
        timeout: Duration::ZERO,
        ..Budget::default()
    });
    assert_eq!(expired.check(role).unwrap_err().code, Code::Timeout);
    assert!(ScanControl::default().check(role).is_ok());
}

#[test]
fn coordinates_are_one_based_and_bounded() {
    let at = |row, col| CellLocation::new(Role::Source, 1, row, col);
    assert!(at(1, 1).is_some());
    assert!(at(1048576, 16384).is_some());
    assert!(at(0, 1).is_none());
    assert!(at(1, 16385).is_none());
    assert!(at(1048577, 1).is_none());
    assert!(CellLocation::new(Role::Source, 0, 1, 1).is_none());
}
