"""独立的透视缓存证据链追踪脚本（M0-04）。

只用 Python 标准库，从工作簿根关系一路追到缓存记录。
输出每一步的物理位置，证明一个编号如何从 [记录 -> 字典/直接值 -> 缓存定义 -> 透视表 -> 工作表] 追溯。
用法: python tools/trace_pivot.py FILE
"""
import posixpath
import re
import sys
import zipfile
import xml.etree.ElementTree as ET

NS = {
    "m": "http://schemas.openxmlformats.org/spreadsheetml/2006/main",
    "r": "http://schemas.openxmlformats.org/officeDocument/2006/relationships",
    "rel": "http://schemas.openxmlformats.org/package/2006/relationships",
}
R = "{%s}" % NS["r"]
M = "{%s}" % NS["m"]


def rels(z, part):
    d, f = posixpath.split(part)
    rp = posixpath.join(d, "_rels", f + ".rels")
    out = {}
    if rp not in z.namelist():
        return out
    for e in ET.fromstring(z.read(rp)):
        tgt = e.get("Target")
        if e.get("TargetMode") != "External":
            tgt = posixpath.normpath(posixpath.join(d, tgt)) if not tgt.startswith("/") else tgt.lstrip("/")
        out[e.get("Id")] = (e.get("Type").rsplit("/", 1)[-1], tgt, e.get("TargetMode"))
    return out


def main(path):
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(encoding="utf-8")
    z = zipfile.ZipFile(path)
    names = z.namelist()
    root_rels = rels(z, "_.xml")  # 空，包根关系见下
    pkg = ET.fromstring(z.read("_rels/.rels"))
    wb_part = [e.get("Target") for e in pkg if e.get("Type").endswith("/officeDocument")][0].lstrip("/")
    print(f"[1] _rels/.rels -> officeDocument = {wb_part}")
    wb = ET.fromstring(z.read(wb_part))
    wb_rels = rels(z, wb_part)
    sheets = []
    for s in wb.find(M + "sheets"):
        rid = s.get(R + "id")
        sheets.append((s.get("name"), s.get("sheetId"), s.get("state", "visible"), wb_rels[rid][1]))
        print(f"[2] workbook sheet name={s.get('name')!r} sheetId={s.get('sheetId')} state={s.get('state','visible')} {rid} -> {wb_rels[rid][1]}")
    caches = {}
    pcs = wb.find(M + "pivotCaches")
    for pc in (pcs if pcs is not None else []):
        cid, rid = pc.get("cacheId"), pc.get(R + "id")
        caches[cid] = wb_rels[rid][1]
        print(f"[3] workbook pivotCache cacheId={cid} {rid} -> {wb_rels[rid][1]}")
    # 工作表 -> 透视表 -> 缓存
    for sname, sid, state, sp in sheets:
        for rid, (typ, tgt, mode) in rels(z, sp).items():
            if typ != "pivotTable":
                continue
            pt = ET.fromstring(z.read(tgt))
            print(f"[4] sheet {sname!r} {rid} -> {tgt} (pivotTable name={pt.get('name')!r} cacheId={pt.get('cacheId')} location={pt.find(M+'location').get('ref')})")
            for rid2, (t2, g2, _) in rels(z, tgt).items():
                print(f"    pivotTable rel {rid2} {t2} -> {g2}")
    for cid, dpart in caches.items():
        d = ET.fromstring(z.read(dpart))
        print(f"[5] cacheDefinition {dpart} cacheId={cid} recordCount={d.get('recordCount')} saveData={d.get('saveData','1(default)')} refreshedBy={d.get('refreshedBy')!r}")
        for rid, (typ, tgt, mode) in rels(z, dpart).items():
            print(f"    rel {rid} {typ} -> {tgt}" + (f" [{mode}] 不访问" if mode else ""))
        rec_rid = d.get(R + "id")
        fields = []
        for i, cf in enumerate(d.find(M + "cacheFields")):
            si = cf.find(M + "sharedItems")
            items = [(c.tag.replace(M, ""), c.get("v")) for c in si]
            fields.append((cf.get("name"), items))
            print(f"[6] field #{i} {cf.get('name')!r} sharedItems={items}")
        if rec_rid and rec_rid in rels(z, dpart):
            rpart = rels(z, dpart)[rec_rid][1]
            recs = ET.fromstring(z.read(rpart))
            print(f"[7] records {rpart} count={recs.get('count')}")
            refs = {}
            direct = {}
            for n, r in enumerate(recs):
                row = []
                for fi, v in enumerate(r):
                    tag = v.tag.replace(M, "")
                    if tag == "x":
                        idx = int(v.get("v"))
                        val = fields[fi][1][idx][1]
                        refs[(fi, idx)] = refs.get((fi, idx), 0) + 1
                        row.append(f"x{idx}={val}")
                    else:
                        val = v.get("v")
                        direct[(fi, val)] = direct.get((fi, val), 0) + 1
                        row.append(f"{tag}:{val}")
                print(f"    r{n+1}: " + ", ".join(row))
            for (fi, idx), c in sorted(refs.items()):
                print(f"[8] 字段 {fields[fi][0]!r} 字典项 {idx} = {fields[fi][1][idx][1]!r} 被记录引用 {c} 次")
            for (fi, val), c in sorted(direct.items(), key=lambda kv: (kv[0][0], str(kv[0][1]))):
                if fields[fi][0] != "金额":
                    print(f"[8] 字段 {fields[fi][0]!r} 直接值 {val!r} 出现 {c} 次")
        else:
            print("[7] 无记录部件")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1]))
