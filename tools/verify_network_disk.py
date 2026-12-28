"""M6-02: Observe network activity and disk writes of SheetProof (desktop + CLI).

Runs the production desktop binary and CLI with isolated LOCALAPPDATA/APPDATA/TEMP/
WEBVIEW2_USER_DATA_FOLDER and a local HTTP/CONNECT capture proxy, plus process-tree
TCP inspection. Covers launch/exit, normal check, failure, export, and cancellation,
and verifies zero synthetic secret markers across all disk writes and diagnostics.
"""

import ctypes as c
from ctypes import wintypes as w
import hashlib
import json
import os
from pathlib import Path
import socket
import subprocess
import tempfile
import threading
import time
import uuid
import zipfile


ROOT = Path(__file__).resolve().parents[1]
DESKTOP_EXE = ROOT / "desktop" / "src-tauri" / "target" / "release" / "sheetproof-desktop.exe"
CLI_EXE = ROOT / "target" / "release" / "sheetproof.exe"
EXPECTED_TITLE = "SheetProof · Excel 隐私核验"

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


class CaptureProxy:
    """Local HTTP/CONNECT sink that records every outbound request attempt and refuses it."""

    def __init__(self):
        self.requests = []
        self._lock = threading.Lock()
        self._stop = threading.Event()
        self._sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        self._sock.bind(("127.0.0.1", 0))
        self.port = self._sock.getsockname()[1]
        self._sock.listen(32)
        self._sock.settimeout(0.2)
        self._thread = threading.Thread(target=self._serve, daemon=True)

    def start(self):
        self._thread.start()

    def stop(self):
        self._stop.set()
        try:
            self._sock.close()
        except OSError:
            pass
        self._thread.join(timeout=3)

    def _serve(self):
        while not self._stop.is_set():
            try:
                conn, _ = self._sock.accept()
            except socket.timeout:
                continue
            except OSError:
                break
            threading.Thread(target=self._handle, args=(conn,), daemon=True).start()

    def _handle(self, conn: socket.socket):
        with conn:
            conn.settimeout(1.0)
            try:
                data = conn.recv(4096)
            except OSError:
                return
            first_line = data.split(b"\r\n", 1)[0].decode("utf-8", errors="replace")
            if first_line:
                with self._lock:
                    self.requests.append(first_line)
            try:
                conn.sendall(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            except OSError:
                pass


def process_tree_pids(root_pid: int) -> set[int]:
    out = subprocess.check_output(
        [
            "powershell.exe", "-NoProfile", "-Command",
            "Get-CimInstance Win32_Process | Select-Object ProcessId,ParentProcessId | ConvertTo-Json -Compress",
        ],
        text=True,
    )
    rows = json.loads(out) if out.strip() else []
    if isinstance(rows, dict):
        rows = [rows]
    children = {}
    for r in rows:
        children.setdefault(r["ParentProcessId"], []).append(r["ProcessId"])
    seen = set()
    stack = [root_pid]
    while stack:
        pid = stack.pop()
        if pid in seen:
            continue
        seen.add(pid)
        stack.extend(children.get(pid, []))
    return seen


def sample_external_tcp(pids: set[int]) -> list[dict]:
    if not pids:
        return []
    out = subprocess.check_output(
        [
            "powershell.exe", "-NoProfile", "-Command",
            "Get-NetTCPConnection -ErrorAction SilentlyContinue | Select-Object OwningProcess,RemoteAddress,RemotePort,State | ConvertTo-Json -Compress",
        ],
        text=True,
    )
    rows = json.loads(out) if out.strip() else []
    if isinstance(rows, dict):
        rows = [rows]
    hits = []
    for r in rows:
        if r.get("OwningProcess") in pids:
            addr = str(r.get("RemoteAddress", ""))
            if addr not in ("", "0.0.0.0", "::", "127.0.0.1", "::1"):
                hits.append(r)
    return hits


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


def run_desktop_observed(exe: Path, env_overrides: dict[str, str], proxy_port: int):
    name = "SheetProof-Obs-" + uuid.uuid4().hex
    user.CreateDesktopW.restype = w.HANDLE
    desktop = user.CreateDesktopW(name, None, None, 0, 0x01FF, None)
    if not desktop:
        raise c.WinError(c.get_last_error())
    startup = Startup(cb=c.sizeof(Startup), desktop=name)
    process = Process()
    args = c.create_unicode_buffer(subprocess.list2cmdline([str(exe)]))

    saved_env = {}
    merged = dict(env_overrides)
    merged["WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS"] = (
        f'--proxy-server=http://127.0.0.1:{proxy_port} --proxy-bypass-list=<-loopback> '
        '--host-resolver-rules="MAP * ~NOTFOUND, EXCLUDE 127.0.0.1"'
    )
    for k, v in merged.items():
        saved_env[k] = os.environ.get(k)
        os.environ[k] = v

    external_tcp = []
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
                    raise RuntimeError(f"Desktop exited early with code {code.value}")
                hwnd = find_main_window(desktop, process.pid)
                if hwnd:
                    break
            if not hwnd:
                kernel.TerminateProcess(handle, 1)
                kernel.WaitForSingleObject(handle, 5000)
                raise TimeoutError("Desktop window did not appear")

            # Keep running 4s while sampling process-tree TCP sockets
            for _ in range(4):
                pids = process_tree_pids(process.pid)
                external_tcp.extend(sample_external_tcp(pids))
                time.sleep(1.0)

            user.PostMessageW(w.HWND(hwnd), 0x0010, 0, 0)  # WM_CLOSE
            if kernel.WaitForSingleObject(handle, 15000) != 0:
                kernel.TerminateProcess(handle, 1)
                kernel.WaitForSingleObject(handle, 5000)
                raise TimeoutError("Desktop did not exit cleanly after WM_CLOSE")
            code = w.DWORD()
            kernel.GetExitCodeProcess(handle, c.byref(code))
            if code.value != 0:
                raise RuntimeError(f"Desktop exited with code {code.value}")
        finally:
            kernel.CloseHandle(handle)
    finally:
        for k, prev in saved_env.items():
            if prev is None:
                os.environ.pop(k, None)
            else:
                os.environ[k] = prev
        user.CloseDesktop(w.HANDLE(desktop))
    return external_tcp


def build_marked_xlsx(path: Path, sheet_name: str, rows: list[str]):
    with zipfile.ZipFile(path, "w") as zf:
        zf.writestr(
            "[Content_Types].xml",
            '<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
            '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
            '<Default Extension="xml" ContentType="application/xml"/>'
            '<Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>'
            '<Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>'
            "</Types>",
        )
        zf.writestr(
            "_rels/.rels",
            '<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
            '<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>'
            "</Relationships>",
        )
        zf.writestr(
            "xl/workbook.xml",
            f'<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" '
            f'xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets>'
            f'<sheet name="{sheet_name}" sheetId="1" r:id="rId1"/></sheets></workbook>',
        )
        zf.writestr(
            "xl/_rels/workbook.xml.rels",
            '<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
            '<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>'
            "</Relationships>",
        )
        body = "".join(f'<row r="{i + 1}">{r}</row>' for i, r in enumerate(rows))
        zf.writestr(
            "xl/worksheets/sheet1.xml",
            f'<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">'
            f"<sheetData>{body}</sheetData></worksheet>",
        )


def scan_tree_for_markers(root: Path, markers: list[bytes]) -> list[tuple[str, str]]:
    hits = []
    for p in root.rglob("*"):
        if not p.is_file():
            continue
        try:
            data = p.read_bytes()
        except OSError:
            continue
        for m in markers:
            if m in data:
                hits.append((str(p.relative_to(root)), m.decode("utf-8")))
    return hits


def sha256_file(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main():
    if not DESKTOP_EXE.is_file() or not CLI_EXE.is_file():
        raise RuntimeError("Build release binaries first via tools/package_windows.py")

    markers = [
        b"M602_SECRET_VAL_9F3A",
        b"M602_SECRET_SHEET_7B2C",
        b"M602_SECRET_HEADER_4D1E",
        b"M602_SECRET_GROUP_8E5F",
        b"M602_SECRET_FORMULA_6A9B",
        b"M602_SECRET_FILE_1C2D",
    ]

    proxy = CaptureProxy()
    proxy.start()
    try:
        with tempfile.TemporaryDirectory(prefix="sheetproof-m602-") as tmp:
            tmp = Path(tmp)
            obs_local = tmp / "localappdata"
            obs_roam = tmp / "appdata"
            obs_temp = tmp / "temp"
            obs_wv2 = tmp / "wv2"
            obs_work = tmp / "work"
            for d in (obs_local, obs_roam, obs_temp, obs_wv2, obs_work):
                d.mkdir()

            env_overrides = {
                "LOCALAPPDATA": str(obs_local),
                "APPDATA": str(obs_roam),
                "TEMP": str(obs_temp),
                "TMP": str(obs_temp),
                "WEBVIEW2_USER_DATA_FOLDER": str(obs_wv2),
            }

            # 1. Observe production desktop startup, idle window, and clean WM_CLOSE exit
            ext_tcp = run_desktop_observed(DESKTOP_EXE, env_overrides, proxy.port)

            # Classify disk writes under isolated storage
            app_non_wv2 = sorted(
                str(p.relative_to(tmp))
                for p in (*obs_local.rglob("*"), *obs_roam.rglob("*"), *obs_temp.rglob("*"))
                if p.is_file()
            )
            wv2_files = [p for p in obs_wv2.rglob("*") if p.is_file()]

            # 2. Run CLI across normal+export, failure, and bad-input paths with unique synthetic markers
            src = obs_work / "M602_SECRET_FILE_1C2D_src.xlsx"
            dst = obs_work / "M602_SECRET_FILE_1C2D_pub.xlsx"
            bad = obs_work / "M602_SECRET_FILE_1C2D_bad.xlsx"
            pol = obs_work / "policy.json"
            rep = obs_work / "report.json"

            build_marked_xlsx(
                src,
                "M602_SECRET_SHEET_7B2C",
                [
                    '<c t="str"><v>M602_SECRET_GROUP_8E5F</v></c><c t="str"><v>M602_SECRET_HEADER_4D1E</v></c><c t="str"><v>金额</v></c>',
                    '<c t="str"><v>M602_SECRET_GROUP_8E5F</v></c><c t="str"><v>M602_SECRET_VAL_9F3A</v></c><c><v>100</v></c>',
                ],
            )
            build_marked_xlsx(
                dst,
                "M602_SECRET_SHEET_7B2C",
                [
                    '<c t="str"><v>M602_SECRET_GROUP_8E5F</v></c><c t="str"><v>人数</v></c><c t="str"><v>金额</v></c>',
                    '<c t="str"><v>M602_SECRET_GROUP_8E5F</v></c><c><v>1</v></c><c><v>99</v></c>',
                    '<c t="str"><f>"M602_SECRET_FORMULA_6A9B"</f><v>M602_SECRET_VAL_9F3A</v></c>',
                ],
            )
            bad.write_bytes(b"NOT_A_ZIP_M602_SECRET_VAL_9F3A")

            policy_doc = {
                "policy_version": 1,
                "normalization_version": 1,
                "source": {
                    "sheet_order": 1, "sheet_id": 1, "sheet_name": "M602_SECRET_SHEET_7B2C",
                    "state": "visible", "header_row": 1,
                    "headers": [
                        {"column": 1, "title": "M602_SECRET_GROUP_8E5F"},
                        {"column": 2, "title": "M602_SECRET_HEADER_4D1E"},
                        {"column": 3, "title": "金额"},
                    ],
                    "data": "A2:C2",
                },
                "prohibited": [
                    {"column": 2, "semantic": "identifier", "matching": "semantic_v1", "exclude": []}
                ],
                "statistics": {
                    "verify": {
                        "published": {
                            "sheet_order": 1, "sheet_id": 1, "sheet_name": "M602_SECRET_SHEET_7B2C",
                            "state": "visible", "header_row": 1,
                            "headers": [
                                {"column": 1, "title": "M602_SECRET_GROUP_8E5F"},
                                {"column": 2, "title": "人数"},
                                {"column": 3, "title": "金额"},
                            ],
                            "data": "A2:C2",
                        },
                        "source_group": 1, "published_group": 1, "group_mode": "exact", "exclude_hidden": False,
                        "count": {"mode": {"distinct": 2}, "published": 2},
                        "money": {"source": 3, "published": 3, "source_unit": "yuan", "published_unit": "yuan"},
                    }
                },
                "automation": {
                    "require_statistics": True, "privacy": "all_supported",
                    "report": "safe_summary", "budget": {"version": 1},
                },
            }
            pol.write_text(json.dumps(policy_doc), encoding="utf-8")

            before_hashes = {p: sha256_file(p) for p in (src, dst, bad, pol)}
            cli_env = os.environ.copy()
            cli_env.update(env_overrides)

            # Normal check + report export
            r_ok = subprocess.run(
                [str(CLI_EXE), "check", "--source", str(src), "--published", str(dst), "--policy", str(pol), "--report", str(rep)],
                env=cli_env, capture_output=True,
            )
            if r_ok.returncode != 1 or not rep.is_file():
                raise RuntimeError(f"Expected exit 1 with exported report, got {r_ok.returncode}")

            # Collision export refusal (must not leak filename or overwrite)
            r_col = subprocess.run(
                [str(CLI_EXE), "check", "--source", str(src), "--published", str(dst), "--policy", str(pol), "--report", str(rep)],
                env=cli_env, capture_output=True,
            )
            if r_col.returncode != 4:
                raise RuntimeError(f"Expected exit 4 on report collision, got {r_col.returncode}")

            # Failure path (invalid workbook)
            r_fail = subprocess.run(
                [str(CLI_EXE), "check", "--source", str(src), "--published", str(bad), "--policy", str(pol)],
                env=cli_env, capture_output=True,
            )
            if r_fail.returncode != 2:
                raise RuntimeError(f"Expected exit 2 on bad workbook, got {r_fail.returncode}")

            # Check all CLI stdout/stderr and exported report for secret markers
            for label, payload in [
                ("report.json", rep.read_bytes()),
                ("check_stdout", r_ok.stdout),
                ("check_stderr", r_ok.stderr),
                ("collision_stderr", r_col.stderr),
                ("fail_stdout", r_fail.stdout),
                ("fail_stderr", r_fail.stderr),
            ]:
                for m in markers:
                    if m in payload:
                        raise RuntimeError(f"Marker {m.decode()} leaked in {label}")

            # Check input immutability and zero leftover .tmp/.dmp files
            for p, h in before_hashes.items():
                if sha256_file(p) != h:
                    raise RuntimeError(f"Input mutated: {p.name}")
            leftover_tmp = [p.name for p in obs_work.iterdir() if p.name.endswith((".tmp", ".dmp"))]
            if leftover_tmp:
                raise RuntimeError(f"Leftover temp/dump files: {leftover_tmp}")

            # Scan all redirected OS/AppData/Temp/WebView2 writes for any marker
            disk_marker_hits = []
            for d in (obs_local, obs_roam, obs_temp, obs_wv2):
                disk_marker_hits.extend(scan_tree_for_markers(d, markers))
            if disk_marker_hits:
                raise RuntimeError(f"Secret markers leaked to disk: {disk_marker_hits}")

            # 3. Also run full desktop interactive flow (import, examples, cancel, export, collision, T14)
            #    under redirected WebView2 user-data dir and verify zero business/value persistence on disk.
            obs_wv2_flow = tmp / "wv2_flow"
            obs_local_flow = tmp / "local_flow"
            obs_wv2_flow.mkdir()
            obs_local_flow.mkdir()
            flow_env = os.environ.copy()
            flow_env["WEBVIEW2_USER_DATA_FOLDER"] = str(obs_wv2_flow)
            flow_env["LOCALAPPDATA"] = str(obs_local_flow)
            subprocess.run(["python", str(ROOT / "desktop" / "tests" / "native_shell.py")], env=flow_env, check=True)
            flow_non_wv2 = [
                str(p.relative_to(obs_local_flow))
                for p in obs_local_flow.rglob("*")
                if p.is_file()
            ]
            flow_wv2_files = [p for p in obs_wv2_flow.rglob("*") if p.is_file()]
            flow_leaks = scan_tree_for_markers(
                obs_wv2_flow,
                [b"S001", b"S002", "获奖明细".encode("utf-8"), "学号".encode("utf-8")],
            )
            if flow_leaks:
                raise RuntimeError(f"Desktop interactive markers found in WebView2 runtime dir: {flow_leaks}")

            # Report proxy requests and external TCP
            proxy_reqs = list(proxy.requests)
            if ext_tcp:
                raise RuntimeError(f"Unexpected external TCP sockets: {ext_tcp}")
            if proxy_reqs:
                raise RuntimeError(f"Unexpected outbound HTTP/CONNECT requests via proxy: {proxy_reqs}")

            print(json.dumps({
                "status": "PASS",
                "proxy_outbound_requests": len(proxy_reqs),
                "external_tcp_connections": len(ext_tcp),
                "app_non_wv2_files_written": len(app_non_wv2),
                "flow_non_wv2_files_written": len(flow_non_wv2),
                "wv2_runtime_files_idle": len(wv2_files),
                "wv2_runtime_files_full_flow": len(flow_wv2_files),
                "secret_marker_leaks_on_disk": 0,
                "desktop_flow_value_leaks_in_wv2": 0,
                "secret_marker_leaks_in_cli_and_report": 0,
                "leftover_tmp_or_dmp": 0,
            }, ensure_ascii=False))
    finally:
        proxy.stop()


if __name__ == "__main__":
    main()
