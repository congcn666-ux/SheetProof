"""独立复算 fixtures/truth 下的人工真值。

只使用 Python 标准库，与 Rust 引擎不共享任何代码，用来防止测试生成器与检测器共用同一个错误。
用法：python tools/verify_truth.py [真值文件...]；省略参数时校验 fixtures/truth 下全部 JSON。
"""
import json
import sys
from decimal import Decimal
from pathlib import Path


def recompute(doc):
    groups = {}
    all_students = set()
    total = Decimal("0")
    for row in doc["rows"]:
        g = groups.setdefault(row["college"], {"rows": 0, "ids": set(), "amount": Decimal("0")})
        g["rows"] += 1
        g["ids"].add(row["student_id"])
        g["amount"] += Decimal(row["amount"])
        all_students.add(row["student_id"])
        total += Decimal(row["amount"])
    return groups, all_students, total


def check(path):
    doc = json.loads(path.read_text(encoding="utf-8-sig"))
    if "expected" not in doc or "rows" not in doc:
        return []
    exp = doc["expected"]
    groups, students, total = recompute(doc)
    errors = []
    if set(groups) != set(exp["groups"]):
        errors.append(f"组集合不一致: {sorted(groups)} != {sorted(exp['groups'])}")
    for name, g in groups.items():
        e = exp["groups"].get(name)
        if e is None:
            continue
        if g["rows"] != e["rows"]:
            errors.append(f"{name} 行数 {g['rows']} != {e['rows']}")
        if len(g["ids"]) != e["distinct_students"]:
            errors.append(f"{name} 人数 {len(g['ids'])} != {e['distinct_students']}")
        if g["amount"] != Decimal(e["amount"]):
            errors.append(f"{name} 金额 {g['amount']} != {e['amount']}")
    if sum(len(g["ids"]) for g in groups.values()) != exp["sum_of_group_distinct"]:
        errors.append("组内人数之和不一致")
    if len(students) != exp["global_distinct_students"]:
        errors.append(f"全局去重 {len(students)} != {exp['global_distinct_students']}")
    if total != Decimal(exp["total_amount"]):
        errors.append(f"总额 {total} != {exp['total_amount']}")
    if len(doc["rows"]) != exp["total_rows"]:
        errors.append("总行数不一致")
    return errors


def main(argv):
    root = Path(__file__).resolve().parent.parent / "fixtures" / "truth"
    paths = [Path(a) for a in argv] or sorted(root.glob("*.json"))
    failed = 0
    for p in paths:
        errs = check(p)
        if errs:
            failed += 1
            print(f"FAIL {p.name}")
            for e in errs:
                print("  -", e)
        else:
            print(f"OK   {p.name}")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
