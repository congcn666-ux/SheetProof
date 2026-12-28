"""M0 阶段用的独立盘点脚本：列出 xlsx 包的物理条目，并检查元数据泄露。
只依赖标准库，独立于 Rust 引擎。

用法: python tools/inspect_xlsx.py FILE [--grep 文本 ...] [--cat 部件名]
"""
import argparse
import re
import sys
import zipfile


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("file")
    ap.add_argument("--grep", nargs="*", default=[], help="在每个部件里搜索这些字符串（UTF-8）")
    ap.add_argument("--cat", help="输出指定部件的文本")
    a = ap.parse_args()
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(encoding="utf-8")
    z = zipfile.ZipFile(a.file)
    if a.cat:
        sys.stdout.write(z.read(a.cat).decode("utf-8", "replace"))
        return 0
    print(f"{'idx':>3} {'size':>8} {'csize':>8} name")
    for i, info in enumerate(z.infolist()):
        print(f"{i:>3} {info.file_size:>8} {info.compress_size:>8} {info.filename}")
    print()
    for name in ("docProps/core.xml", "docProps/app.xml"):
        if name in z.namelist():
            txt = z.read(name).decode("utf-8", "replace")
            pretty = re.sub(r">\s*<", ">\n<", txt)
            print("--- " + name)
            print(pretty)
            print()
    print("thumbnail:", [n for n in z.namelist() if "thumbnail" in n.lower()])
    print("external rels:")
    for n in z.namelist():
        if n.endswith(".rels"):
            txt = z.read(n).decode("utf-8", "replace")
            for m in re.finditer(r'<Relationship [^>]*TargetMode="External"[^>]*>', txt):
                print(" ", n, m.group(0))
    for needle in a.grep:
        b = needle.encode("utf-8")
        hits = [n for n in z.namelist() if b in z.read(n)]
        print(f"grep {needle!r}: {hits}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
