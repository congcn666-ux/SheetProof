#![cfg(windows)]
use serde_json::Value;
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Output},
};
use zip::{write::SimpleFileOptions, ZipArchive, ZipWriter};
fn fixture(name: &str) -> PathBuf {
    Path::new("../../fixtures").join(name)
}
fn policy() -> PathBuf {
    fixture("policies/t01.json")
}
fn exact() -> PathBuf {
    fixture("synthetic/m3-05-exact.xlsx")
}
fn check(published: &Path, policy: &Path) -> Command {
    check_pair(&fixture("synthetic/m0-02-source.xlsx"), published, policy)
}
fn check_pair(source: &Path, published: &Path, policy: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_sheetproof"));
    cmd.arg("check")
        .arg("--source")
        .arg(source)
        .arg("--published")
        .arg(published)
        .arg("--policy")
        .arg(policy);
    cmd
}
fn report(out: &Output, expected: i32) -> Value {
    for bytes in [&out.stdout, &out.stderr] {
        let text = String::from_utf8_lossy(bytes);
        for marker in [
            "MARKER",
            "fixtures",
            "学号",
            "S001",
            ".xlsx",
            "sheet1.xml",
            "公示",
        ] {
            assert!(!text.contains(marker));
        }
    }
    assert_eq!(
        out.status.code(),
        Some(expected),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(doc["exit_code"], expected);
    doc
}
// 在独立合成样本上分别加入图片、人数差异和无效金额。
fn variant(path: &Path, image: bool, diff: bool, gap: bool) {
    let mut archive = ZipArchive::new(File::open(exact()).unwrap()).unwrap();
    let mut out = ZipWriter::new(File::create(path).unwrap());
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).unwrap();
        out.start_file(entry.name(), SimpleFileOptions::default())
            .unwrap();
        let mut xml = String::new();
        entry.read_to_string(&mut xml).unwrap();
        if entry.name() == "xl/worksheets/sheet1.xml" {
            if diff {
                xml = xml.replace(r#"<c r="B2"><v>2"#, r#"<c r="B2"><v>3"#);
            }
            if gap {
                xml = xml.replace("<v>100.3</v>", "<v>100.321</v>");
            }
        }
        if image && entry.name() == "[Content_Types].xml" {
            xml = xml.replace(
                "</Types>",
                r#"<Default Extension="png" ContentType="image/png"/></Types>"#,
            );
        }
        out.write_all(xml.as_bytes()).unwrap();
    }
    if image {
        out.start_file("xl/media/MARKER.png", SimpleFileOptions::default())
            .unwrap();
        out.write_all(b"MARKER").unwrap();
    }
    out.finish().unwrap();
}

#[test]
fn fresh_target_matches_stdout_and_failure_never_emits_success() {
    let dir = tempfile::tempdir_in(".").unwrap();
    let path = dir.path().join("MARKER.json");
    let mut cmd = check(&exact(), &policy());
    cmd.arg("--report").arg(&path);
    let first = cmd.output().unwrap();
    assert_eq!(report(&first, 0)["decision"], "clear");
    assert!(first.stderr.is_empty());
    let saved = fs::read(&path).unwrap();
    assert_eq!(saved, first.stdout);
    let second = cmd.output().unwrap();
    assert_eq!(second.status.code(), Some(4));
    assert!(second.stdout.is_empty());
    assert_eq!(
        String::from_utf8(second.stderr).unwrap().trim(),
        "TargetExists"
    );
    assert_eq!(saved, fs::read(path).unwrap());
}
#[test]
fn invalid_policy_read_failure_and_priority() {
    let dir = tempfile::tempdir_in(".").unwrap();
    let path = dir.path().join("MARKER.xlsx");
    let invalid = dir.path().join("MARKER.json");
    fs::write(&invalid, b"MARKER").unwrap();
    let bad = check(&exact(), &invalid).output().unwrap();
    assert_eq!(report(&bad, 2)["diagnostics"][0]["role"], "policy");
    let missing = check(&path, &policy()).output().unwrap();
    assert_eq!(report(&missing, 4)["execution"], "failed");
    for (image, diff, gap, exit) in [
        (false, true, false, 1),
        (true, false, false, 3),
        (true, true, false, 1),
        (true, true, true, 4),
    ] {
        variant(&path, image, diff, gap);
        let out = check(&path, &policy()).output().unwrap();
        let doc = report(&out, exit);
        if image {
            assert_eq!(doc["findings"]["coverage"]["items"][0]["object"], "image");
        }
        if diff {
            assert_eq!(doc["statistics"], "different");
        }
        if gap {
            assert!(doc["reasons"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v == "metric_gap"));
        }
    }
}

fn padded_copy(original: &Path, input: &Path) {
    let mut original = ZipArchive::new(File::open(original).unwrap()).unwrap();
    let mut archive = ZipWriter::new(File::create(input).unwrap());
    for i in 0..original.len() {
        let mut part = original.by_index(i).unwrap();
        archive
            .start_file(part.name(), SimpleFileOptions::default())
            .unwrap();
        std::io::copy(&mut part, &mut archive).unwrap();
    }
    archive
        .start_file(
            "xl/media/padding.bin",
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored),
        )
        .unwrap();
    for _ in 0..384 {
        archive.write_all(&[0; 65536]).unwrap();
    }
    drop(archive.finish().unwrap());
}

fn reading_workbook(child: &mut std::process::Child) -> bool {
    use std::{
        os::windows::io::AsRawHandle,
        time::{Duration, Instant},
    };
    use windows_sys::Win32::System::Threading::{GetProcessIoCounters, IO_COUNTERS};
    let started = Instant::now();
    let mut counters = IO_COUNTERS::default();
    while started.elapsed() < Duration::from_secs(12) && child.try_wait().unwrap().is_none() {
        // SAFETY: 子进程句柄有效，输出指向独占可写结构。
        let ok = unsafe { GetProcessIoCounters(child.as_raw_handle(), &mut counters) };
        if ok != 0 && counters.ReadTransferCount > 4 * 1024 * 1024 {
            return true;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    false
}

#[test]
fn changed_policy_cannot_release_an_outdated_result() {
    use std::process::Stdio;
    let dir = tempfile::tempdir_in(".").unwrap();
    let input = dir.path().join("MARKER.xlsx");
    let target = dir.path().join("report.json");
    let rules = dir.path().join("MARKER.json");
    padded_copy(&fixture("synthetic/m0-02-source.xlsx"), &input);
    fs::copy(policy(), &rules).unwrap();
    let mut next: Value = serde_json::from_slice(&fs::read(&rules).unwrap()).unwrap();
    next["statistics"]["verify"]["total"]["mode"] = "group_sum".into();
    let mut child = check_pair(&input, &exact(), &rules)
        .arg("--report")
        .arg(&target)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let active = reading_workbook(&mut child);
    fs::write(&rules, next.to_string()).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(active);
    let doc = report(&out, 4);
    assert_eq!(
        doc["diagnostics"][0],
        serde_json::json!({"role":"policy","code":"input_changed"})
    );
    assert_eq!(doc["reasons"], serde_json::json!(["input_changed"]));
    assert!(doc["findings"].is_null());
    assert_eq!(fs::read(target).unwrap(), out.stdout);
    assert_eq!(
        report(&check(&exact(), &rules).output().unwrap(), 1)["statistics"],
        "different"
    );
}

#[test]
fn console_break_cancels_only_the_active_check() {
    use std::{os::windows::process::CommandExt, process::Stdio};
    use windows_sys::Win32::System::{
        Console::{GenerateConsoleCtrlEvent, CTRL_BREAK_EVENT},
        Threading::{CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW},
    };
    // 独立无窗口控制台。仅向下面新建的进程组发信号，不向调用者或其他任务广播。
    if std::env::var_os("SHEETPROOF_CONSOLE_TEST_CHILD").is_none() {
        let result = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "console_break_cancels_only_the_active_check",
                "--nocapture",
            ])
            .env("SHEETPROOF_CONSOLE_TEST_CHILD", "1")
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        return;
    }
    let dir = tempfile::tempdir_in(".").unwrap();
    let input = dir.path().join("MARKER.xlsx");
    let target = dir.path().join("MARKER.json");
    // 合成大包在输入指纹阶段即可取消，无需约定固定启动耗时。
    padded_copy(&exact(), &input);
    let mut child = check(&input, &policy())
        .arg("--report")
        .arg(&target)
        .creation_flags(CREATE_NEW_PROCESS_GROUP)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let group = child.id();
    assert_ne!(group, 0);
    // SAFETY: group 是本次新建的非零进程组。
    let sent = reading_workbook(&mut child)
        && unsafe { GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, group) } != 0;
    let output = child.wait_with_output().unwrap();
    assert!(sent);
    let mut cancelled = report(&output, 5);
    assert!(cancelled
        .as_object_mut()
        .unwrap()
        .remove("run_id")
        .is_some());
    assert_eq!(
        cancelled,
        serde_json::json!({
            "engine_version":"0.1.0","report_version":1,"budget_version":null,"policy_version":null,
            "exit_code":5,"execution":"cancelled","privacy":"unknown","statistics":"incomplete",
            "coverage":"not_applicable","decision":"retry","reasons":["cancelled"],
            "diagnostics":[{"role":"published","code":"cancelled"}],"scope":null,"findings":null
        })
    );
    assert!(!target.exists());
}
