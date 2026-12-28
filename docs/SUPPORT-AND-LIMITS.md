# SheetProof 支持矩阵、资源限制与隐私说明

本文档说明 SheetProof v1 的平台实测范围、文件结构支持边界、安全预算上限以及离线隐私承诺。所有支持主张均对应仓库内的实际测试或验收证据；未实测项明确标注，不宣称支持。

## 1. 平台与运行环境支持矩阵

| 平台 | 当前状态 | 证据与说明 |
|---|---|---|
| **Windows 11 x64** | **已实测支持** | 在 `Microsoft Windows NT 10.0.26300.0`、WebView2 Runtime `159.0.4402.78` 上完成离线打包安装、断网启停、桌面桥三端一致、网络与落盘监测、性能压测与零残留卸载（证据：[INSTALL-WINDOWS.md](./INSTALL-WINDOWS.md)、[PERF-BASELINE.md](./PERF-BASELINE.md)、[RELEASE-ACCEPTANCE.md](./RELEASE-ACCEPTANCE.md)） |
| **Windows 10 x64** | **未实测（暂不宣称已支持）** | 尚缺独立 Windows 10 x64 实机验证；补跑 `tools/verify_candidate.py` 通过后再更新（详评估见 [PLATFORM-FEASIBILITY.md](./PLATFORM-FEASIBILITY.md)） |
| macOS / Linux | **未验证（暂不支持）** | 已完成跨平台代码边界与运行时可行性审计，尚无实机构建与断网实测，详见 [PLATFORM-FEASIBILITY.md](./PLATFORM-FEASIBILITY.md) |
| 浏览器 WASM | **暂缓（不支持）** | 已完成分块随机读取核心对照与运行时可行性评估，决定暂缓作为正式支持路线，详见 [BROWSER-WASM-FEASIBILITY.md](./BROWSER-WASM-FEASIBILITY.md) |

## 2. 工作簿格式与对象支持矩阵

### 2.1 支持并核验的内容

| 类别 | 详细范围 | 对应证据 |
|---|---|---|
| 容器与 XML | 单卷 ZIP32（Store / Deflate）、UTF-8 XML 1.0、未加密的 Transitional `.xlsx` | `container.rs`、`xml.rs`、`workbook.rs` |
| 工作表与可见性 | 可见工作表、隐藏工作表（`hidden`）、深度隐藏工作表（`veryHidden`）、隐藏行与隐藏列、内联富文本与普通单元格 | T04 / T05（[TRUTH-MATRIX.md](./TRUTH-MATRIX.md)） |
| 字符串与缓存 | 共享字符串表（含已引用与未引用残留项）、数据透视表缓存定义字典项、直接记录值、索引还原、多透视表共享单缓存与部件合法改名 | T05 / T06 / T07 / T08 |
| 辅助文本 | 传统批注（legacy comments）、文档属性（核心/扩展属性）、公式文本中的字面量 | T10 |
| X1 扩展检测器（F15） | **图表缓存**（系列名、分类/数值缓存与标题，共享图表去重保留多使用方）、**线程批注与人员信息**（正文、显示名/用户标识与孤立人员项）、**外链离线缓存**（包内 `externalBook` 表名/定义名/缓存单元格，零外连）、**绘图文字**（跨样式段落拼接、标题与替代文字，缺锚点不伪造坐标）；异常或不支持子结构（如断链、VML、`ddeLink`）自动降级为缺口/人工复核 | `chart.rs`、`threaded.rs`、`external_link.rs`、`drawing.rs`、`x1_regression.rs` |
| 统计重算 | 指定分组列（含 X1 多维有序类型化复合键与受限筛选）、人数（行数或按主键去重）、精确整数分制金额（含 X1 显式逐行/汇总后舍入与容差策略，旧模板默认严格零容差）、总计行（组和或全局去重）、总计相同但组间相抵检测 | T11 / T12 / T13、`multi_group.rs`、`rounding.rs` |

### 2.2 仍登记为「需人工复核」的对象（不静默放行，退出码 `3`）

以下对象不会进行 OCR、二进制解码或外部连接，只要存在于发布工作簿中，均通过 `COVER-OBJECT` 登记并阻止静默放行（**注**：图表缓存、线程批注/人员、外链离线缓存与 DrawingML 绘图文字在完整解析通过后已由 X1 升级为已检查，但旁边位图 `image`、损坏/断链部件、VML 绘图与非 `externalBook` 的 DDE/OLE 外链仍保持复核或报缺口）：

- 图片（`image`，不做 OCR）
- 外部数据连接（`connection`）、数据模型（`model`）
- 嵌入式对象（`embedding`）、自定义 XML（`custom_xml`）、扩展节点（`extension`）及未知包部件（`unknown`）

### 2.3 明确拒绝的输入（退出码 `2`）

- 非 Transitional `.xlsx` 格式：`.xls`（OLE2 复合文档）、`.xlsb`、`.xlsm`（含宏工作簿）、Strict OOXML、加密或带密码保护的包、伪造扩展名文件。
- 危险或非本地路径：网络共享路径（UNC）、需按需下载的云占位文件（OneDrive 仅联机文件）、符号链接/重解析点、设备名、NTFS 备用数据流（ADS）。
- 角色冲突：原表与发布表指向同一物理文件（含硬链接）或内容字节完全一致。

### 2.4 非 Excel 导出器边界

- 已验证：Microsoft Excel 16.0 build 20625 导出样本及语义等价部件改名/重排回归。
- 尚未实测：WPS Office、LibreOffice 等第三方导出器的实机导出样本（见 [TRUTH-MATRIX.md](./TRUTH-MATRIX.md) 第二节阻塞表）。

## 3. 安全预算与资源上限

对照设计文档第 11.2 节，核心读取与扫描器默认强制执行以下 12 项硬性上限（定义于 `crates/sheetproof-core/src/engine.rs` `Budget::default()`）；任意一项超限均立即受控停止并返回退出码 `4`，**绝不显示通过**（已由 `crates/sheetproof-core/tests/limits_readonly.rs` 逐项验证）：

| 预算项 | 默认上限 | 超限结果 |
|---|---:|---|
| 单输入文件大小（`input_bytes`） | 100 MiB | 受控失败（`input_too_large`，退出 `4`） |
| ZIP 目录项数（`entries`） | 10,000 项 | 受控失败（`too_many_entries`，退出 `4`） |
| 单部件解压上限（`part_bytes`） | 512 MiB | 受控失败（`part_limit`，退出 `4`） |
| 单文件总解压上限（`expanded_bytes`） | 1 GiB | 受控失败（`expanded_limit`，退出 `4`） |
| 含重复读取累计解压工作量（`work_bytes`） | 2 GiB | 受控失败（`work_limit`，退出 `4`） |
| XML 最大嵌套深度（`xml_depth`） | 128 层 | 受控失败（`xml_depth`，退出 `4`） |
| 单文本缓冲上限（`text_bytes`） | 1 MiB | 受控失败（`text_limit`，退出 `4`） |
| 单次候选匹配上限（`match_candidates`） | 4,096 项 | 受控失败（`candidate_limit`，退出 `4`） |
| 单 XML 事件缓冲上限（`event_bytes`） | 2 MiB | 受控失败（`event_limit`，退出 `4`） |
| 单文件 XML 事件总数（`xml_events`） | 32,000,000 | 受控失败（`event_limit`，退出 `4`） |
| 内存索引预算（`index_bytes`） | 384 MiB | 受控失败（`index_budget`，退出 `4`） |
| 单次扫描超时（`timeout`） | 120 秒 | 受控失败（`timeout`，退出 `4`） |

性能与取消实测数据（10 万行 × 12 列原表 + 10 万条透视缓存，最坏 P95 `6.053 s`、峰值 `187.04 MiB`、取消 P95 `0.003 s`）详见 [PERF-BASELINE.md](./PERF-BASELINE.md)。

## 4. 隐私承诺、零外发与落盘边界

经 M6-02（`tools/verify_network_disk.py`）与 M6-03（`limits_readonly.rs`）实测确认：

1. **零网络外发**：应用与子进程在安装、静默启动、完整核验、预览、导出、取消与退出全链路中，代理捕获出站请求为 `0`，进程树外部 TCP 连接为 `0`。安装包显式禁用 WebView2 联网引导下载器，无遥测、无自动更新、无在线字体。
2. **输入严格只读**：所有工作簿以只读句柄打开，核验前后校验文件身份与 SHA-256 字节完全一致；支持 Windows ACL 只读目录；任务结束或取消后立即释放全部文件句柄（`share_mode(0)` 复核无占用）。
3. **写盘最小化与防覆盖**：除用户通过原生另存对话框显式确认保存的摘要/规则文件外，SheetProof 自身向应用数据与临时目录写入文件数为 `0`，无残留 `.tmp` 或崩溃转储；另存操作只允许新建不存在的文件，拒绝覆盖已有文件与输入文件。
4. **WebView2 系统运行时落盘边界（独立记录）**：在 Windows 桌面端，即便启用了 `incognito(true)`，微软 Edge WebView2 运行时仍会在 `WEBVIEW2_USER_DATA_FOLDER` 下创建系统运行框架文件（M6-02 实测静默 `124` 个、全流程 `128` 个）。实测逐文件字节扫描确认，全部 6 组合成敏感标记、表名与列名在 WebView2 运行目录、临时目录、CLI 诊断与外发摘要中均为 **`0` 泄露**。
5. **外发摘要 vs 本地规则的隐私区别**：
   - **外发摘要 JSON**（`--report` 或桌面「保存摘要」）：仅包含封闭枚举、工作表/列/部件序号及计数，不含文件路径、表名、列名或任何单元格原值；发送前仍建议人工复核坐标信息。
   - **本地规则 JSON**（桌面「保存规则」）：为确保下次复查准确绑定列位置，规则文件中会保存工作表名称与列标题，**仅供本机或可信内网留存，切勿直接对外发送**。

## 5. 结论边界（避免误解）

- **「所选范围内未发现问题（`clear`）」≠ 绝对安全**：仅代表所选禁发字段在支持读取的范围内未检出匹配，且所选统计核对一致。若原表存在未勾选的其他敏感列，或发布文件含截图文字，仍需人工复核。
- **「所选禁发字段未发现匹配，统计未核对（`privacy_only`）」**：表示未启用统计校验，**绝不代表人数和金额正确**。
- **公式不做独立重算**：若公示表含公式单元格且仅存缓存值，SheetProof 仅记录观察状态并给出覆盖提示（退出 `4`），不把 Excel 公式缓存当作经过验证的真值。
