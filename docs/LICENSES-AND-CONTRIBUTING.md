# 许可说明、依赖清单与虚构复现指南

## 1. 项目许可状态

- 本项目自身代码、文档与资源采用 **MIT + No Capture License (MITNC-1.1)**（`SPDX-License-Identifier: LicenseRef-MITNC-1.1`），完整条款见仓库根目录 [LICENSE](../LICENSE)。
- `Cargo.toml`、`desktop/src-tauri/Cargo.toml` 与 `desktop/package.json` 均已指向根目录 `LICENSE`。所有第三方依赖均按其原始许可证保留归属与声明。

## 2. 第三方依赖许可汇总

以下统计于当前锁定依赖（`Cargo.lock`、`desktop/src-tauri/Cargo.lock`、`desktop/package-lock.json`），使用 `--offline --locked` 实测提取，**无任何 GPL / AGPL 强著佐权依赖**：

### 2.1 Rust 核心工作区（`sheetproof-core` + `sheetproof-cli`，共 70 个外部 crate 实例）

| 许可表达式 | crate 实例数 |
|---|---:|
| `MIT OR Apache-2.0` / `Apache-2.0 OR MIT` / `MIT/Apache-2.0` | 51 |
| `MIT` | 7 |
| `Unlicense OR MIT` | 3 |
| `(MIT OR Apache-2.0) AND Unicode-3.0` | 2 |
| `Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT` | 2 |
| `Zlib` / `Zlib OR Apache-2.0 OR MIT` | 2 |
| `Apache-2.0` | 1 |
| `(Apache-2.0 OR MIT) AND BSD-3-Clause` | 1 |
| `MIT OR Apache-2.0 OR LGPL-2.1-or-later`（按宽松项选用 MIT/Apache-2.0） | 1 |

### 2.2 Rust 桌面壳（`desktop/src-tauri`，Windows x64 依赖树，共 230 个外部 crate）

提取命令：`cargo metadata --format-version 1 --offline --locked --filter-platform x86_64-pc-windows-msvc --manifest-path desktop/src-tauri/Cargo.toml`

- 绝大部分（225 个）为 `MIT`、`Apache-2.0`、`Unicode-3.0`、`Zlib`、`0BSD`、`CC0-1.0`、`Unlicense` 及其宽松多选组合。
- 含 5 个文件级弱著佐权 `MPL-2.0` crate（均来自 Tauri/WebView 工具链传递依赖，原样使用、未修改其源码）：`cssparser@0.38.0`、`cssparser-macros@0.7.1`、`dtoa-short@0.3.5`、`option-ext@0.2.0`、`selectors@0.41.0`。

### 2.3 桌面前端 npm 依赖（`desktop/package-lock.json`）

- **生产构建运行时包（8 个）**：
  - `MIT`（5）：`react@19.3.1`、`react-dom@19.3.1`、`scheduler@0.28.0`、`@types/react@19.3.4`、`csstype@3.2.4`
  - `Apache-2.0 OR MIT`（1）：`@tauri-apps/api@2.13.0`
  - `ISC`（1）：`lucide-react@1.96.0`
  - `OFL-1.1`（1）：`@fontsource-variable/noto-sans-sc@6.0.0`（离线打包中文字体）
- **含开发与测试工具的全部锁包（58 个）**：`MIT`（36）、`MPL-2.0`（12，仅测试工具链）、`Apache-2.0`（5）、`ISC`（2）、`Apache-2.0 OR MIT`（1）、`BSD-3-Clause`（1）、`OFL-1.1`（1）。

## 3. 虚构复现与贡献规范

### 3.1 严格禁止提交真实数据

任何 Issue、Pull Request、提交记录、测试样本、日志或截图中，**严禁包含**：
- 真实学生/员工/客户工作簿或其裁剪片段；
- 真实身份证号、学号、手机号、银行卡号、姓名、邮箱、单位名称；
- 本机真实用户名路径（如 `C:\Users\<真实姓名>\...`）、内网地址或凭据；
- 未经审查清除作者/公司/最后修改者属性的办公软件原始导出元数据。

### 3.2 如何构造最小虚构复现包

1. 优先直接复用 [合成样本台账](../fixtures/LEDGER.md) 中的已有虚构文件（如 `m0-02-source.xlsx`、`m0-03-pivot-hidden.xlsx`、`m3-05-exact.xlsx`）。
2. 如需新样本，请使用明显虚构的数据（例如 `甲院` / `乙院`、`S001` / `S002`、随机虚构金额），并确认 `docProps/core.xml` 与 `docProps/app.xml` 中不含真实作者、公司或路径信息。
3. 提交问题报告时请附上：
   - 最小虚构原表、发布表与规则 JSON（确认表头无敏感业务词）；
   - 运行的精确命令或桌面操作步骤；
   - 实际退出码、标准错误枚举码与外发摘要 JSON；
   - 操作系统版本（如 `Windows 11 x64`）、WebView2 Runtime 版本及候选包 `MANIFEST.json` 中的 Git SHA。

### 3.3 本地开发与回归验证命令

```powershell
# 核心与 CLI 格式化、全量测试（含 Windows ACL 只读目录用例）与 Clippy
cargo fmt --check
cargo test --offline --locked --workspace -- --include-ignored
cargo clippy --offline --locked --workspace --all-targets -- -D warnings

# 桌面原生层（在 desktop/src-tauri 目录）
cargo fmt --check
cargo test --release --offline --locked
cargo clippy --release --offline --locked --all-targets -- -D warnings

# 桌面前端构建与 Playwright 界面/无障碍/防误解回归（在 desktop 目录）
npm.cmd run build -- --logLevel warn
npm.cmd test -- --timeout 9500

# 真实 WebView2 隔离桥与三端一致性测试
python desktop/tests/native_shell.py

# 离线打包、安装验证、网络落盘监测与全量真值回归
python tools/package_windows.py
python tools/verify_candidate.py
python tools/verify_network_disk.py
python tools/verify_t01_t18.py
```

### 3.4 安全与隐私问题报告

如发现疑似隐私漏报、外发摘要意外包含原值/路径、只读破坏或越权落盘问题：
- 请勿在公开频道贴出含真实敏感信息的样本；
- 构造最小虚构复现样本，标注复现步骤、引擎版本及影响范围后私下反馈给项目维护者。
