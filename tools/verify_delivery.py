"""合成样本验证。非零预期在回归测试中可通过，但在交付时必须阻断。"""
from copy import deepcopy
import json
import subprocess
import tempfile
from pathlib import Path

from check_delivery import ROOT, accepts, run


def main():
    exe = ROOT / "target/debug/sheetproof.exe"
    inputs = ROOT / "fixtures/synthetic"
    source = inputs / "m0-02-source.xlsx"
    clean = inputs / "m3-05-exact.xlsx"
    policy = ROOT / "fixtures/policies/t01.json"
    if not run(exe, source, clean, policy):
        raise ValueError("clean report rejected")
    with tempfile.TemporaryDirectory(dir=ROOT) as tmp:
        privacy = Path(tmp) / "privacy.json"
        settings = json.loads(policy.read_text("utf-8"))
        single = Path(tmp) / "count-only.json"
        del settings["statistics"]["verify"]["money"]
        single.write_text(json.dumps(settings), "utf-8")
        if not run(exe, source, clean, single):
            raise ValueError("valid single-metric report rejected")
        settings["statistics"] = "off"
        settings["automation"]["require_statistics"] = False
        privacy.write_text(json.dumps(settings), "utf-8")
        if not run(exe, source, clean, privacy):
            raise ValueError("valid privacy-only report rejected")
    if run(exe, source, inputs / "m0-02-published.xlsx", policy):
        raise ValueError("incomplete report accepted")
    cmd = [exe, "check", "--source", source, "--published", clean, "--policy", policy]
    current = subprocess.run(cmd, capture_output=True, timeout=30, check=True).stdout
    previous = subprocess.run(cmd, capture_output=True, timeout=30, check=True).stdout
    doc = json.loads(current)
    bad = [(0, current, None), (0, current, previous), (0, b"{", b"{")]
    bad.extend((code, current, current) for code in (1, 2, 3, 4, 5, 127, -1))
    for key, value in [("report_version", 2), ("engine_version", "0.0.0"),
                       ("privacy", "matched"), ("statistics", "incomplete"),
                       ("coverage", "unsupported"), ("execution", "partial"),
                       ("decision", "fix"), ("run_id", None), ("extra", "MARKER")]:
        changed = json.dumps({**doc, key: value}).encode()
        bad.append((0, changed, changed))
    duplicate = b'{"exit_code":1,' + current[1:]
    bad.append((0, duplicate, duplicate))
    # 单个数字都在 Schema 范围内，但组合起来不可能是完成核验的选区。
    for role, key, value in [
        ("source", "header_row", 2), ("source", "last_row", 1),
        ("source", "first_column", 2), ("source", "columns", [1, 3]),
        ("published", "first_row", 4), ("published", "last_column", 2),
        ("published", "columns", [1]),
    ]:
        altered = deepcopy(doc)
        altered["scope"][role][key] = value
        changed = json.dumps(altered).encode()
        bad.append((0, changed, changed))
    skipped = deepcopy(doc)
    skipped.update(decision="privacy_only", statistics="not_requested")
    skipped["scope"]["published"] = None
    changed = json.dumps(skipped).encode()
    bad.append((0, changed, changed))
    field = doc["scope"]["fields"][0]
    for fields in [[{**field, "id": 2}], [field, {**field, "id": 2}]]:
        altered = deepcopy(doc)
        altered["scope"]["fields"] = fields
        changed = json.dumps(altered).encode()
        bad.append((0, changed, changed))
    for key in ("report_version", "budget_version", "policy_version"):
        changed = current.replace(f'"{key}":1'.encode(), f'"{key}":1.00000000000000001'.encode())
        if changed == current:
            raise ValueError("version mutation not applied")
        bad.append((0, changed, changed))
    if any(accepts(*case) for case in bad):
        raise ValueError("unsafe report accepted")
    print(f"delivery: 3 clean accepted, 1 incomplete and {len(bad)} mutations blocked")


if __name__ == "__main__":
    main()
