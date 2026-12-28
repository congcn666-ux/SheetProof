"""只读复核已登记合成导出包。运行前先构建 sheetproof-cli。"""
from copy import deepcopy
import hashlib
import json
import re
from pathlib import Path
import subprocess
import tempfile
from xml.etree import ElementTree as ET
from zipfile import ZipFile

from jsonschema import Draft202012Validator

ROOT = Path(__file__).resolve().parents[1]
FIX = ROOT / "fixtures"


def load(path):
    return json.loads(path.read_text("utf-8"))


def require(ok, reason):
    if not ok:
        raise ValueError(reason)


def inspect(path, case, ids):
    """独立读取物理 ZIP、隐藏单元格、缓存直接值、元数据和扩展。"""
    require(hashlib.sha256(path.read_bytes()).hexdigest() == case["sha256"], "unreviewed bytes")
    with ZipFile(path) as z:
        parts = {p: ET.fromstring(z.read(p)) for p in z.namelist()}
        require(len(parts) == len(z.namelist()) == case["parts"], "inventory")
        missing = 0
        for name, tree in parts.items():
            require("thumbnail" not in name.lower(), "thumbnail")
            for node in tree.iter():
                if node.get("TargetMode") == "External":
                    require(name == "xl/pivotCache/_rels/pivotCacheDefinition1.xml.rels"
                            and node.get("Type", "").endswith("/xlPathMissing")
                            and re.fullmatch("工作簿[0-9]+", node.get("Target", "")), "external")
                    missing += 1
                if node.get("refreshedBy"):
                    require(name == "xl/pivotCache/pivotCacheDefinition1.xml"
                            and node.get("refreshedBy") == "作者", "author")
                if node.tag.split("}")[-1] in {"creator", "lastModifiedBy", "Company", "Manager"}:
                    require(not node.text, "metadata")
        require(missing == case["missing_paths"], "missing source paths")
        states = [s.get("state", "visible") for s in parts["xl/workbook.xml"].find("{*}sheets")]
        require(states == case["sheets"], "visibility")
        extensions = [i for i, (p, tree) in enumerate(parts.items(), 1)
                      if p.startswith("xl/pivot") and tree.find(".//{*}extLst") is not None]
        require(extensions == case["extensions"], "pivot extensions")
        string_part = "xl/sharedStrings.xml"
        strings = ["".join(s.itertext()) for s in parts[string_part]]
        record_part = "xl/pivotCache/pivotCacheRecords1.xml"
        marked = set()
        if "cell" in case["evidence"]:
            marked.add(string_part)
            sheet = parts["xl/worksheets/sheet1.xml"]
            cells = [sheet.find(f".//{{*}}c[@r='B{i}']") for i in range(2, 6)]
            require(all(c.get("t") == "s" for c in cells), "shared cell type")
            require([strings[int(c.findtext("{*}v"))] for c in cells] == ids, "hidden values")
        if "record" in case["evidence"]:
            marked.add(record_part)
            records = parts[record_part]
            require([r[1].get("v") for r in records if r[1].tag.endswith("}s")] == ids, "direct values")
            definition = parts["xl/pivotCache/pivotCacheDefinition1.xml"]
            require(definition.get("saveData", "1") == "1" and len(records) == 4, "cache")
        else:
            require(not any(p.startswith("xl/pivot") for p in parts), "unexpected pivot")
            require(all(t.find(".//{*}f") is None for t in parts.values()), "unexpected formula")
        require({p for p in parts if any(i.encode() in z.read(p) for i in ids)} == marked, "literal locations")


def delta(old, new):
    """以操作及证据单位为键。旧命中消失同样需要复查。"""
    changes = set()
    for key in old.keys() | new.keys():
        if key not in new or key not in old:
            changes.add("matrix")
            continue
        a, b = old[key], new[key]
        for unit in a["evidence"].keys() | b["evidence"].keys():
            before = a["evidence"].get(unit, [0, 0])
            after = b["evidence"].get(unit, [0, 0])
            for x, y in zip(before, after, strict=True):
                if x != y:
                    changes.add("added" if y > x else "removed")
        if a["extensions"] != b["extensions"] or a["exit_code"] != b["exit_code"]:
            changes.add("coverage_or_exit")
    return changes


def check(path, policy, validator):
    out = subprocess.run([ROOT / "target/debug/sheetproof.exe", "check",
                          "--source", FIX / "synthetic/m0-02-source.xlsx", "--published", path,
                          "--policy", policy], capture_output=True, timeout=30)
    report = json.loads(out.stdout)
    validator.validate(report)
    groups = report["findings"]["privacy"]
    gaps = report["findings"]["coverage"]
    require(not groups["truncated"] and not gaps["truncated"], "truncation")
    evidence = {}
    for group in groups["items"]:
        require(group["rule"] == "REVIEW-VALUE" and group["field"] == 1, "short value")
        for item in group["evidence"]:
            unit = item["unit"]
            require(unit not in evidence and not item["lower_bound"], "unexpected group")
            evidence[unit] = [item["positions"], item["distinct"]]
    require(all(g["object"] == "extension" for g in gaps["items"]), "object type")
    require(report["coverage"] == ("unsupported" if gaps["items"] else "checked"), "coverage")
    require(report["privacy"] == ("suspected" if evidence else "no_match"), "privacy")
    require(report["statistics"] == "not_requested", "statistics")
    require(out.returncode == report["exit_code"], "exit")
    return dict(evidence=evidence, extensions=[g["part"] for g in gaps["items"]], exit_code=out.returncode)


def main():
    expected = load(FIX / "truth/m4-10-exporters.json")["samples"]
    ids = [r["student_id"] for r in load(FIX / "truth/t12-four-rows.json")["rows"]]
    validator = Draft202012Validator(load(ROOT / "schemas/report-v1.schema.json"))
    policy = load(FIX / "policies/t01.json")
    policy["statistics"] = "off"
    policy["automation"]["require_statistics"] = False
    current = {}
    with tempfile.TemporaryDirectory(dir=ROOT) as tmp:
        rules = Path(tmp) / "policy.json"
        rules.write_text(json.dumps(policy), "utf-8")
        for name, case in expected.items():
            path = FIX / "synthetic" / case["file"]
            inspect(path, case, ids)
            current[name] = check(path, rules, validator)
    require(not delta(expected, current), "unexpected exporter change")
    for reason in ["added", "removed", "coverage_or_exit"]:
        simulated = deepcopy(current)
        if reason == "added":
            simulated["values"]["evidence"]["cell"] = [1, 1]
        elif reason == "removed":
            del simulated["deleted"]["evidence"]["record"]
        else:
            simulated["hidden"]["extensions"].append(18)
        require(delta(expected, simulated) == {reason}, "missed " + reason)
    print("Excel: 3 reviewed packages, 3 simulated changes detected")


if __name__ == "__main__":
    main()
