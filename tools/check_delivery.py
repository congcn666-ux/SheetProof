"""受控本机使用。仅核对本次新报告及进程输出，任何异常均阻断。"""
import argparse
import json
from pathlib import Path
import subprocess
import sys
import tempfile

from jsonschema import Draft202012Validator

ROOT = Path(__file__).resolve().parents[1]


def unique(pairs):
    result = dict(pairs)
    if len(result) != len(pairs):
        raise ValueError("duplicate property")
    return result


def integer_only(_):
    # v1 只允许整数，不能先把版本号等数值舍入为浮点数再比较。
    raise ValueError("non-integer number")


def valid_area(area):
    return (area["header_row"] < area["first_row"] <= area["last_row"]
            and all(area["first_column"] <= col <= area["last_column"]
                    for col in area["columns"]))


def valid_scope(scope, decision):
    # 与只读绑定条件一致，拒绝只满足单字段范围却漏查禁发列的结果。
    source, published = scope["source"], scope["published"]
    fields = scope["fields"]
    selected = set(source["columns"])
    prohibited = {field["column"] for field in fields}
    if (not valid_area(source) or len(prohibited) != len(fields)
            or not prohibited.issubset(selected)
            or any(field["id"] != i for i, field in enumerate(fields, 1))):
        return False
    if decision == "privacy_only":
        return published is None and selected == prohibited
    # 公示统计必须有分组列和一到两个不同的指标列。
    return (decision == "clear" and published is not None and valid_area(published)
            and len(published["columns"]) in (2, 3))


def accepts(code, stdout, saved):
    if code != 0 or not saved or stdout != saved:
        return False
    try:
        doc = json.loads(stdout.decode("utf-8"), object_pairs_hook=unique,
                         parse_float=integer_only, parse_constant=integer_only)
        schema = json.loads((ROOT / "schemas/report-v1.schema.json").read_text("utf-8"))
        return (Draft202012Validator(schema).is_valid(doc)
                and doc["engine_version"] == "0.1.0"
                and doc["exit_code"] == 0
                and valid_scope(doc["scope"], doc["decision"]))
    except (ValueError, TypeError, KeyError, OSError, RecursionError):
        return False


def run(exe, source, published, policy):
    # 新建私有工作目录，不取用调用者提供的旧报告路径。
    with tempfile.TemporaryDirectory() as tmp:
        target = Path(tmp) / "check.json"
        result = subprocess.run([exe, "check", "--source", source, "--published", published,
                                 "--policy", policy, "--report", target],
                                capture_output=True, timeout=600)
        return accepts(result.returncode, result.stdout,
                       target.read_bytes() if target.is_file() else None)


class Parser(argparse.ArgumentParser):
    def error(self, message):
        self.exit(2, "InvalidArguments\n")


if __name__ == "__main__":
    parser = Parser(description="SheetProof delivery gate")
    for name in ("exe", "source", "published", "policy"):
        parser.add_argument("--" + name, type=Path, required=True)
    args = parser.parse_args()
    try:
        allowed = run(args.exe.resolve(strict=True), args.source, args.published, args.policy)
    except (OSError, subprocess.SubprocessError, ValueError):
        allowed = False
    if not allowed:
        print("DeliveryBlocked", file=sys.stderr)
        sys.exit(1)
