"""用 jsonschema==4.25.1 复核 Rust 合成报告及逐层插入的违规字段。"""
import json
import os
from pathlib import Path
import subprocess
import tempfile

from jsonschema import Draft202012Validator

ROOT = Path(__file__).resolve().parents[1]


def objects(value):
    if isinstance(value, dict):
        yield value
        for child in value.values():
            yield from objects(child)
    elif isinstance(value, list):
        for child in value:
            yield from objects(child)


def main():
    schema = json.loads((ROOT / "schemas/report-v1.schema.json").read_text("utf-8"))
    Draft202012Validator.check_schema(schema)
    validator = Draft202012Validator(schema)
    with tempfile.TemporaryDirectory(dir=ROOT) as tmp:
        subprocess.run(["cargo", "test", "--locked", "--offline", "--test", "safe"],
                       env=dict(os.environ, SHEETPROOF_SCHEMA_CASES=tmp), cwd=ROOT, check=True)
        reports = [json.loads(p.read_bytes()) for p in Path(tmp).glob("*.json")]
    if {r["exit_code"] for r in reports} != set(range(6)):
        raise ValueError("missing exit code")
    rejected = 0
    for report in reports:
        validator.validate(report)
        for obj in objects(report):
            obj["extra"] = "SECRET"
            if validator.is_valid(report):
                raise ValueError("unexpected property accepted")
            del obj["extra"]
            rejected += 1
        for key, fake in [("report_version", 2), ("run_id", "SECRET"), ("reasons", ["SECRET"]),
                          ("scope", {}), ("execution", "failed" if not report["exit_code"] else "SECRET"),
                          ("exit_code", 0 if report["exit_code"] else 4)]:
            if validator.is_valid({**report, key: fake}):
                raise ValueError(f"invalid {key} accepted")
            rejected += 1
    print(f"report-v1: {len(reports)} accepted, {rejected} rejected")


if __name__ == "__main__":
    main()
