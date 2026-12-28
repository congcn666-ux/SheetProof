"""M0-06 独立复核：基线字节不变、每个样本只变一个因素、按预期分类。

只使用标准库，不依赖 Rust 引擎。分类逻辑是一个刻意写得很朴素的参照实现。
"""
import hashlib
import json
import posixpath
import sys
import zipfile
import xml.etree.ElementTree as ET
from pathlib import Path

M = "{http://schemas.openxmlformats.org/spreadsheetml/2006/main}"
R = "{http://schemas.openxmlformats.org/officeDocument/2006/relationships}"
ROOT = Path(__file__).resolve().parent.parent
SYN = ROOT / "fixtures" / "synthetic"


def physical(path):
    z = zipfile.ZipFile(path)
    return z, [i.filename for i in z.infolist()]


def rel_map(z, part):
    d, f = posixpath.split(part)
    rp = posixpath.join(d, "_rels", f + ".rels")
    try:
        data = z.read(rp)
    except KeyError:
        return {}
    out = {}
    for e in ET.fromstring(data):
        t = e.get("Target")
        out[e.get("Id")] = (e.get("Type").rsplit("/", 1)[-1], posixpath.normpath(posixpath.join(d, t)))
    return out


def classify(path, budget):
    z, names = physical(path)
    if len(names) != len(set(names)):
        return "reject", {}
    if any(i.file_size > budget for i in z.infolist()):
        return "budget_exceeded", {}
    wb = rel_map(z, "_rels/.rels") if False else None
    pkg = ET.fromstring(z.read("_rels/.rels"))
    wb_part = [e.get("Target") for e in pkg if e.get("Type").endswith("/officeDocument")][0]
    wb_rels = rel_map(z, wb_part)
    wbx = ET.fromstring(z.read(wb_part))
    caches = [wb_rels[pc.get(R + "id")][1] for pc in wbx.find(M + "pivotCaches")]
    stats = {"caches": len(caches), "dict": [], "records": 0, "refs": {}}
    partial = False
    for dpart in caches:
        d = ET.fromstring(z.read(dpart))
        fields = [[c.get("v") for c in cf.find(M + "sharedItems")] for cf in d.find(M + "cacheFields")]
        stats["dict"] = sorted({v for f in fields for v in f if v.startswith("S")})
        rid = d.get(R + "id")
        rr = rel_map(z, dpart)
        if rid not in rr:
            partial = True
            continue
        recs = ET.fromstring(z.read(rr[rid][1]))
        for r in recs:
            stats["records"] += 1
            for fi, v in enumerate(r):
                if v.tag == M + "x":
                    idx = int(v.get("v"))
                    if idx >= len(fields[fi]):
                        partial = True
                    elif fields[fi][idx].startswith("S"):
                        k = fields[fi][idx]
                        stats["refs"][k] = stats["refs"].get(k, 0) + 1
    stats["pivot_tables"] = sum(1 for n in names if n.startswith("xl/pivotTables/pivotTable") and n.endswith(".xml"))
    return ("partial" if partial else "ok"), stats


def main():
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(encoding="utf-8")
    truth = json.loads((ROOT / "fixtures/truth/m0-06-abnormal.json").read_text(encoding="utf-8-sig"))
    budget = truth["budget_probe"]["max_part_uncompressed_bytes"]
    base_path = SYN / truth["baseline"]["file"]
    bad = 0
    sha = hashlib.sha256(base_path.read_bytes()).hexdigest()
    if sha != truth["baseline"]["sha256"]:
        print("FAIL 基线字节已变化", sha)
        bad += 1
    else:
        print("OK   基线 sha256 不变")
    bz = zipfile.ZipFile(base_path)
    bdata = {n: bz.read(n) for n in bz.namelist()}
    _, base_stats = classify(base_path, 1 << 40)
    for name, exp in truth["samples"].items():
        path = SYN / name
        z, names = physical(path)
        problems = []
        dups = sorted({n for n in names if names.count(n) > 1})
        if dups != sorted(exp.get("duplicate_entries", [])):
            problems.append(f"重复条目 {dups}")
        # 变化部件
        sdata = {}
        for n in sorted(set(names)):
            sdata[n] = z.read(n) if n not in dups else b"<dup>"
        added = sorted(set(sdata) - set(bdata))
        removed = sorted(set(bdata) - set(sdata))
        changed = sorted(n for n in set(sdata) & set(bdata) if sdata[n] != bdata[n] and n not in dups)
        if added != sorted(exp["added_parts"]):
            problems.append(f"新增部件 {added}")
        if removed != sorted(exp.get("removed_parts", [])):
            problems.append(f"移除部件 {removed}")
        if changed != sorted(exp["changed_parts"]):
            problems.append(f"改动部件 {changed}")
        verdict, stats = classify(path, budget)
        if verdict == "ok" and stats == base_stats:
            verdict = "semantic_unchanged"
        if verdict != exp["expected"]:
            problems.append(f"分类 {verdict}，期望 {exp['expected']}")
        if problems:
            bad += 1
            print("FAIL", name)
            for p in problems:
                print("  -", p)
        else:
            print("OK  ", name, "->", verdict)
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
