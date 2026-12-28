"""从已审查的 M0-02 公示样本派生精确总计对照。只允许修改 C4 数字的词法表示。"""
import hashlib
import json
from decimal import Decimal
from io import BytesIO
from pathlib import Path
from xml.etree import ElementTree as ET
from zipfile import ZipFile, ZipInfo, ZIP_DEFLATED

FIX = Path(__file__).resolve().parents[2] / "fixtures"
ORIGINAL = FIX / "synthetic/m0-02-published.xlsx"
OUTPUT = FIX / "synthetic/m3-05-exact.xlsx"
SHEET = "xl/worksheets/sheet1.xml"
ORIGINAL_HASH = "e5a8a68502334ea776841a3626e77fc0e0f1cdbddfc5148d56f22677c6cb4890"


def main():
    original = ORIGINAL.read_bytes()
    assert hashlib.sha256(original).hexdigest() == ORIGINAL_HASH
    truth = json.loads((FIX / "truth/t12-four-rows.json").read_text(encoding="utf-8-sig"))
    total = sum(Decimal(r["amount"]) for r in truth["rows"])
    assert total == Decimal("150.30")
    with ZipFile(BytesIO(original)) as z:
        parts = {n: z.read(n) for n in z.namelist()}
    old = b"<v>150.30000000000001</v>"
    assert parts[SHEET].count(old) == 1
    new = parts[SHEET].replace(old, b"<v>150.30</v>")
    assert ET.fromstring(new).find(".//{*}c[@r='C4']/{*}v").text == str(total)
    if not OUTPUT.exists():
        with ZipFile(OUTPUT, "x") as z:
            for name, data in parts.items():
                z.writestr(ZipInfo(name), new if name == SHEET else data, ZIP_DEFLATED)
    with ZipFile(OUTPUT) as z:
        assert z.namelist() == list(parts)
        assert all(z.read(n) == (new if n == SHEET else v) for n, v in parts.items())
    assert ORIGINAL.read_bytes() == original
    print("OK  M3-05  C4 exact, other parts unchanged")


if __name__ == "__main__":
    main()
