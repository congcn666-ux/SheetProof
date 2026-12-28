"""Verify the offline Windows x64 candidate package end-to-end in an isolated environment.

Tests: offline extract -> isolated install -> manifest SHA-256 verification ->
isolated desktop offline launch -> close -> restart -> CLI check -> clean uninstall.
"""

import argparse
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


ROOT = Path(__file__).resolve().parents[1]
user = c.WinDLL("user32", use_last_error=True)
kernel = c.WinDLL("kernel32", use_last_error=True)
EXPECTED_TITLE = "SheetProof · Excel 隐私核验"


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


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def find_main_window(desktop, pid):
    found = None

    @c.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)
    def inspect(hwnd, _):
        nonlocal found
        owner = w.DWORD()
        user.GetWindowThreadProcessId(w.HWND(hwnd), c.byref(owner))
        if owner.value != pid or not user.IsWindowVisible(w.HWND(hwnd)):
            return True
        buf = c.create_unicode_buffer(128)
        user.GetWindowTextW(w.HWND(hwnd), buf, len(buf))
        if buf.value == EXPECTED_TITLE:
            found = int(hwnd)
            return False
        return True

    user.EnumDesktopWindows(w.HANDLE(desktop), inspect, 0)
    return found


def launch_and_close_isolated(exe: Path):
    """Launch production desktop binary on a private desktop with network blocked, verify window, then close cleanly."""
    name = "SheetProof-Cand-" + uuid.uuid4().hex
    user.CreateDesktopW.restype = w.HANDLE
    desktop = user.CreateDesktopW(name, None, None, 0, 0x01FF, None)
    if not desktop:
        raise c.WinError(c.get_last_error())
    startup = Startup(cb=c.sizeof(Startup), desktop=name)
    process = Process()
    args = c.create_unicode_buffer(subprocess.list2cmdline([str(exe)]))
    env_backup = os.environ.get("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS")
    os.environ["WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS"] = (
        '--proxy-server=127.0.0.1:1 --host-resolver-rules="MAP * ~NOTFOUND"'
    )
    try:
        if not kernel.CreateProcessW(
            str(exe), args, None, None, False, subprocess.CREATE_NO_WINDOW,
            None, str(exe.parent), c.byref(startup), c.byref(process),
        ):
            raise c.WinError(c.get_last_error())
        handle = w.HANDLE(process.process)
        kernel.CloseHandle(w.HANDLE(process.thread))
        try:
            deadline = time.monotonic() + 25
            hwnd = None
            while time.monotonic() < deadline:
                if kernel.WaitForSingleObject(handle, 100) != 258:
                    code = w.DWORD()
                    kernel.GetExitCodeProcess(handle, c.byref(code))
                    raise RuntimeError(f"Desktop exited prematurely with code {code.value}")
                hwnd = find_main_window(desktop, process.pid)
                if hwnd:
                    break
            if not hwnd:
                kernel.TerminateProcess(handle, 1)
                raise TimeoutError("Desktop main window did not appear on isolated desktop")
            # Let WebView2 finish initial offline render, then request close.
            time.sleep(2.0)
            ok = user.PostMessageW(w.HWND(hwnd), 0x0010, 0, 0)  # WM_CLOSE
            if not ok:
                err = c.get_last_error()
                kernel.TerminateProcess(handle, 1)
                kernel.WaitForSingleObject(handle, 5000)
                raise RuntimeError(f"PostMessageW(WM_CLOSE) failed with WinError {err}")
            status = kernel.WaitForSingleObject(handle, 5000)
            if status != 0:
                user.PostMessageW(w.HWND(hwnd), 0x0112, 0xF060, 0)  # WM_SYSCOMMAND / SC_CLOSE
                status = kernel.WaitForSingleObject(handle, 10000)
            if status != 0:
                still_vis = user.IsWindowVisible(w.HWND(hwnd))
                still_win = user.IsWindow(w.HWND(hwnd))
                kernel.TerminateProcess(handle, 1)
                kernel.WaitForSingleObject(handle, 5000)
                raise TimeoutError(
                    f"Desktop did not exit cleanly after WM_CLOSE (is_window={still_win}, visible={still_vis})"
                )
            code = w.DWORD()
            kernel.GetExitCodeProcess(handle, c.byref(code))
            if code.value != 0:
                raise RuntimeError(f"Desktop exited with non-zero code {code.value}")
        finally:
            kernel.CloseHandle(handle)
    finally:
        if env_backup is None:
            os.environ.pop("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS", None)
        else:
            os.environ["WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS"] = env_backup
        user.CloseDesktop(w.HANDLE(desktop))


def main():
    parser = argparse.ArgumentParser(description="Verify offline candidate package install/launch/restart/check/uninstall.")
    parser.add_argument(
        "--archive",
        type=Path,
        default=ROOT / "scratch" / "candidate" / "sheetproof-0.1.0-win-x64.zip",
    )
    args = parser.parse_args()
    if not args.archive.is_file():
        raise RuntimeError(f"Candidate archive not found: {args.archive}")

    with tempfile.TemporaryDirectory(prefix="sheetproof-m601-") as tmp:
        tmp = Path(tmp)
        unpacked = tmp / "unpacked"
        installed = tmp / "installed"
        with zipfile.ZipFile(args.archive, "r") as zf:
            zf.extractall(unpacked)

        # 1. Offline isolated install
        subprocess.run(
            [
                "powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass",
                "-File", str(unpacked / "install.ps1"),
                "-InstallDir", str(installed),
                "-Isolated",
            ],
            check=True,
        )

        # 2. Verify installed files against MANIFEST.json
        manifest = json.loads((installed / "MANIFEST.json").read_text(encoding="utf-8"))
        for entry in manifest["files"]:
            target = installed / entry["path"]
            if not target.is_file():
                raise RuntimeError("Installed file missing: " + entry["path"])
            if sha256_file(target) != entry["sha256"]:
                raise RuntimeError("Installed SHA-256 mismatch: " + entry["path"])

        # 3. Offline launch + clean close + restart + clean close on isolated Windows desktop
        desktop_exe = installed / "sheetproof-desktop.exe"
        launch_and_close_isolated(desktop_exe)
        launch_and_close_isolated(desktop_exe)

        # 4. Run installed CLI on synthetic T01 baseline
        cli_exe = installed / "sheetproof.exe"
        source = ROOT / "fixtures" / "synthetic" / "m0-02-source.xlsx"
        published = ROOT / "fixtures" / "synthetic" / "m3-05-exact.xlsx"
        policy = ROOT / "fixtures" / "policies" / "t01.json"
        val = subprocess.run(
            [str(cli_exe), "validate-policy", "--source", str(source), "--published", str(published), "--policy", str(policy)],
            capture_output=True, text=True, check=True,
        )
        if json.loads(val.stdout).get("bindings") != "valid":
            raise RuntimeError("Installed CLI validate-policy failed")
        chk = subprocess.run(
            [str(cli_exe), "check", "--source", str(source), "--published", str(published), "--policy", str(policy)],
            capture_output=True, text=True,
        )
        if chk.returncode != 0 or json.loads(chk.stdout).get("decision") != "clear":
            raise RuntimeError(f"Installed CLI check failed: exit={chk.returncode}")

        # 5. Clean uninstall and verify zero leftover files
        subprocess.run(
            [
                "powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass",
                "-File", str(installed / "uninstall.ps1"),
                "-InstallDir", str(installed),
                "-Isolated",
            ],
            check=True,
        )
        if installed.exists():
            leftovers = [p.name for p in installed.rglob("*")]
            raise RuntimeError(f"Uninstall left files behind: {leftovers}")

    print("PASS candidate verification: offline install, SHA-256 manifest, isolated desktop launch+restart, installed CLI check, clean uninstall")


if __name__ == "__main__":
    main()
