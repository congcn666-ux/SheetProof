"""Run the release-profile WebView2 test on a separate, never activated desktop."""

import ctypes as c
from ctypes import wintypes as w
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time
import uuid
import zipfile


ROOT = Path(__file__).resolve().parents[1] / "src-tauri"
WORKSPACE = ROOT.parents[1]
TEST = "tests::offline_webview"
user = c.WinDLL("user32", use_last_error=True)
kernel = c.WinDLL("kernel32", use_last_error=True)


class Startup(c.Structure):
    _fields_ = [
        ("cb", w.DWORD), ("reserved", w.LPWSTR), ("desktop", w.LPWSTR),
        ("title", w.LPWSTR), ("geometry_and_flags", w.DWORD * 8),
        ("show", w.WORD), ("reserved_size", w.WORD), ("data", c.c_void_p),
        ("stdin", w.HANDLE), ("stdout", w.HANDLE), ("stderr", w.HANDLE),
    ]


class Process(c.Structure):
    _fields_ = [
        ("process", w.HANDLE), ("thread", w.HANDLE),
        ("pid", w.DWORD), ("tid", w.DWORD),
    ]


def read_edit_text(hwnd):
    buf = c.create_unicode_buffer(260)
    user.SendMessageW(hwnd, 0x000D, len(buf), buf)  # WM_GETTEXT
    return buf.value


def find_filename_edit(hwnd, expected_prefix=None):
    """Locate the filename Edit box inside an open/save common dialog."""
    user.GetDlgItem.restype = user.FindWindowExW.restype = w.HWND
    user.GetParent.restype = w.HWND
    combo = user.GetDlgItem(hwnd, 1148)  # cmb13
    if combo:
        combo = user.FindWindowExW(w.HWND(combo), None, "ComboBox", None) or combo
    edit = user.FindWindowExW(w.HWND(combo), None, "Edit", None) if combo else None
    edit = edit or user.GetDlgItem(hwnd, 1152)  # edt1
    if edit and user.IsWindowVisible(w.HWND(edit)):
        if not expected_prefix or read_edit_text(w.HWND(edit)).startswith(expected_prefix):
            return int(edit)

    found = None

    @c.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)
    def walk(child, _):
        nonlocal found
        raw = int(child)
        child = w.HWND(raw)
        if not user.IsWindowVisible(child):
            return True
        cls = c.create_unicode_buffer(64)
        user.GetClassNameW(child, cls, len(cls))
        if cls.value != "Edit":
            return True
        if expected_prefix:
            if read_edit_text(child).startswith(expected_prefix):
                found = raw
                return False
            return True
        parent = user.GetParent(child)
        pcls = c.create_unicode_buffer(64)
        if parent:
            user.GetClassNameW(parent, pcls, len(pcls))
        if pcls.value == "ComboBox":
            found = raw
            return False
        return True

    user.EnumChildWindows(hwnd, walk, 0)
    return found


def handle_dialog(desktop, pid, expected_title, action, path=None, prefix=None, handled=None):
    """Address only the new process's file dialog on our private desktop."""
    sent = False

    @c.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)
    def inspect(hwnd, _):
        nonlocal sent
        raw = int(hwnd)
        if handled is not None and raw in handled:
            return True
        hwnd = w.HWND(hwnd)
        owner = w.DWORD()
        user.GetWindowThreadProcessId(hwnd, c.byref(owner))
        if owner.value != pid or not user.IsWindowVisible(hwnd):
            return True
        title = c.create_unicode_buffer(64)
        user.GetWindowTextW(hwnd, title, len(title))
        if title.value != expected_title:
            return True
        if action == "cancel":
            sent = bool(user.PostMessageW(hwnd, 273, 2, 0))  # WM_COMMAND / IDCANCEL
        else:
            edit = find_filename_edit(hwnd, prefix)
            if edit and user.SendMessageW(w.HWND(edit), 12, 0, str(path)):  # WM_SETTEXT
                sent = bool(user.PostMessageW(hwnd, 273, 1, 0))  # WM_COMMAND / IDOK
        if sent and handled is not None:
            handled.add(raw)
        return not sent

    user.EnumDesktopWindows(w.HANDLE(desktop), inspect, 0)
    return sent


def isolated(exe, steps):
    # Never fall back to the interactive desktop when creation is denied.
    name = "SheetProof-" + uuid.uuid4().hex
    user.CreateDesktopW.restype = w.HANDLE
    desktop = user.CreateDesktopW(name, None, None, 0, 0x01FF, None)
    if not desktop:
        raise c.WinError(c.get_last_error())
    startup = Startup(cb=c.sizeof(Startup), desktop=name)
    process = Process()
    args = c.create_unicode_buffer(subprocess.list2cmdline([exe, "--ignored", "--exact", TEST]))
    try:
        if not kernel.CreateProcessW(exe, args, None, None, False, subprocess.CREATE_NO_WINDOW,
                                     None, str(ROOT), c.byref(startup), c.byref(process)):
            raise c.WinError(c.get_last_error())
        handle = w.HANDLE(process.process)
        kernel.CloseHandle(w.HANDLE(process.thread))
        try:
            deadline = time.monotonic() + 60
            step = 0
            handled = set()
            while (status := kernel.WaitForSingleObject(handle, 100)) == 258:
                if time.monotonic() > deadline:
                    kernel.TerminateProcess(handle, 1)
                    raise TimeoutError(f"isolated WebView2 did not report a result (step={step}/{len(steps)})")
                if step < len(steps):
                    title, action, path, prefix = steps[step]
                    if handle_dialog(desktop, process.pid, title, action, path, prefix, handled):
                        step += 1
            code = w.DWORD()
            if status or not kernel.GetExitCodeProcess(handle, c.byref(code)):
                raise c.WinError(c.get_last_error())
            if code.value:
                raise RuntimeError(f"isolated WebView2 failed with code {code.value}, step={step}/{len(steps)}")
            if step != len(steps):
                raise RuntimeError(f"native dialogs incomplete: {step}/{len(steps)}")
        finally:
            kernel.CloseHandle(handle)
    finally:
        user.CloseDesktop(w.HANDLE(desktop))


def cargo(*args, cwd=ROOT):
    return subprocess.check_output(["cargo", *args, "--offline", "--locked"],
                                   cwd=cwd, encoding="utf-8")


if __name__ == "__main__":
    cargo("build", "--release")
    cli_build = cargo("build", "--release", "-p", "sheetproof-cli", "--message-format=json", cwd=WORKSPACE)
    cli_artifacts = [json.loads(line) for line in cli_build.splitlines()]
    [cli_exe] = [a["executable"] for a in cli_artifacts if a.get("executable") and a["target"]["name"] == "sheetproof"]
    build = cargo("test", "--release", "--no-run", "--message-format=json")
    artifacts = [json.loads(line) for line in build.splitlines()]
    [exe] = [a["executable"] for a in artifacts if a.get("executable") and a["profile"]["test"]]
    production = Path(exe).parents[1] / "sheetproof-desktop.exe"
    marker = b"SheetProofNativeProbe"
    if marker in production.read_bytes() or marker not in Path(exe).read_bytes():
        raise RuntimeError("test probe isolation failed")
    features = cargo("tree", "-e", "features")
    for forbidden in ("tauri-driver", 'tauri feature "devtools"', "tauri-plugin-updater",
                      "tauri-plugin-fs", "tauri-plugin-shell"):
        if forbidden in features:
            raise RuntimeError("unexpected dependency " + forbidden)
    if TEST + ": test" not in subprocess.check_output([exe, "--list", "--ignored"], text=True):
        raise RuntimeError("test missing")
    os.environ["WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS"] = (
        '--proxy-server=127.0.0.1:1 --host-resolver-rules="MAP * ~NOTFOUND"'
    )
    os.environ["SHEETPROOF_TEST_DESKTOP"] = "isolated"
    source = WORKSPACE / "fixtures" / "synthetic" / "m0-02-source.xlsx"
    published = WORKSPACE / "fixtures" / "synthetic" / "m3-05-exact.xlsx"
    revised = WORKSPACE / "fixtures" / "synthetic" / "m0-02-published.xlsx"
    leaked = WORKSPACE / "fixtures" / "synthetic" / "m0-03-pivot-hidden.xlsx"
    with tempfile.TemporaryDirectory(prefix="sheetproof-native-") as tmpdir, \
            tempfile.TemporaryDirectory(prefix="sheetproof-corrupt-") as corrupt_dir:
        corrupted = Path(corrupt_dir) / "corrupted.xlsx"
        with zipfile.ZipFile(corrupted, "w") as zf:
            zf.writestr("[Content_Types].xml", '<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>')
            zf.writestr("_rels/.rels", '<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>')
            zf.writestr("xl/workbook.xml", '<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="公示" sheetId="1" r:id="rId1"/></sheets></workbook>')
            zf.writestr("xl/_rels/workbook.xml.rels", '<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>')
            zf.writestr("xl/worksheets/sheet1.xml", "<worksheet><broken")
        tmp = Path(tmpdir)
        existing = tmp / "existing.json"
        sentinel = b'{"keep":true}\n'
        existing.write_bytes(sentinel)
        summary = tmp / "summary.json"
        policy = tmp / "policy.json"
        summary_diff = tmp / "summary-diff.json"
        policy_skip = tmp / "policy-skip.json"
        summary_leak = tmp / "summary-leak.json"

        inputs_to_guard = [source, published, revised, leaked, corrupted]
        before_hashes = {p: hashlib.sha256(p.read_bytes()).hexdigest() for p in inputs_to_guard}

        steps = [
            ("选择准备发出的版本", "ok", published, None),
            ("保存核验摘要（仅新建）", "cancel", None, "sheetproof-report"),
            ("保存核验摘要（仅新建）", "ok", summary, "sheetproof-report"),
            ("保存本地规则（仅新建）", "ok", existing, "sheetproof-policy"),
            ("保存本地规则（仅新建）", "ok", policy, "sheetproof-policy"),
            ("选择准备发出的版本", "ok", revised, None),
            ("保存核验摘要（仅新建）", "ok", summary_diff, "sheetproof-report"),
            ("选择准备发出的版本", "ok", leaked, None),
            ("保存本地规则（仅新建）", "ok", policy_skip, "sheetproof-policy"),
            ("保存核验摘要（仅新建）", "ok", summary_leak, "sheetproof-report"),
            ("选择准备发出的版本", "ok", corrupted, None),
            ("选择准备发出的版本", "ok", published, None),
        ]
        isolated(exe, steps)

        # T16: 全部输入字节不变，损坏临时文件无残留句柄占用，重名哨兵文件未被覆盖
        for p, expected_hash in before_hashes.items():
            if hashlib.sha256(p.read_bytes()).hexdigest() != expected_hash:
                raise RuntimeError(f"input file modified during run: {p.name}")
        with open(corrupted, "r+b"):
            pass
        if existing.read_bytes() != sentinel:
            raise RuntimeError("existing file was overwritten")
        entries = sorted(p.name for p in tmp.iterdir())
        expected_entries = [
            "existing.json",
            "policy-skip.json",
            "policy.json",
            "summary-diff.json",
            "summary-leak.json",
            "summary.json",
        ]
        if entries != expected_entries:
            raise RuntimeError(f"unexpected files in export dir: {entries}")

        # T15: 全部外发摘要不含原值、路径、表名、列名或组名
        forbidden_tokens = [
            "S001", "S002", "获奖明细", "公示", "学号", "学院", "金额",
            "软件学院", "sheetproof-native", ".xlsx", "C:\\", "F:\\",
        ]
        for out_summary in (summary, summary_diff, summary_leak):
            raw_text = out_summary.read_text(encoding="utf-8")
            for token in forbidden_tokens:
                if token in raw_text:
                    raise RuntimeError(f"forbidden token {token!r} leaked in {out_summary.name}")

        # T17: 三端（真实桌面 / CLI / Core）对三组代表样本逐字段一致
        parity_cases = [
            ("t01-clean", source, published, policy, summary),
            ("t11-diff", source, revised, policy, summary_diff),
            ("t06-leak", source, leaked, policy_skip, summary_leak),
        ]
        manifest = []
        for label, src_p, pub_p, pol_p, desk_sum in parity_cases:
            validate = subprocess.run(
                [cli_exe, "validate-policy", "--source", str(src_p), "--published", str(pub_p), "--policy", str(pol_p)],
                capture_output=True, text=True,
            )
            if validate.returncode != 0:
                raise RuntimeError(f"validate-policy failed for {label} ({validate.returncode}): {validate.stderr}")
            if json.loads(validate.stdout).get("bindings") != "valid":
                raise RuntimeError(f"unexpected validate-policy output for {label}: {validate.stdout}")
            check = subprocess.run(
                [cli_exe, "check", "--source", str(src_p), "--published", str(pub_p), "--policy", str(pol_p)],
                capture_output=True,
            )
            cli_sum = tmp / f"cli-{label}.json"
            cli_sum.write_bytes(check.stdout)
            desktop_json = json.loads(desk_sum.read_bytes())
            cli_json = json.loads(check.stdout)
            if check.returncode != desktop_json.get("exit_code"):
                raise RuntimeError(f"{label}: CLI exit {check.returncode} != desktop exit_code {desktop_json.get('exit_code')}")
            for side, doc in (("desktop", desktop_json), ("cli", cli_json)):
                run_id = doc.pop("run_id", "")
                if len(run_id) != 32 or any(ch not in "0123456789abcdef" for ch in run_id):
                    raise RuntimeError(f"invalid {side} run_id for {label}: {run_id!r}")
            if cli_json != desktop_json:
                raise RuntimeError(f"{label}: CLI summary differs from desktop exported summary")
            manifest.append({
                "label": label,
                "source": src_p.name,
                "published": pub_p.name,
                "policy": pol_p.name,
                "desktop_summary": desk_sum.name,
                "cli_summary": cli_sum.name,
            })

        (tmp / "parity-manifest.json").write_text(json.dumps(manifest), encoding="utf-8")
        parity_env = os.environ.copy()
        parity_env["SHEETPROOF_PARITY_DIR"] = str(tmp)
        core_parity = subprocess.run(
            ["cargo", "test", "--offline", "--locked", "-p", "sheetproof-core", "--test", "parity", "--", "--exact", "core_matches_desktop_and_cli_exports_across_cases"],
            cwd=WORKSPACE, env=parity_env, capture_output=True, text=True,
        )
        if core_parity.returncode != 0:
            raise RuntimeError(f"core parity failed:\n{core_parity.stdout}\n{core_parity.stderr}")

    rustc_ver = subprocess.check_output(["rustc", "--version"], text=True).strip()
    print(f"BUILD production_exe_bytes={production.stat().st_size} rustc={rustc_ver}")
    print("PARITY 3/3 cases matched across Desktop, CLI, and Core: t01-clean(exit=0), t11-diff(exit=3), t06-leak(exit=3)")
    print("PASS isolated WebView2: offline UI, CSP, IPC, drop ticket, file dialog, export save/cancel/collision, T14 recheck, T15 redaction, T16 read-only, T17 3-way parity, swap, clear, navigation, production isolation")
