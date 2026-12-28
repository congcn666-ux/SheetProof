"""固定样本摘要审查，不用于生成报告或处理真实文件。"""
import json
from pathlib import Path

EXPECTED = {
    "role": "published",
    "execution": "partial",
    "privacy": "confirmed",
    "statistics": "not_requested",
    "coverage": {"pivot_records": "checked", "extensions": "unsupported"},
    "findings": [
        {"rule": "PRIV-PIVOT", "caches": 1, "distinct_values": 2, "matching_records": 4}
    ],
}


def unique(pairs):
    result = dict(pairs)
    if len(result) != len(pairs):
        raise ValueError("duplicate key")
    return result


def matches(raw):
    try:
        actual = json.loads(raw, object_pairs_hook=unique)
    except ValueError:
        return False
    return json.dumps(actual, sort_keys=True) == json.dumps(EXPECTED, sort_keys=True)


if __name__ == "__main__":
    path = Path(__file__).resolve().parents[1] / "fixtures/evidence/m0-08-summary.json"
    text = path.read_text(encoding="utf-8")
    if not matches(text):
        raise SystemExit("摘要不符合受控样例")
    for altered in (
        text.replace("published", "S002"),
        text.replace("partial", "complete"),
        text.replace('"caches": 1', '"caches": true'),
        '{"role":"MARKER",' + text[1:],
        '{"path":"xl/pivotCache/MARKER",' + text[1:],
    ):
        if matches(altered):
            raise SystemExit("反例未被拒绝")
    print("OK  summary + 5 negative cases")
