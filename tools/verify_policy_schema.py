"""独立验证合成规则的结构。使用 jsonschema==4.25.1，跨字段与工作簿语义由 Rust 复核。"""
import json
from copy import deepcopy
from pathlib import Path

from jsonschema import Draft202012Validator

ROOT = Path(__file__).resolve().parents[1]


def read(name):
    return json.loads((ROOT / name).read_text(encoding="utf-8"))


def main():
    schema = read("schemas/policy-v1.schema.json")
    Draft202012Validator.check_schema(schema)
    validator = Draft202012Validator(schema)
    sample = read("fixtures/policies/t01.json")
    validator.validate(sample)
    off = deepcopy(sample)
    off["statistics"] = "off"
    assert not validator.is_valid(off)
    off["automation"]["require_statistics"] = False
    validator.validate(off)
    cases = [
        ("policy_version", 2), ("normalization_version", 0),
        ("automation.require_statistics", "yes"), ("automation.privacy", "skip"),
        ("automation.budget", {"version": 1, "entries": 10001}),
        ("automation.budget", {"version": 1, "timeout_seconds": 0}),
        ("prohibited", []), ("source.unknown", 1), ("source.data", "A2:Z"),
        ("statistics.verify.monye", {}), ("statistics.verify.money", None),
        ("statistics.verify.count.mode", {"distinct": 0}),
        ("statistics.verify.published.header_row", 0),
    ]
    for path, value in cases:
        doc = deepcopy(sample)
        obj = doc
        *parts, field = path.split(".")
        for key in parts:
            obj = obj[key]
        obj[field] = value
        assert not validator.is_valid(doc), path
    print(f"OK  policy v1, 2 valid and {len(cases) + 1} rejected")


if __name__ == "__main__":
    main()
