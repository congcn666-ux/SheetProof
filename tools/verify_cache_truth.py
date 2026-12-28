"""用独立脚本对照缓存边界真值（M0-05）。

读取 fixtures/truth/m0-05-cache-boundaries.json，按真值中的 forbidden_values 对每个样本重新统计。
只用标准库，与 Rust 引擎互不共享代码。
"""
import json
import sys
import zipfile
import xml.etree.ElementTree as ET
from pathlib import Path

M = "{http://schemas.openxmlformats.org/spreadsheetml/2006/main}"
ROOT = Path(__file__).resolve().parent.parent


def stats(path, forbidden):
    z = zipfile.ZipFile(path)
    names = z.namelist()
    d = ET.fromstring(z.read("xl/pivotCache/pivotCacheDefinition1.xml"))
    fields = []
    for cf in d.find(M + "cacheFields"):
        si = cf.find(M + "sharedItems")
        fields.append([c.get("v") for c in si])
    out = {
        "pivot_tables": sum(1 for n in names if n.startswith("xl/pivotTables/pivotTable") and n.endswith(".xml")),
        "caches": sum(1 for n in names if n.startswith("xl/pivotCache/pivotCacheDefinition") and n.endswith(".xml")),
        "dictionary_forbidden": sorted({v for f in fields for v in f if v in forbidden}),
    }
    refs = {}
    direct = []
    missing = 0
    records = 0
    touching = 0
    if "xl/pivotCache/pivotCacheRecords1.xml" in names:
        rec = ET.fromstring(z.read("xl/pivotCache/pivotCacheRecords1.xml"))
        for r in rec:
            records += 1
            hit = False
            for fi, v in enumerate(r):
                tag = v.tag.replace(M, "")
                if tag == "x":
                    val = fields[fi][int(v.get("v"))]
                    if val in forbidden:
                        refs[val] = refs.get(val, 0) + 1
                        hit = True
                elif tag == "s":
                    if v.get("v") in forbidden:
                        direct.append(v.get("v"))
                        hit = True
                elif tag == "m":
                    missing += 1
            touching += hit
    out["records"] = records
    out["records_referencing_forbidden"] = touching
    out["distinct_forbidden_in_records"] = sorted(refs)
    out["reference_counts"] = dict(sorted(refs.items()))
    out["direct_forbidden_occurrences"] = len(direct)
    out["missing_cells"] = missing
    out["dictionary_only_forbidden"] = sorted(set(out["dictionary_forbidden"]) - set(refs) - set(direct))
    out["high_risk_expected"] = bool(out["dictionary_forbidden"] or refs or direct)
    return out


def main():
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(encoding="utf-8")
    truth_path = Path(sys.argv[1]) if len(sys.argv) > 1 else ROOT / "fixtures/truth/m0-05-cache-boundaries.json"
    truth = json.loads(truth_path.read_text(encoding="utf-8-sig"))
    forbidden = set(truth["forbidden_values"])
    bad = 0
    for name, exp in truth["samples"].items():
        got = stats(ROOT / "fixtures/synthetic" / name, forbidden)
        diffs = [f"{k}: 期望 {exp[k]!r} 实际 {got[k]!r}" for k in got if k in exp and exp[k] != got[k]]
        if diffs:
            bad += 1
            print("FAIL", name)
            for d in diffs:
                print("  -", d)
        else:
            print("OK  ", name)
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
