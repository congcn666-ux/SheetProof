"""M6-04: Measure release CLI end-to-end performance, peak working set, and cancellation latency.

Constructs 100k-row x 12-column source workbooks (3 prohibited fields, 100 groups) and
published workbooks with 100 group rows + 100k pivot cache records across three
distributions: high_dup, all_unique, and long_text.
"""

import argparse
import ctypes as c
from ctypes import wintypes as w
import json
import math
import os
from pathlib import Path
import platform
import subprocess
import tempfile
import time
import zipfile


ROOT = Path(__file__).resolve().parents[1]
CLI_EXE = ROOT / "target" / "release" / "sheetproof.exe"

psapi = c.WinDLL("psapi", use_last_error=True)
kernel32 = c.WinDLL("kernel32", use_last_error=True)


class PROCESS_MEMORY_COUNTERS(c.Structure):
    _fields_ = [
        ("cb", w.DWORD),
        ("PageFaultCount", w.DWORD),
        ("PeakWorkingSetSize", c.c_size_t),
        ("WorkingSetSize", c.c_size_t),
        ("QuotaPeakPagedPoolUsage", c.c_size_t),
        ("QuotaPagedPoolUsage", c.c_size_t),
        ("QuotaPeakNonPagedPoolUsage", c.c_size_t),
        ("QuotaNonPagedPoolUsage", c.c_size_t),
        ("PagefileUsage", c.c_size_t),
        ("PeakPagefileUsage", c.c_size_t),
    ]


def percentile(values: list[float], p: float) -> float:
    ordered = sorted(values)
    idx = max(0, min(len(ordered) - 1, math.ceil(p * len(ordered)) - 1))
    return ordered[idx]


def run_measured(cmd: list[str]) -> tuple[int, float, int, str]:
    """Run command and return (exit_code, elapsed_seconds, peak_working_set_bytes, diagnostic)."""
    t0 = time.perf_counter()
    proc = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    try:
        out, err = proc.communicate()
        rc = proc.returncode
        elapsed = time.perf_counter() - t0
        counters = PROCESS_MEMORY_COUNTERS()
        counters.cb = c.sizeof(PROCESS_MEMORY_COUNTERS)
        peak = 0
        if psapi.GetProcessMemoryInfo(w.HANDLE(proc._handle), c.byref(counters), counters.cb):
            peak = int(counters.PeakWorkingSetSize)
        diag = err.decode("utf-8", errors="replace").strip()
        if rc != 0 and not diag:
            diag = out.decode("utf-8", errors="replace")[:400]
        return rc, elapsed, peak, diag
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait()


def run_cancel_measured(cmd: list[str], delay_s: float = 0.15) -> tuple[int, float]:
    """Launch CLI in its own process group, send CTRL_BREAK_EVENT during scan, measure stop latency."""
    proc = subprocess.Popen(
        cmd,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        creationflags=subprocess.CREATE_NEW_PROCESS_GROUP,
    )
    try:
        time.sleep(delay_s)
        if proc.poll() is not None:
            return proc.returncode, 0.0
        t_cancel = time.perf_counter()
        kernel32.GenerateConsoleCtrlEvent(1, w.DWORD(proc.pid))  # CTRL_BREAK_EVENT
        rc = proc.wait(timeout=15)
        latency = time.perf_counter() - t_cancel
        return rc, latency
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait()


def build_dataset(out_dir: Path, dist: str, rows: int = 100_000, groups: int = 100):
    """Build 100k x 12 source workbook, 100-group + 100k pivot cache published workbook, and policy."""
    src_path = out_dir / f"{dist}-source.xlsx"
    pub_path = out_dir / f"{dist}-published.xlsx"
    pol_path = out_dir / f"{dist}-policy.json"

    # Build source workbook (12 columns: A=学院, B=学号, C=姓名, D=手机号, E=金额, F..L=辅助列)
    pad = "X" * 64 if dist == "long_text" else "M"
    group_counts = [0] * groups
    group_amounts = [0] * groups
    group_distinct = [set() for _ in range(groups)]
    global_ids = set()

    src_lines = [
        '<?xml version="1.0" encoding="UTF-8"?>'
        '<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>',
        '<row r="1">'
        '<c t="str"><v>学院</v></c><c t="str"><v>学号</v></c><c t="str"><v>姓名</v></c>'
        '<c t="str"><v>手机号</v></c><c t="str"><v>金额</v></c>'
        '<c t="str"><v>年级</v></c><c t="str"><v>专业</v></c><c t="str"><v>班级</v></c>'
        '<c t="str"><v>批次</v></c><c t="str"><v>等级</v></c><c t="str"><v>学期</v></c>'
        '<c t="str"><v>备注</v></c></row>',
    ]
    append = src_lines.append
    for i in range(rows):
        g = i % groups
        if dist == "high_dup":
            uid = i % 2000
            sid = f"2026{uid:06d}"
            sname = f"测试姓名{uid:04d}"
            phone = f"1390000{uid:04d}"
        elif dist == "all_unique":
            sid = f"2026{i:06d}"
            sname = f"唯一学生{i:06d}"
            phone = f"138{i:08d}"
        else:  # long_text
            uid = i % 10000
            sid = f"2026LONGID{uid:06d}_{'A' * 32}"
            sname = f"长文本测试姓名_{uid:05d}_{'B' * 24}"
            phone = f"137{uid:08d}"
        amt = 100 + (i % 5) * 10
        group_counts[g] += 1
        group_amounts[g] += amt
        group_distinct[g].add(sid)
        global_ids.add(sid)
        r = i + 2
        append(
            f'<row r="{r}">'
            f'<c t="str"><v>学院{g:03d}</v></c>'
            f'<c t="str"><v>{sid}</v></c>'
            f'<c t="str"><v>{sname}</v></c>'
            f'<c t="str"><v>{phone}</v></c>'
            f'<c><v>{amt}</v></c>'
            f'<c t="str"><v>2026</v></c><c t="str"><v>P{g:02d}</v></c>'
            f'<c t="str"><v>C{i % 10}</v></c><c t="str"><v>第一批</v></c>'
            f'<c t="str"><v>一等</v></c><c t="str"><v>春季</v></c>'
            f'<c t="str"><v>{pad}</v></c></row>'
        )
    append("</sheetData></worksheet>")

    with zipfile.ZipFile(src_path, "w", compression=zipfile.ZIP_DEFLATED) as zf:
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
            '<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" '
            'xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">'
            '<sheets><sheet name="获奖明细" sheetId="1" r:id="rId1"/></sheets></workbook>',
        )
        zf.writestr(
            "xl/_rels/workbook.xml.rels",
            '<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
            '<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>'
            "</Relationships>",
        )
        zf.writestr("xl/worksheets/sheet1.xml", "".join(src_lines))

    # Build published workbook: 100 exact summary rows + total row + pivot cache with 100k records
    pub_sheet = [
        '<?xml version="1.0" encoding="UTF-8"?>'
        '<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>',
        '<row r="1"><c t="str"><v>院系</v></c><c t="str"><v>人数</v></c><c t="str"><v>发放金额</v></c></row>',
    ]
    for g in range(groups):
        pub_sheet.append(
            f'<row r="{g + 2}"><c t="str"><v>学院{g:03d}</v></c>'
            f'<c><v>{len(group_distinct[g])}</v></c><c><v>{group_amounts[g]}</v></c></row>'
        )
    total_row = groups + 2
    pub_sheet.append(
        f'<row r="{total_row}"><c t="str"><v>合计</v></c>'
        f'<c><v>{len(global_ids)}</v></c><c><v>{sum(group_amounts)}</v></c></row>'
    )
    pub_sheet.append("</sheetData></worksheet>")

    # Pivot cache definition (dictionary of 100 groups + safe labels, plus 100k cache records)
    dict_items = "".join(f'<s v="学院{g:03d}"/>' for g in range(groups))
    cache_def = (
        '<?xml version="1.0" encoding="UTF-8"?>'
        f'<pivotCacheDefinition xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" '
        f'xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" '
        f'r:id="rId1" saveData="1" recordCount="{rows}">'
        '<cacheSource type="worksheet"/>'
        '<cacheFields count="2">'
        f'<cacheField name="院系"><sharedItems count="{groups}">{dict_items}</sharedItems></cacheField>'
        '<cacheField name="说明"><sharedItems count="0"/></cacheField>'
        '</cacheFields></pivotCacheDefinition>'
    )
    rec_lines = [
        '<?xml version="1.0" encoding="UTF-8"?>'
        f'<pivotCacheRecords xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" count="{rows}">'
    ]
    rec_append = rec_lines.append
    rec_tag = f'<s v="公开汇总_{pad}"/>' if dist == "long_text" else '<s v="公开汇总"/>'
    for i in range(rows):
        rec_append(f'<r><x v="{i % groups}"/>{rec_tag}</r>')
    rec_append("</pivotCacheRecords>")

    pivot_table = (
        '<?xml version="1.0" encoding="UTF-8"?>'
        '<pivotTableDefinition xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" '
        'name="透视表1" cacheId="1"><location ref="E1:F101"/></pivotTableDefinition>'
    )

    with zipfile.ZipFile(pub_path, "w", compression=zipfile.ZIP_DEFLATED) as zf:
        zf.writestr(
            "[Content_Types].xml",
            '<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
            '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
            '<Default Extension="xml" ContentType="application/xml"/>'
            '<Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>'
            '<Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>'
            '<Override PartName="/xl/pivotTables/pivotTable1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.pivotTable+xml"/>'
            '<Override PartName="/xl/pivotCache/pivotCacheDefinition1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.pivotCacheDefinition+xml"/>'
            '<Override PartName="/xl/pivotCache/pivotCacheRecords1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.pivotCacheRecords+xml"/>'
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
            '<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" '
            'xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">'
            '<sheets><sheet name="公示" sheetId="1" r:id="rId1"/></sheets>'
            '<pivotCaches><pivotCache cacheId="1" r:id="rId2"/></pivotCaches></workbook>',
        )
        zf.writestr(
            "xl/_rels/workbook.xml.rels",
            '<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
            '<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>'
            '<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/pivotCacheDefinition" Target="pivotCache/pivotCacheDefinition1.xml"/>'
            "</Relationships>",
        )
        zf.writestr("xl/worksheets/sheet1.xml", "".join(pub_sheet))
        zf.writestr(
            "xl/worksheets/_rels/sheet1.xml.rels",
            '<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
            '<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/pivotTable" Target="../pivotTables/pivotTable1.xml"/>'
            "</Relationships>",
        )
        zf.writestr("xl/pivotTables/pivotTable1.xml", pivot_table)
        zf.writestr(
            "xl/pivotTables/_rels/pivotTable1.xml.rels",
            '<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
            '<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/pivotCacheDefinition" Target="../pivotCache/pivotCacheDefinition1.xml"/>'
            "</Relationships>",
        )
        zf.writestr("xl/pivotCache/pivotCacheDefinition1.xml", cache_def)
        zf.writestr(
            "xl/pivotCache/_rels/pivotCacheDefinition1.xml.rels",
            '<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
            '<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/pivotCacheRecords" Target="pivotCacheRecords1.xml"/>'
            "</Relationships>",
        )
        zf.writestr("xl/pivotCache/pivotCacheRecords1.xml", "".join(rec_lines))

    policy_doc = {
        "policy_version": 1,
        "normalization_version": 1,
        "source": {
            "sheet_order": 1, "sheet_id": 1, "sheet_name": "获奖明细",
            "state": "visible", "header_row": 1,
            "headers": [
                {"column": 1, "title": "学院"},
                {"column": 2, "title": "学号"},
                {"column": 3, "title": "姓名"},
                {"column": 4, "title": "手机号"},
                {"column": 5, "title": "金额"},
                {"column": 6, "title": "年级"},
                {"column": 7, "title": "专业"},
                {"column": 8, "title": "班级"},
                {"column": 9, "title": "批次"},
                {"column": 10, "title": "等级"},
                {"column": 11, "title": "学期"},
                {"column": 12, "title": "备注"},
            ],
            "data": f"A2:L{rows + 1}",
        },
        "prohibited": [
            {"column": 2, "semantic": "identifier", "matching": "semantic_v1", "exclude": []},
            {"column": 3, "semantic": "name", "matching": "semantic_v1", "exclude": []},
            {"column": 4, "semantic": "phone", "matching": "semantic_v1", "exclude": []},
        ],
        "statistics": {
            "verify": {
                "published": {
                    "sheet_order": 1, "sheet_id": 1, "sheet_name": "公示",
                    "state": "visible", "header_row": 1,
                    "headers": [
                        {"column": 1, "title": "院系"},
                        {"column": 2, "title": "人数"},
                        {"column": 3, "title": "发放金额"},
                    ],
                    "data": f"A2:C{groups + 1}",
                },
                "source_group": 1, "published_group": 1, "group_mode": "exact", "exclude_hidden": False,
                "count": {"mode": {"distinct": 2}, "published": 2},
                "money": {"source": 5, "published": 3, "source_unit": "yuan", "published_unit": "yuan"},
                "total": {"row": total_row, "mode": "global_distinct"},
            }
        },
        "automation": {
            "require_statistics": True, "privacy": "all_supported",
            "report": "safe_summary", "budget": {"version": 1},
        },
    }
    pol_path.write_text(json.dumps(policy_doc), encoding="utf-8")
    return {
        "source": src_path,
        "published": pub_path,
        "policy": pol_path,
        "source_bytes": src_path.stat().st_size,
        "published_bytes": pub_path.stat().st_size,
        "distinct_ids": len(global_ids),
    }


def main():
    parser = argparse.ArgumentParser(description="M6-04 performance and cancellation benchmark.")
    parser.add_argument("--runs", type=int, default=20, help="Hot runs per distribution (plus 1 cold run).")
    parser.add_argument("--cancel-runs", type=int, default=20, help="Cancellation latency samples.")
    args = parser.parse_args()

    if not CLI_EXE.is_file():
        subprocess.run(["cargo", "build", "--release", "--offline", "--locked", "-p", "sheetproof-cli"], cwd=ROOT, check=True)

    rustc = subprocess.check_output(["rustc", "--version"], cwd=ROOT, text=True).strip()
    git_sha = subprocess.check_output(["git", "rev-parse", "--short", "HEAD"], cwd=ROOT, text=True).strip()
    results = {
        "os": platform.platform(),
        "cpu_count": os.cpu_count(),
        "rustc": rustc,
        "git_sha": git_sha,
        "hot_runs_per_group": args.runs,
        "distributions": {},
    }

    with tempfile.TemporaryDirectory(prefix="sheetproof-m604-") as tmp:
        tmp = Path(tmp)
        for dist in ("high_dup", "all_unique", "long_text"):
            ds = build_dataset(tmp, dist)
            cmd = [
                str(CLI_EXE), "check",
                "--source", str(ds["source"]),
                "--published", str(ds["published"]),
                "--policy", str(ds["policy"]),
            ]
            # Cold run (1st run)
            cold_rc, cold_s, cold_mem, cold_err = run_measured(cmd)
            if cold_rc != 0:
                raise RuntimeError(f"{dist} cold run exited with {cold_rc}: {cold_err}")
            hot_times = []
            hot_mems = []
            for _ in range(args.runs):
                rc, elapsed, peak, err = run_measured(cmd)
                if rc != 0:
                    raise RuntimeError(f"{dist} hot run exited with {rc}: {err}")
                hot_times.append(elapsed)
                hot_mems.append(peak)
            results["distributions"][dist] = {
                "source_mib": round(ds["source_bytes"] / (1024 * 1024), 2),
                "published_mib": round(ds["published_bytes"] / (1024 * 1024), 2),
                "distinct_ids": ds["distinct_ids"],
                "cold_s": round(cold_s, 3),
                "cold_peak_mib": round(cold_mem / (1024 * 1024), 2),
                "hot_p50_s": round(percentile(hot_times, 0.50), 3),
                "hot_p95_s": round(percentile(hot_times, 0.95), 3),
                "hot_max_s": round(max(hot_times), 3),
                "peak_working_set_p95_mib": round(percentile(hot_mems, 0.95) / (1024 * 1024), 2),
                "peak_working_set_max_mib": round(max(hot_mems) / (1024 * 1024), 2),
            }

            if dist == "all_unique":
                # Measure cancellation latency on the heaviest workload
                cancel_latencies = []
                cancelled_count = 0
                for _ in range(args.cancel_runs):
                    rc, lat = run_cancel_measured(cmd, delay_s=0.15)
                    if rc == 5:
                        cancelled_count += 1
                        cancel_latencies.append(lat)
                results["cancellation"] = {
                    "attempts": args.cancel_runs,
                    "cancelled_exit_5": cancelled_count,
                    "p50_s": round(percentile(cancel_latencies, 0.50), 3) if cancel_latencies else None,
                    "p95_s": round(percentile(cancel_latencies, 0.95), 3) if cancel_latencies else None,
                    "max_s": round(max(cancel_latencies), 3) if cancel_latencies else None,
                }

    print(json.dumps(results, indent=2, ensure_ascii=False))


if __name__ == "__main__":
    main()
