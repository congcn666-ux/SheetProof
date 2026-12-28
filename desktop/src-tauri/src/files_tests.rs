use super::*;
use std::fs::{self, File};

const SOURCE: &[u8] = include_bytes!("../../../fixtures/synthetic/m0-02-source.xlsx");
const PUBLISHED: &[u8] = include_bytes!("../../../fixtures/synthetic/m0-02-published.xlsx");

fn grant(path: &Path, data: &[u8], side: Side) -> Grant {
    fs::write(path, data).unwrap();
    Grant::open(path, side).unwrap()
}

#[test]
fn grants_are_window_role_and_session_bound() {
    let dir = tempfile::tempdir_in(".").unwrap();
    let path = dir.path().join("source.xlsx");
    let mut files = Files::default();
    let initial = files.view();
    let a = grant(&path, SOURCE, Side::Source);
    files.replace(Side::Source, a).unwrap();
    let one = files.view();
    assert!(files.check("main", &initial.keys()).is_err());
    assert!(files.check("other", &one.keys()).is_err());
    assert!(Files::default().check("main", &one.keys()).is_err());
    let mut wrong = one.keys();
    std::mem::swap(&mut wrong.source, &mut wrong.published);
    assert!(files.check("main", &wrong).is_err());
    files.check("main", &one.keys()).unwrap();
    let json = serde_json::to_string(&one).unwrap();
    assert!(json.contains("source.xlsx"));
    assert!(!json.contains(dir.path().file_name().unwrap().to_str().unwrap()));
    files.swap();
    assert!(files.check("main", &one.keys()).is_err());
    let swapped = files.view();
    assert!(swapped.source.is_none());
    assert_ne!(one.source.unwrap().token, swapped.published.unwrap().token);
    assert!(File::options().write(true).open(&path).is_err());
    files.clear(Side::Published);
    File::options().write(true).open(&path).unwrap();
    assert!(files.check("main", &initial.keys()).is_err());
}

#[test]
fn replacement_releases_old_grant_and_rejects_duplicates_atomically() {
    let dir = tempfile::tempdir_in(".").unwrap();
    let path = dir.path().join("a.xlsx");
    let copy = dir.path().join("b.xlsx");
    let other = dir.path().join("c.xlsx");
    let mut files = Files::default();
    files
        .replace(Side::Published, grant(&path, SOURCE, Side::Published))
        .unwrap();
    let before = files.view();
    let same = Grant::open(&path, Side::Source).unwrap();
    assert_eq!(files.replace(Side::Source, same), Err(Code::SameFile));
    assert_eq!(
        files.replace(Side::Source, grant(&copy, SOURCE, Side::Source)),
        Err(Code::SameContent)
    );
    files.check("main", &before.keys()).unwrap();
    File::options().write(true).open(&copy).unwrap();
    files
        .replace(Side::Published, grant(&other, PUBLISHED, Side::Published))
        .unwrap();
    assert!(files.check("main", &before.keys()).is_err());
    File::options().write(true).open(&path).unwrap();
    files
        .replace(Side::Source, Grant::open(&path, Side::Source).unwrap())
        .unwrap();
    let both = files.view();
    files.swap();
    let swapped = files.view();
    assert_eq!(swapped.source.unwrap().name, "c.xlsx");
    assert_eq!(swapped.published.unwrap().name, "a.xlsx");
    assert!(files.check("main", &both.keys()).is_err());
}

#[test]
fn drop_is_single_use_short_lived_and_reset_on_change() {
    let mut files = Files::default();
    let path = PathBuf::from("synthetic.xlsx");
    let id = files.offer(path.clone());
    assert!(files.take("invalid").is_err());
    assert_eq!(files.take(&id).unwrap(), path);
    assert!(files.take(&id).is_err());
    let expired = files.offer(path.clone());
    files.pending.as_mut().unwrap().at -= Duration::from_secs(30);
    assert!(files.take(&expired).is_err());
    let old = files.offer(path);
    files.clear(Side::Source);
    assert!(files.take(&old).is_err());
    assert!(serde_json::from_str::<Change>(
        r#"{"action":"pick","side":"source","path":"unexpected"}"#
    )
    .is_err());
}
