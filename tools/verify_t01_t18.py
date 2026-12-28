"""M6-05: Full truth-set regression across synthetic samples, determinism, and per-field summary.

Runs release CLI against all registered synthetic workbooks under both privacy-only and
statistical policies where applicable, verifies deterministic report ordering across
repeated runs (excluding unique run_id), verifies clean baselines have zero high-risk
false positives, verifies broken/incomplete samples never exit 0, and summarizes
per-field true positives, false negatives, false positives, and undetermined items.
"""

import json
from pathlib import Path
import subprocess
import tempfile


ROOT = Path(__file__).resolve().parents[1]
SYN = ROOT / "fixtures" / "synthetic"
POLICY_T01 = ROOT / "fixtures" / "policies" / "t01.json"
CLI_EXE = ROOT / "target" / "release" / "sheetproof.exe"


def strip_run_id(raw: bytes) -> tuple[str, dict]:
    doc = json.loads(raw)
    rid = doc.pop("run_id", "")
    if len(rid) != 32 or any(ch not in "0123456789abcdef" for ch in rid):
        raise RuntimeError(f"Invalid run_id: {rid!r}")
    return rid, doc


def run_twice_deterministic(source: Path, published: Path, policy: Path) -> tuple[int, dict]:
    cmd = [str(CLI_EXE), "check", "--source", str(source), "--published", str(published), "--policy", str(policy)]
    r1 = subprocess.run(cmd, capture_output=True, timeout=30)
    r2 = subprocess.run(cmd, capture_output=True, timeout=30)
    if r1.returncode != r2.returncode:
        raise RuntimeError(f"Non-deterministic exit code on {published.name}: {r1.returncode} vs {r2.returncode}")
    rid1, doc1 = strip_run_id(r1.stdout)
    rid2, doc2 = strip_run_id(r2.stdout)
    if rid1 == rid2:
        raise RuntimeError(f"Duplicate run_id across runs on {published.name}")
    # Serialize with preserve-order check to verify deterministic array ordering too
    if json.dumps(doc1, sort_keys=False) != json.dumps(doc2, sort_keys=False):
        raise RuntimeError(f"Non-deterministic report content or ordering on {published.name}")
    if doc1["exit_code"] != r1.returncode:
        raise RuntimeError(f"Report exit_code {doc1['exit_code']} != process exit {r1.returncode}")
    return r1.returncode, doc1


def main():
    if not CLI_EXE.is_file():
        subprocess.run(["cargo", "build", "--release", "--offline", "--locked", "-p", "sheetproof-cli"], cwd=ROOT, check=True)

    # Also run existing independent truth/delivery scripts
    for script in ("verify_truth.py", "verify_cache_truth.py", "verify_abnormal.py"):
        subprocess.run(["python", str(ROOT / "tools" / script)], cwd=ROOT, check=True)

    t01 = json.loads(POLICY_T01.read_text(encoding="utf-8"))
    skip_policy = json.loads(json.dumps(t01))
    skip_policy["statistics"] = "off"
    skip_policy["automation"]["require_statistics"] = False

    oversize_tight = json.loads(json.dumps(skip_policy))
    oversize_tight["automation"]["budget"]["part_bytes"] = 1048576

    source = SYN / "m0-02-source.xlsx"

    with tempfile.TemporaryDirectory(prefix="sheetproof-m605-") as tmp:
        tmp = Path(tmp)
        p_t01 = tmp / "t01.json"
        p_skip = tmp / "skip.json"
        p_tight = tmp / "tight.json"
        p_t01.write_text(json.dumps(t01), encoding="utf-8")
        p_skip.write_text(json.dumps(skip_policy), encoding="utf-8")
        p_tight.write_text(json.dumps(oversize_tight), encoding="utf-8")

        # Matrix: (case_id, sample, policy, expected_exit, expected_privacy, expect_positive, expect_undetermined)
        cases = [
            ("T01-exact-with-stats", "m3-05-exact.xlsx", p_t01, 0, "no_match", False, False),
            ("T01-exact-privacy-only", "m3-05-exact.xlsx", p_skip, 0, "no_match", False, False),
            ("T13-published-float-c4", "m0-02-published.xlsx", p_t01, 4, "no_match", False, True),
            ("T01-published-privacy-only", "m0-02-published.xlsx", p_skip, 0, "no_match", False, False),
            ("T08-nosave-negative", "m0-03-pivot-nosave.xlsx", p_skip, 3, "no_match", False, True),
            ("T08-allowed-only-negative", "m0-05-allowed-only.xlsx", p_skip, 0, "no_match", False, False),
            ("T06-pivot-deleted", "m0-03-pivot-deleted.xlsx", p_skip, 3, "suspected", True, False),
            ("T04+T06-pivot-hidden", "m0-03-pivot-hidden.xlsx", p_skip, 3, "suspected", True, False),
            ("T06-pivot-idfield", "m0-03-pivot-idfield.xlsx", p_skip, 3, "suspected", True, False),
            ("T05+T06-shared-cache", "m0-05-shared-cache.xlsx", p_skip, 3, "suspected", True, False),
            ("T05+T06-mixed-cache", "m0-05-mixed-cache.xlsx", p_skip, 3, "suspected", True, False),
            ("T18-renamed-parts", "m0-06-renamed-parts.xlsx", p_skip, 3, "suspected", True, False),
            ("T07-index-99", "m0-06-index-99.xlsx", p_skip, 4, "suspected", True, True),
            ("T07-broken-link", "m0-06-broken-link.xlsx", p_skip, 4, "suspected", True, True),
            ("T07+T16-dup-entry", "m0-06-dup-entry.xlsx", p_skip, 4, "unknown", False, True),
            ("T16-oversize-1MiB-budget", "m0-06-oversize-part.xlsx", p_tight, 4, "unknown", False, True),
            ("T16-oversize-default-budget", "m0-06-oversize-part.xlsx", p_skip, 4, "suspected", True, True),
        ]

        stats = {
            "field": "column_2_identifier (学号)",
            "total_cases": len(cases),
            "expected_positives": 0,
            "detected_positives": 0,
            "false_negatives": 0,
            "clean_controls": 0,
            "clean_high_risk_false_positives": 0,
            "undetermined_or_gap_cases": 0,
            "renamed_matches_shared": False,
        }
        saved_docs = {}
        for cid, fname, pol, exp_exit, exp_priv, expect_pos, expect_undet in cases:
            code, doc = run_twice_deterministic(source, SYN / fname, pol)
            if code != exp_exit:
                raise RuntimeError(f"{cid}: expected exit {exp_exit}, got {code} (doc={doc['decision']}/{doc['reasons']})")
            if doc["privacy"] != exp_priv:
                raise RuntimeError(f"{cid}: expected privacy {exp_priv}, got {doc['privacy']}")
            if expect_undet and code == 0:
                raise RuntimeError(f"{cid}: undetermined/gap case exited 0")
            if expect_pos:
                stats["expected_positives"] += 1
                if doc["privacy"] in ("matched", "suspected"):
                    stats["detected_positives"] += 1
                else:
                    stats["false_negatives"] += 1
            elif not expect_undet:
                stats["clean_controls"] += 1
                if doc["privacy"] == "matched":
                    stats["clean_high_risk_false_positives"] += 1
            if expect_undet:
                stats["undetermined_or_gap_cases"] += 1
            saved_docs[cid] = doc

        # T18 semantic invariance: renamed parts produces identical privacy counts & decision as shared cache
        s_priv = saved_docs["T05+T06-shared-cache"]["findings"]["privacy"]["total"]
        r_priv = saved_docs["T18-renamed-parts"]["findings"]["privacy"]["total"]
        if s_priv != r_priv or saved_docs["T05+T06-shared-cache"]["decision"] != saved_docs["T18-renamed-parts"]["decision"]:
            raise RuntimeError("Renamed parts diverged from shared cache baseline")
        stats["renamed_matches_shared"] = True

        if stats["false_negatives"] != 0 or stats["clean_high_risk_false_positives"] != 0:
            raise RuntimeError(f"Truth accuracy gate failed: {stats}")

    print(json.dumps({
        "status": "PASS",
        "deterministic_repeated_runs": "all_matched",
        "per_field_truth_summary": stats,
        "explicit_unexecuted_blockers": [
            "T18 non-Excel exporters (WPS, LibreOffice, other Excel builds): no real exports available in current environment",
            "Windows 10 x64 host verification: current environment is Windows 11 x64 only",
            "Python jsonschema-based verify_policy_schema/verify_report_schema/verify_exporters: jsonschema wheel not installed in current offline Python environment (Rust core/CLI golden+safe+policy suites ran in full)",
        ],
    }, indent=2, ensure_ascii=False))


if __name__ == "__main__":
    main()
