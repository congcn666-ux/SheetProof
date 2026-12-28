"""M0-05：手工构造透视缓存边界样本（不经任何办公软件）。

只使用标准库。输出到 fixtures/synthetic/。样本来源在台账中标为「手工构造」。
用法: python tools/fixtures/make_m0_05.py
"""
import io
import sys
import zipfile
from pathlib import Path
from xml.sax.saxutils import escape, quoteattr

OUT = Path(__file__).resolve().parent.parent.parent / "fixtures" / "synthetic"
NS = "http://schemas.openxmlformats.org/spreadsheetml/2006/main"
RNS = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
PKG = "http://schemas.openxmlformats.org/package/2006/relationships"
DOC = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/"
CT = "application/vnd.openxmlformats-officedocument.spreadsheetml."
XML = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n'


def rels(items):
    body = "".join(
        f'<Relationship Id="{i}" Type="{t}" Target="{g}"/>' for i, t, g in items
    )
    return f'{XML}<Relationships xmlns="{PKG}">{body}</Relationships>'


def cache_fields(fields):
    """fields: [(name, kind, items)]. kind 'dict' 使用 sharedItems 字典；'direct' 为空字典。"""
    out = []
    for name, kind, items in fields:
        if kind == "dict":
            si = "".join(f'<s v={quoteattr(v)}/>' for v in items)
            out.append(f'<cacheField name={quoteattr(name)} numFmtId="0"><sharedItems count="{len(items)}">{si}</sharedItems></cacheField>')
        elif kind == "num":
            out.append(f'<cacheField name={quoteattr(name)} numFmtId="2"><sharedItems containsSemiMixedTypes="0" containsString="0" containsNumber="1" minValue="0" maxValue="1000"/></cacheField>')
        else:
            out.append(f'<cacheField name={quoteattr(name)} numFmtId="0"><sharedItems/></cacheField>')
    return f'<cacheFields count="{len(fields)}">' + "".join(out) + "</cacheFields>"


def record_xml(records):
    rows = []
    for rec in records:
        cells = []
        for kind, v in rec:
            if kind == "x":
                cells.append(f'<x v="{v}"/>')
            elif kind == "s":
                cells.append(f'<s v={quoteattr(v)}/>')
            elif kind == "n":
                cells.append(f'<n v="{v}"/>')
            elif kind == "m":
                cells.append("<m/>")
        rows.append("<r>" + "".join(cells) + "</r>")
    return f'{XML}<pivotCacheRecords xmlns="{NS}" xmlns:r="{RNS}" count="{len(records)}">' + "".join(rows) + "</pivotCacheRecords>"


def sheet_xml(rows):
    out = []
    for r, cells in enumerate(rows, start=3):
        cs = []
        for c, v in enumerate(cells):
            ref = "ABCDEFG"[c] + str(r)
            if isinstance(v, (int, float)):
                cs.append(f'<c r="{ref}"><v>{v}</v></c>')
            else:
                cs.append(f'<c r="{ref}" t="inlineStr"><is><t>{escape(v)}</t></is></c>')
        out.append(f'<row r="{r}">' + "".join(cs) + "</row>")
    return f'{XML}<worksheet xmlns="{NS}" xmlns:r="{RNS}"><sheetData>' + "".join(out) + "</sheetData></worksheet>"


def pivot_xml(name, cache_id, field_count, display_rows, row_field, data_field_index):
    items = f'<items count="{len(display_rows)+1}">' + "".join(f'<item x="{i}"/>' for i in range(len(display_rows))) + '<item t="default"/></items>'
    pfs = []
    for i in range(field_count):
        if i == row_field:
            pfs.append(f'<pivotField axis="axisRow" showAll="0">{items}</pivotField>')
        elif i == data_field_index:
            pfs.append('<pivotField dataField="1" showAll="0"/>')
        else:
            pfs.append('<pivotField showAll="0"/>')
    row_items = "".join(f'<i><x v="{i}"/></i>' if i else "<i><x/></i>" for i in range(len(display_rows))) + '<i t="grand"><x/></i>'
    return (
        f'{XML}<pivotTableDefinition xmlns="{NS}" name={quoteattr(name)} cacheId="{cache_id}" dataCaption="值" '
        'updatedVersion="8" minRefreshableVersion="3" createdVersion="8">'
        f'<location ref="A3:B{3+len(display_rows)+1}" firstHeaderRow="1" firstDataRow="1" firstDataCol="1"/>'
        f'<pivotFields count="{field_count}">' + "".join(pfs) + "</pivotFields>"
        f'<rowFields count="1"><field x="{row_field}"/></rowFields>'
        f'<rowItems count="{len(display_rows)+1}">{row_items}</rowItems>'
        '<colItems count="1"><i/></colItems>'
        f'<dataFields count="1"><dataField name="记录数" fld="{data_field_index}" subtotal="count" baseField="0" baseItem="0"/></dataFields>'
        "</pivotTableDefinition>"
    )


def build(filename, pivots, fields, records, description):
    """pivots: [(sheet_name, pivot_name, display_rows)]，全部共用同一个缓存。"""
    z_io = io.BytesIO()
    parts = {}
    n = len(pivots)
    ct = [
        '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>',
        '<Default Extension="xml" ContentType="application/xml"/>',
        f'<Override PartName="/xl/workbook.xml" ContentType="{CT}sheet.main+xml"/>',
        f'<Override PartName="/xl/pivotCache/pivotCacheDefinition1.xml" ContentType="{CT}pivotCacheDefinition+xml"/>',
    ]
    if records is not None:
        ct.append(f'<Override PartName="/xl/pivotCache/pivotCacheRecords1.xml" ContentType="{CT}pivotCacheRecords+xml"/>')
    sheets_xml = []
    wb_rels = []
    for i, (sname, pname, display) in enumerate(pivots, start=1):
        ct.append(f'<Override PartName="/xl/worksheets/sheet{i}.xml" ContentType="{CT}worksheet+xml"/>')
        ct.append(f'<Override PartName="/xl/pivotTables/pivotTable{i}.xml" ContentType="{CT}pivotTable+xml"/>')
        sheets_xml.append(f'<sheet name={quoteattr(sname)} sheetId="{i}" r:id="rId{i}"/>')
        wb_rels.append((f"rId{i}", DOC + "worksheet", f"worksheets/sheet{i}.xml"))
        parts[f"xl/worksheets/sheet{i}.xml"] = sheet_xml(display)
        parts[f"xl/worksheets/_rels/sheet{i}.xml.rels"] = rels([("rId1", DOC + "pivotTable", f"../pivotTables/pivotTable{i}.xml")])
        parts[f"xl/pivotTables/pivotTable{i}.xml"] = pivot_xml(pname, 1, len(fields), display[1:-1], 0, len(fields) - 1)
        parts[f"xl/pivotTables/_rels/pivotTable{i}.xml.rels"] = rels([("rId1", DOC + "pivotCacheDefinition", "../pivotCache/pivotCacheDefinition1.xml")])
    wb_rels.append((f"rId{n+1}", DOC + "pivotCacheDefinition", "pivotCache/pivotCacheDefinition1.xml"))
    parts["[Content_Types].xml"] = f'{XML}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">' + "".join(ct) + "</Types>"
    parts["_rels/.rels"] = rels([("rId1", DOC + "officeDocument", "xl/workbook.xml")])
    parts["xl/workbook.xml"] = (
        f'{XML}<workbook xmlns="{NS}" xmlns:r="{RNS}"><sheets>' + "".join(sheets_xml)
        + f'</sheets><pivotCaches><pivotCache cacheId="1" r:id="rId{n+1}"/></pivotCaches></workbook>'
    )
    parts["xl/_rels/workbook.xml.rels"] = rels(wb_rels)
    rec_attr = f' r:id="rId1" recordCount="{len(records)}"' if records is not None else ' saveData="0"'
    parts["xl/pivotCache/pivotCacheDefinition1.xml"] = (
        f'{XML}<pivotCacheDefinition xmlns="{NS}" xmlns:r="{RNS}"{rec_attr} createdVersion="8" refreshedVersion="8" minRefreshableVersion="3">'
        '<cacheSource type="worksheet"><worksheetSource ref="A1:D4" sheet="deleted"/></cacheSource>'
        + cache_fields(fields) + "</pivotCacheDefinition>"
    )
    if records is not None:
        parts["xl/pivotCache/_rels/pivotCacheDefinition1.xml.rels"] = rels([("rId1", DOC + "pivotCacheRecords", "pivotCacheRecords1.xml")])
        parts["xl/pivotCache/pivotCacheRecords1.xml"] = record_xml(records)
    path = OUT / filename
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as z:
        for name in ["[Content_Types].xml", "_rels/.rels"] + sorted(k for k in parts if k not in ("[Content_Types].xml", "_rels/.rels")):
            zi = zipfile.ZipInfo(name, date_time=(2026, 1, 1, 0, 0, 0))
            zi.compress_type = zipfile.ZIP_DEFLATED
            z.writestr(zi, parts[name])
    print("wrote", path.name, "-", description)


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    disp = [["行标签", "记录数"], ["甲院", 2], ["乙院", 1], ["总计", 3]]
    # 设计 6.3 的可手算样本：2 个使用方共用 1 份缓存，字典 3 个学号，3 条记录涉及 2 个学号
    f_basic = [("学院", "dict", ["甲院", "乙院"]), ("学号", "dict", ["S001", "S002", "S003"]), ("金额", "num", [])]
    r_basic = [
        [("x", 0), ("x", 1), ("n", "1")],
        [("x", 0), ("x", 1), ("n", "2")],
        [("x", 1), ("x", 0), ("n", "3")],
    ]
    build(
        "m0-05-shared-cache.xlsx",
        [("汇总A", "透视表A", disp), ("汇总B", "透视表B", disp)],
        f_basic,
        r_basic,
        "两张透视表共用一份缓存。字典 S001/S002/S003，记录引用 S002、S002、S001，S003 仅在字典",
    )
    # 直接值、空位、未引用字典项
    f_mixed = [
        ("学院", "dict", ["甲院", "乙院"]),
        ("学号", "dict", ["S001", "S002", "S003"]),
        ("备注", "direct", []),
        ("金额", "num", []),
    ]
    r_mixed = [
        [("x", 0), ("x", 1), ("s", "S001"), ("n", "1")],
        [("x", 0), ("x", 1), ("m", None), ("n", "2")],
        [("x", 1), ("x", 0), ("s", "无"), ("n", "3")],
    ]
    build(
        "m0-05-mixed-cache.xlsx",
        [("汇总A", "透视表A", disp)],
        f_mixed,
        r_mixed,
        "字典学号 3 个（S003 无引用）；备注字段有直接值 S001、空位 <m/> 和允许值「无」",
    )
    # 纯允许值：只有学院与金额
    f_ok = [("学院", "dict", ["甲院", "乙院"]), ("金额", "num", [])]
    r_ok = [[("x", 0), ("n", "1")], [("x", 0), ("n", "2")], [("x", 1), ("n", "3")]]
    build(
        "m0-05-allowed-only.xlsx",
        [("汇总A", "透视表A", disp)],
        f_ok,
        r_ok,
        "有透视结构，缓存只有学院字典和金额，不含任何禁发值",
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
