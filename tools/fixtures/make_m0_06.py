"""M0-06：以 m0-05-shared-cache.xlsx 为基线，每个样本只变一个因素。

用法: python tools/fixtures/make_m0_06.py
基线字节必须保持不变，脚本只读基线。
"""
import hashlib
import sys
import warnings
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
SYN = ROOT / "fixtures" / "synthetic"
BASE = SYN / "m0-05-shared-cache.xlsx"


def read_entries(path):
    z = zipfile.ZipFile(path)
    return [(i.filename, z.read(i.filename)) for i in z.infolist()]


def write(name, entries):
    path = SYN / name
    with warnings.catch_warnings():
        warnings.simplefilter("ignore")  # 同名条目会触发 UserWarning，这里是故意的
        with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as z:
            for n, data in entries:
                zi = zipfile.ZipInfo(n, date_time=(2026, 1, 1, 0, 0, 0))
                zi.compress_type = zipfile.ZIP_DEFLATED
                z.writestr(zi, data)
    print("wrote", name)


def sub(entries, name, old, new):
    out = []
    hit = 0
    for n, d in entries:
        if n == name:
            assert old.encode() in d, (name, old)
            d = d.replace(old.encode(), new.encode())
            hit += 1
        out.append((n, d))
    assert hit == 1
    return out


def main():
    before = hashlib.sha256(BASE.read_bytes()).hexdigest()
    base = read_entries(BASE)
    rec = "xl/pivotCache/pivotCacheRecords1.xml"
    cdef = "xl/pivotCache/pivotCacheDefinition1.xml"

    # 1 非法索引：第 1 条记录的学号索引由 1 改为 99
    e = sub(base, rec, '<r><x v="0"/><x v="1"/><n v="1"/></r>', '<r><x v="0"/><x v="99"/><n v="1"/></r>')
    write("m0-06-index-99.xlsx", e)

    # 2 断链：缓存定义的记录关系 Id 改为不存在的 rId9
    e = sub(base, cdef, 'r:id="rId1"', 'r:id="rId9"')
    write("m0-06-broken-link.xlsx", e)

    # 3 同名条目：记录部件出现两次，第二份换成没有学号索引的内容
    first = dict(base)[rec]
    second = first.replace(b'<x v="1"/><n v="1"/>', b'<x v="0"/><n v="1"/>')
    assert second != first
    out = []
    for n, d in base:
        out.append((n, d))
        if n == rec:
            out.append((n, second))
    write("m0-06-dup-entry.xlsx", out)

    # 4 合法改名：缓存定义、记录部件改名，同步更新内容类型与关系
    ren = {
        "xl/pivotCache/pivotCacheDefinition1.xml": "xl/pivotCache/zz_definition_a.xml",
        "xl/pivotCache/pivotCacheRecords1.xml": "xl/pivotCache/zz_records_a.xml",
        "xl/pivotCache/_rels/pivotCacheDefinition1.xml.rels": "xl/pivotCache/_rels/zz_definition_a.xml.rels",
    }
    out = []
    for n, d in base:
        nn = ren.get(n, n)
        if nn.endswith(".rels") or n == "[Content_Types].xml":
            s = d.decode("utf-8")
            s = s.replace("pivotCacheDefinition1.xml", "zz_definition_a.xml").replace("pivotCacheRecords1.xml", "zz_records_a.xml")
            d = s.encode("utf-8")
        out.append((nn, d))
    write("m0-06-renamed-parts.xlsx", out)

    # 5 小预算超限：增加一个 3 MiB 的无关自定义 XML 部件（压缩后很小）
    junk = b"<root>" + b"0" * (3 * 1024 * 1024) + b"</root>"
    out = list(base) + [("customXml/item1.xml", junk)]
    write("m0-06-oversize-part.xlsx", out)

    after = hashlib.sha256(BASE.read_bytes()).hexdigest()
    assert before == after, "基线被改动"
    print("baseline sha256", after)
    return 0


if __name__ == "__main__":
    sys.exit(main())
