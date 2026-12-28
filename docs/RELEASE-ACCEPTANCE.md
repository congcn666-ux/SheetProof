# SheetProof v0.1.0 首版验收记录（M6-08）

> **验收结论：首版（M0～M6，80/80 任务）验收通过。** 经用户明确授权采用零费用方案，豁免私有仓库付费 GitHub Actions 托管机，改由本机隔离 Python 3.11.9 虚拟环境按 `tools/requirements-ci.txt` 完整实跑 `.github/workflows/synthetic.yml` 全部步骤并全部通过；未通过项为 **0**，仓库保持 **PRIVATE**。

## 1. 候选构建与环境标识

| 项目 | 记录值 |
|---|---|
| 产品版本 | `SheetProof 0.1.0` |
| 仓库可见性 | `PRIVATE`（`congcn666-ux/SheetProof`，默认分支 `main`） |
| 验收分支 | `feat/m6-acceptance`（验收后快进合入 `main`） |
| 冻结代码与构建 SHA | `c128c163319fd221bd54fab1e18833655c01cb1a`（其后仅更新验收记录、回归矩阵、任务表与交接文档，无任何源码变更） |
| 工具链 | `rustc 1.97.1 (8bab26f4f 2026-07-14)`，目标 `x86_64-pc-windows-msvc`，Python `3.11.9` |
| 实测操作系统 | Windows 11 x64（`Microsoft Windows NT 10.0.26300.0`），24 逻辑处理器 |
| 实测 WebView2 Runtime | `159.0.4402.78`（离线策略 `webviewInstallMode.type = "skip"`，禁用联网下载） |
| 未测平台（不宣称支持） | Windows 10 x64 |
| 样本基线版本 | `fixtures/LEDGER.md`（M0～M6 全部已审查合成样本，零真实数据） |

## 2. 离线候选包产物与 SHA-256 清单

由 `python tools/package_windows.py` 在提交 `c128c163319fd221bd54fab1e18833655c01cb1a` 构建：

| 产物文件 | 大小（字节） | SHA-256 |
|---|---:|---|
| `sheetproof-0.1.0-win-x64.zip` | `13,877,307` | `a1154ed8623aa837637d90315650783c176969f14ea4b530e83fdf5787acafca` |
| `sheetproof-desktop.exe` | `20,645,888` | `61bb5266fdeeb4ea28ab279c267a86fb9918408a865296f2275154c80c46043b` |
| `sheetproof.exe` | `2,161,152` | `37d53f056ac07e9596db72378abd5cce0742b02375bfd43551625f25da949c8a` |
| `OFFLINE-INSTALL.txt` | `939` | `26373bc5e09a19131f299801e586136f3105823c8ae0a7a3f50459ad8a4cda52` |

## 3. 目标候选全量复验结果

以下全部命令均在冻结候选 `c128c163319fd221bd54fab1e18833655c01cb1a` 上实测执行并通过：

| 验证项 | 执行命令 | 实测结果 |
|---|---|---|
| 核心/CLI 格式检查 | `cargo fmt --all -- --check` | 通过（0 差异） |
| 核心/CLI 静态检查 | `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` | 通过（0 警告） |
| 核心/CLI 全量单测（含 Windows ACL 只读目录） | `cargo test --workspace --locked --offline -- --include-ignored` | 通过（33 组套件，**172 passed / 0 failed / 0 ignored**） |
| `synthetic.yml` 全套 Python 与 Schema 校验 | 隔离 Python 3.11.9 venv 安装 `tools/requirements-ci.txt`（`jsonschema==4.25.1` 等 6 个锁定 wheel）并顺序执行全部 8 个脚本 | **全部通过**：`verify_truth.py` OK、`verify_cache_truth.py` OK、`verify_abnormal.py` OK（5 项）、`verify_m0_summary.py` OK（+5 负例）、`verify_policy_schema.py`（`2 valid / 14 rejected`）、`verify_report_schema.py`（`safe.rs` 4/4 + `9 accepted / 167 rejected`）、`verify_exporters.py`（`3 reviewed packages / 3 simulated changes detected`）、`verify_delivery.py`（`3 clean accepted / 1 incomplete / 33 mutations blocked`） |
| 桌面原生层格式/Clippy/单测 | `desktop/src-tauri`: `cargo fmt --check`、`cargo clippy --release --offline --locked --all-targets -- -D warnings`、`cargo test --release --offline --locked` | 通过（**17 passed / 0 failed / 1 ignored**；ignored 隔离桌面用例由下方 `native_shell.py` 实测） |
| 桌面前端构建与 Playwright E2E | `desktop`: `npm.cmd run build -- --logLevel warn`、`npm.cmd test -- --timeout 9500` | 通过（**25 passed / 0 failed**，含无障碍、复查、防误解文案） |
| 真实 WebView2 隔离桥与三端一致性 | `python desktop/tests/native_shell.py` | 通过（`t01-clean`(0)、`t11-diff`(3)、`t06-leak`(3) Desktop/CLI/Core 3/3 逐字段一致，T14/T15/T16/生产隔离全通过） |
| 离线候选包隔离安装/启停/卸载 | `python tools/verify_candidate.py` | 通过（断网解压、安装、SHA-256 校验、桌面冷启动与重启关闭、已安装 CLI 核验、零残留卸载） |
| 零外发与落盘隐私审计 | `python tools/verify_network_disk.py` | 通过（代理出站 `0`、外部 TCP `0`、应用自身非 WebView2 落盘 `0`、WebView2 124/128 系统文件及诊断/摘要 0 敏感标记泄露、残留 `.tmp`/`.dmp` `0`） |
| T01～T18 真值与确定性回归 | `python tools/verify_t01_t18.py` | 通过（17 组双跑排序 100% 一致，预期阳性 9/9 检出 0 漏报，4 组干净对照 0 高风险误报，7 组缺口/损坏均非 0 退出） |
| 10 万行性能与取消基线 | `python tools/bench_perf.py --runs 20 --cancel-runs 20`（见 [PERF-BASELINE.md](./PERF-BASELINE.md)） | 达标（最坏组热 P95 `6.053 s` ≤ 15 s、峰值 `187.04 MiB` ≤ 512 MiB、取消 P95 `0.003 s` ≤ 1 s） |
| 交付文档干净目录复现 | 按 `README.md` 与 `docs/CLI.md` 独立临时目录实测 | 通过（`0 clear`、`1 fix`、`3 review`、`4 review` 全匹配，6 份文档 0 断链） |

## 4. F01～F13 首版功能验收矩阵

| 需求 | 名称 | 核心证据与测试 | 状态 |
|---|---|---|---|
| F01 | 双文件导入与角色隔离 | `inputs.rs`、`container.rs`、`files_tests.rs`、`import.spec.ts`、`limits_readonly.rs`、`verify_candidate.py` | 通过 |
| F02 | 表头识别与选区绑定 | `headers.rs`、`binding.rs`、`area.spec.ts` | 通过 |
| F03 | 禁发字段语义与防误报 | `fields.rs`、`styles.rs`、`fields.spec.ts` | 通过 |
| F04 | OOXML 包结构盘点与异常容错 | `catalog.rs`、`workbook.rs`、`stream.rs`、`xml.rs`、`verify_abnormal.py` | 通过 |
| F05 | 工作表可见性与共享字符串 | `visibility.rs`、`sheets.rs`、`strings.rs`、`cells.rs` | 通过 |
| F06 | 数据透视表缓存扫描 | `pivot.rs`、`verify_cache_truth.py`、`bench_perf.py` | 通过 |
| F07 | 附加文本与未支持对象覆盖 | `catalog.rs`、`safe.rs`、`plan.spec.ts` | 通过 |
| F08 | 统计口径配置与发布绑定 | `policy.rs`、`plan_tests.rs`、`plan.spec.ts` | 通过 |
| F09 | 独立重算、精确分制与组间相抵 | `stats.rs`、`published.rs`、`formulas.rs`、`differential.rs`、`verify_truth.py` | 通过 |
| F10 | 四维结论、安全摘要与防误解 | `assessment.rs`、`safe.rs`、`golden.rs`、`verify_report_schema.py`、`clarity.spec.ts`、`docs/RULES-CATALOG.md` | 通过 |
| F11 | 修改后同会话复查与 T14 基线 | `baseline.rs`、`compare.rs`、`recheck.rs`、`recheck.spec.ts`、`native_shell.py` | 通过 |
| F12 | CLI 自动化门禁与合成回归脚本 | `check.rs`、`validate.rs`、`inspect.rs`、`parity.rs`、`verify_policy_schema.py`、`verify_delivery.py`、`verify_exporters.py` | 通过（本机实跑 `synthetic.yml` 全步骤；远端托管 CI 经用户授权豁免） |
| F13 | 离线零外发、只读与任务控制 | `limits_readonly.rs`、`verify_network_disk.py`、`verify_candidate.py`、`jobs.rs`、`a11y.spec.ts` | 通过 |

详细 T01～T18 用例回归见 [TRUTH-MATRIX.md](./TRUTH-MATRIX.md)。

## 5. 经用户授权的验收范围调整记录（如实保留，不伪造）

1. **M6-08 远端 GitHub Actions 托管机豁免**：
   - 实测事实：在提交 `c128c163319fd221bd54fab1e18833655c01cb1a` 上触发的远端 `Synthetic checks`（运行编号 `52246637698`，Job `161568108914`）因 GitHub 账户计费限制零步骤失败（`steps: []`）。
   - 用户授权调整：为避免私有仓库付费且不提前转公有，用户明确授权豁免远端付费托管 CI，改由本机隔离 Python 3.11.9 虚拟环境完整安装 `tools/requirements-ci.txt` 锁定 wheel 并实跑 `.github/workflows/synthetic.yml` 的全部步骤（100% 通过，见第 3 节）。后续若恢复免费额度或完成 `PUBLIC.md` 公开后，可再补跑远端 Actions 记录。
2. **M6-06 真人现场观察环节取消**：
   - 按用户明确指令取消 5 位真人观察环节，改由系统性防误解文案修订与 Playwright 自动化核验（`clarity.spec.ts` 3 项通过），无诱导试用脚本仍保留于 [USABILITY-TEST.md](./USABILITY-TEST.md)。

## 6. 未宣称支持边界与后续未启用路线

- **未测平台**：Windows 10 x64、macOS 与 Linux 尚未实机验证，当前仅宣称支持 Windows 11 x64（已写入 [SUPPORT-AND-LIMITS.md](./SUPPORT-AND-LIMITS.md) 与 [INSTALL-WINDOWS.md](./INSTALL-WINDOWS.md)）。
- **非 Excel 导出器**：T18 当前覆盖 Microsoft Excel 16.0 build 20625 实机导出及语义等价改写；WPS、LibreOffice 实机样本待取得后增量补验。
- **后续增量能力与公开状态**：在首版基础上，后续已补齐规则模板管理、策略迁移、Rust SDK、图表/线程批注/外链缓存/绘图文字 4 个扩展检测器、多维分组与舍入容差、单文件检查（`scan-single`）、明细替换一致性核验、中英文双语桌面界面（系统语言自动检测 + 设置自由切换）及 [MITNC-1.1](../LICENSE) 许可文件。
