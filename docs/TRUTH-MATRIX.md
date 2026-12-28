# SheetProof 首版全量真值回归矩阵（T01～T18）

本矩阵汇总候选版本在受控本机（Windows 11 x64 `NT 10.0.26300.0`，`rustc 1.97.1`）对 T01～T18 全部已实现变体的实际回归结果，并明确列出未执行项及其外部阻塞条件，**不标全绿**。

## 一、全量样本台账回归与按字段统计（`tools/verify_t01_t18.py`）

- 重复运行排序稳定性：全部 17 组用例各连续运行 2 次，除独立 32 位十六进制 `run_id` 外，JSON 键与数组顺序 100% 一致。
- 按字段统计（基线规则禁发列 `column_2_identifier` / 学号）：
  - 用例总数：`17`
  - 预期阳性点：`9` / 实际检出：`9` / **漏报：`0`**
  - 干净对照数：`4` / **高风险误报：`0`**
  - 缺口、损坏、超限或不可判定用例：`7`（全部非 `0` 退出，无一给出完整通过）
  - 部件改名语义不变性（`m0-06-renamed-parts.xlsx` vs `m0-05-shared-cache.xlsx`）：一致

| 样本分类 | 对应需求 | 主要验证测试 / 脚本 | 预期与实际结果 | 状态 |
|---|---|---|---|---|
| T01 纯净基线 | F01～F03, F09 | `verify_t01_t18.py`, `parity.rs`, `native_shell.py`, `golden.rs` | `m0-02-source` + `m3-05-exact`：隐私未命中、统计一致、三端均退出 `0`（`clear`），输入字节不变 | 已通过 |
| T02 角色与格式 | F01, F13 | `inputs.rs`, `container.rs`, `workbook.rs`, `files_tests.rs`, `import.spec.ts` | 同文件、同内容、伪扩展名、加密包、Strict、宏文件、非本地路径均受控拒绝，无写入 | 已通过 |
| T03 选区与列绑定 | F02, F08 | `headers.rs`, `binding.rs`, `policy.rs`, `area.spec.ts` | 第 4 行重复列名可选第二列、隐藏列可绑，改表/改行/插列使旧绑定失效 | 已通过 |
| T04 可见性矩阵 | F05 | `visibility.rs`, `sheets.rs`, `verify_t01_t18.py` | 可见/隐藏/深度隐藏/隐藏行列分别留证，计数不重复合并 | 已通过 |
| T05 字符串 | F03, F05 | `strings.rs`, `cells.rs`, `verify_cache_truth.py` | 共享字符串、未引用字符串、富文本内联编号分别定位与计数 | 已通过 |
| T06 缓存正例 | F04, F06 | `pivot.rs`, `verify_cache_truth.py`, `native_shell.py` | 字典项、直接值、索引还原、双透视表共用单缓存仅计一次、跨表去重均通过 | 已通过 |
| T07 缓存异常 | F04, F06, F10 | `pivot.rs`, `catalog.rs`, `verify_abnormal.py`, `verify_t01_t18.py` | 坏索引(`index-99`)、断链(`broken-link`)、重复 ZIP 条目(`dup-entry`)均保可证命中且退出 `4` | 已通过 |
| T08 风险阴性 | F06, F10 | `verify_t01_t18.py`, `pivot.rs` | `m0-05-allowed-only` 退出 `0`；`m0-03-pivot-nosave` 无命中且因透视扩展提示复核（退出 `3`） | 已通过 |
| T09 误报边界 | F03, F10 | `fields.rs`, `styles.rs`, `fields.spec.ts` | 短学号降为复核(`REVIEW-VALUE`)、前导零保留、18 位精度风险提示、日期不误作编号 | 已通过 |
| T10 文本与对象 | F07, F15 | `catalog.rs`, `safe.rs`, `plan.spec.ts`, `chart.rs`, `threaded.rs`, `external_link.rs`, `drawing.rs`, `x1_regression.rs` | 传统批注、属性、公式文本及 X1 四类扩展检测器（图表缓存、线程批注与人员、外链离线缓存、绘图文字）阳性/阴性/损坏/隐私脱敏均通过；图片仍退 `3` 提示 OCR 人工核对 | 已通过 |
| T11 分组相抵 | F08, F09 | `stats.rs`, `plan.spec.ts`, `native_shell.py` | 总数一致但两院相抵（48/36 vs 46/38）仍报告两组带符号差异 | 已通过 |
| T12 计量口径 | F08, F09 | `verify_truth.py`, `stats.rs`, `differential.rs`, `plan_tests.rs` | 四行样本组内去重 3、全局去重 2、精确分制 150.30 元、差一分钱与溢出均通过 | 已通过 |
| T13 无法验证 | F08～F10 | `stats.rs`, `published.rs`, `formulas.rs`, `verify_t01_t18.py` | 缺组/多组/重复组/主键空/公式缓存仅观察/`m0-02-published` C4 浮点偏差均退出 `4`，不按零处理 | 已通过 |
| T14 复查 | F11 | `baseline.rs`, `compare.rs`, `recheck.rs`, `recheck.spec.ts`, `native_shell.py` | 泄露版→损坏版报无法比较（0 解决且保留基线）→干净版报已解决；326→5 仍存在；新增与规则扩大可区分 | 已通过 |
| T15 二次泄露 | F10, F12, F13 | `safe.rs`, `verify_network_disk.py`, `native_shell.py` | 外发摘要、CLI 诊断、WebView2/临时磁盘目录中全部合成标记 0 泄露 | 已通过 |
| T16 资源与只读 | F01, F13 | `limits_readonly.rs`, `inputs.rs` (`--include-ignored`), `stream.rs`, `xml.rs`, `bench_perf.py` | 10 项预算超限与取消均受控失败（exit 4/5），ACL 只读目录通过，输入 SHA-256 不变且无句柄占用 | 已通过 |
| T17 闭环一致性 | F10～F13 | `parity.rs`, `native_shell.py`, `golden.rs`, `check.rs` | Core / CLI / 真实桌面导出在 `t01-clean`(0)、`t11-diff`(3)、`t06-leak`(3) 三组样本除 `run_id` 外逐字段一致 | 已通过 |
| T18 跨导出器 | F04～F07, F12 | `differential.rs`, `verify_t01_t18.py` | 语义等价改写（改名/重排）结果不变；Excel 16.0 build 20625 三组实机样本已验证 | **部分受阻（见下表）** |

## 二、未执行项与外部阻塞说明（不标全绿）

| 未执行项 | 阻塞原因 / 范围说明 | 恢复条件 |
|---|---|---|
| T18 非 Excel 导出器实机样本（WPS、LibreOffice、其他 Excel 构建） | 当前环境仅有已登记的 Microsoft Excel 16.0 build 20625 合成导出，缺少其他办公软件同组实机样本 | 在目标办公软件中用 T12 四行虚构明细导出并审查脱敏元数据后，新增独立真值清单回归 |
| Windows 10 x64 实机安装与运行验证 | 当前构建与实测主机为 Windows 11 x64（`NT 10.0.26300.0`），文档明确不宣称支持 Win10 | 在独立 Windows 10 x64 环境运行 `tools/verify_candidate.py` 后补录结果 |
| M6-06 真实非专业用户现场观察（5 位真人） | 经用户明确授权取消真人环节，已改用自动化文案与防误解核验（`clarity.spec.ts`）并保留 `docs/USABILITY-TEST.md` 试用脚本供自愿使用 | 按需自愿补充 |
| M6-08 远端 GitHub Actions 付费托管运行 | 远端运行 `52246637698` 受账户计费限制零步骤失败；经用户授权豁免付费托管 CI，已在本机隔离 Python 3.11.9 venv 补装 `tools/requirements-ci.txt` 锁定 wheel 并跑通 `synthetic.yml` 全部步骤（含 `verify_policy_schema.py`/`verify_report_schema.py`/`verify_exporters.py`/`verify_delivery.py`） | 后续如恢复免费额度或完成 `PUBLIC.md` 公开后可补跑远端记录 |
