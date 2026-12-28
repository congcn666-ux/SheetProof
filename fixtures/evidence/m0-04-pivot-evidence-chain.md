# M0-04 透视缓存证据链

样本均为 Excel 16.0 build 20625 实机导出的虚构明细，来源见 [LEDGER](../LEDGER.md)。本文先人工逐部件核对，再用独立脚本 [trace_pivot.py](../../tools/trace_pivot.py) 复核。脚本与 Rust 引擎互不共享代码。

## 1. 以 `m0-03-pivot-idfield.xlsx` 为例，追踪学号 S002

这是「学号以字典加索引保存」的路径。

| 步骤 | 物理位置 | 内容 | 说明 |
|---:|---|---|---|
| 1 | `_rels/.rels` | `officeDocument` 指向 `xl/workbook.xml` | 包根关系定位工作簿，不靠文件名 |
| 2 | `xl/workbook.xml` `<sheets>` | 只剩一张表「学院汇总」，`r:id=rId1` | 「获奖明细」已被删除 |
| 3 | `xl/workbook.xml` `<pivotCaches>` | `cacheId=16`，`r:id=rId2` | 工作簿登记缓存 |
| 4 | `xl/_rels/workbook.xml.rels` | `rId2` 类型 `pivotCacheDefinition`，目标 `pivotCache/pivotCacheDefinition1.xml` | 目标相对 `xl/` |
| 5 | `xl/worksheets/_rels/sheet1.xml.rels` | `rId1` 类型 `pivotTable`，目标 `../pivotTables/pivotTable1.xml` | 工作表到透视表。目标相对工作表所在目录 |
| 6 | `xl/pivotTables/pivotTable1.xml` | `name="透视表1" cacheId="16"` 位置 `A3:C6` | 透视表通过 `cacheId` 回到步骤 3 的缓存。它还有自己的关系指向同一定义 |
| 7 | `xl/pivotCache/pivotCacheDefinition1.xml` `<cacheFields>` | 字段 1「学号」`sharedItems count=2`：项 0 `S001`，项 1 `S002` | 字典。字段按定义顺序编号，从 0 开始 |
| 8 | 定义根元素 `r:id=rId1`，`xl/pivotCache/_rels/pivotCacheDefinition1.xml.rels` | 指向 `pivotCacheRecords1.xml` | 记录部件由缓存定义自己的关系给出 |
| 9 | `xl/pivotCache/pivotCacheRecords1.xml` 第 3、4 条 `<r>` 的第 2 个子元素 | `<x v="1"/>` | 位置 2 对应字段 1 的字典项 1，即 S002 |
| 10 | 结论 | S002 被 2 条记录引用（r3、r4） | 字典 2 项，记录 4 条 |

要点：第 9 步的 `x v="1"` 是学号字段自己的字典索引。它不是工作簿共享字符串索引，也不能借用学院字段的字典。学院字段的 `x v="1"` 解释为「乙院」。

## 2. 以 `m0-03-pivot-deleted.xlsx` 为例，直接值路径

Excel 对没有放进行、列、筛选的字段不建字典，记录里直接保存文本。

| 位置 | 内容 |
|---|---|
| `pivotCacheDefinition1.xml` 字段 1「学号」 | `<sharedItems/>` 为空 |
| `pivotCacheRecords1.xml` 第 1～4 条 `<r>` 的第 2 个子元素 | `<s v="S001"/>`、`<s v="S001"/>`、`<s v="S002"/>`、`<s v="S002"/>` |
| 结论 | 学号字段无字典。S001、S002 各出现 2 次，不同值 2 个，记录 4 条 |

这条路径的编号只出现在记录部件中，没有字典。只扫字典会漏掉全部。

## 3. 缓存值与展示值的区别

两份样本中，可见的「学院汇总」表（`xl/worksheets/sheet1.xml`）只保存下面这些内容。

| 单元格 | 内容 | 说明 |
|---|---|---|
| A4、A5 | 共享字符串「甲院」「乙院」 | 展示的分组名 |
| B4、B5、B6 | 数值 100.3、50、150.30000000000001 | 展示的金额。总计保存了浮点表示 |
| C4、C5、C6 | 数值 3、1、4 | 展示的记录数 |

展示区没有任何学号。即使打开文件只看到学院和合计，缓存仍有 2 个不同学号。展示区计数 4 是学号字段的非空计数，不是人数。人数 2 只能由缓存或原表去重得到。

## 4. 各样本汇总

| 样本 | 缓存记录部件 | 学号保存形式 | 不同学号 | 学号引用次数 | 是否泄露学号 |
|---|---|---|---:|---|---|
| deleted | 有 | 记录直接值 | 2 | S001 2 次，S002 2 次 | 是 |
| idfield | 有 | 字典加索引 | 2 | S001 2 次，S002 2 次 | 是，仅在缓存中 |
| hidden | 有 | 记录直接值。另有隐藏明细表的共享字符串 | 2 | 同上 | 是 |
| nosave | 无，`saveData="0"` | 无字典无记录 | 0 | 无 | 否。定义仍有学院字典（甲院、乙院）和 `recordCount="4"` |

## 5. 其他观察，供 M1 之后使用

1. 缓存定义的关系表中有一条 `TargetMode="External"` 的关系，类型为 `xlExternalLinkPath/xlPathMissing`，目标是默认工作簿名，如「工作簿1」。它不是文件路径，引擎必须登记后停止访问，不能当本地路径打开。
2. `refreshedBy` 为 Excel 的默认「作者」。清除文档信息后没有真实用户名。
3. 记录里 `recordCount` 与记录部件的 `count` 一致，都是 4。`nosave` 保留 `recordCount="4"` 却没有记录部件，所以不能用 `recordCount` 推断记录存在。
4. 工作表通过自己的关系找到透视表，透视表通过 `cacheId` 回到工作簿缓存清单，同时也有直接指向缓存定义的关系。M1 要同时记录两条边，冲突时保留证据而不猜归属。
5. 金额字段没有字典，`sharedItems` 只有 `minValue`、`maxValue`，记录里是 `<n v="0.1"/>` 这样的直接数值。注意 `0.1` 在记录里是词法值，不能直接转浮点计算金额。

## 6. 复核方法

`python tools/trace_pivot.py fixtures/synthetic/m0-03-pivot-idfield.xlsx` 输出与上文逐条一致。

脚本对 deleted 版本报告「字段 '学号' 直接值 'S001' 出现 2 次」，对 nosave 报告「无记录部件」。
