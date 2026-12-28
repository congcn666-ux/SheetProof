<div align="center">

# SheetProof

**离线、只读的 Excel（`.xlsx`）隐私残留核验与统计一致性验证引擎**

*在对外发布表格之前，于本机精准揪出透视表缓存、隐藏工作表、未引用共享字符串及汇总数据错误。*

[English](README.md) · [简体中文](README.zh-CN.md)

[![CI](https://github.com/congcn666-ux/SheetProof/actions/workflows/synthetic.yml/badge.svg)](https://github.com/congcn666-ux/SheetProof/actions/workflows/synthetic.yml)
[![License: MITNC-1.1](https://img.shields.io/badge/License-MITNC--1.1-blue.svg)](LICENSE)
[![Platform: Windows 11 x64](https://img.shields.io/badge/Platform-Windows%2011%20x64-0078D6.svg)](docs/SUPPORT-AND-LIMITS.md)
[![Offline & Read-Only](https://img.shields.io/badge/Privacy-100%25%20%E7%A6%BB%E7%BA%BF%E5%8F%AA%E8%AF%BB-08775f.svg)](docs/SUPPORT-AND-LIMITS.md)

</div>

---

## 为什么需要 SheetProof？

在 Excel 里删除身份证号、手机号、银行卡号，或者隐藏原始明细工作表，**并不意味着隐私数据已经从 `.xlsx` 文件里消失**。

大量真实信息泄露事件都源于：对外公开的汇总表格内部仍残留着底层个人数据：

- **数据透视表缓存**（`pivotCacheDefinition` 字典与 `pivotCacheRecords` 记录）：即使删除了原始明细表，缓存中依然可能保存着成百上千条原始个人记录
- **隐藏 / 深度隐藏工作表**（`hidden` / `veryHidden`）、隐藏行与隐藏列
- **未引用的共享字符串**（`sharedStrings.xml`）编辑残留
- **图表缓存、新式线程批注与人员信息、绘图形状文字、外链离线缓存**

与此同时，手工脱敏汇总极易出现**统计差错**（人数漏算/重复、金额精度漂移，甚至各组一正一负相抵导致总计看似正确但分组错误）。

**SheetProof** 将你的**内部原表**与**准备发出的公示文件**在本机离线只读对照，一站式定位深层 OOXML 隐私残留，并独立重算公开人数与精确分制金额。

---

## 软件界面截图

### 双工作簿选择（支持中英文双语，自动跟随系统语言并可在「设置」中自由切换）

![SheetProof 中文首页截图](docs/assets/screenshot-home-zh.png)

### 核验结果页（透视缓存证据链、隐藏表残留、统计差异与未覆盖图片提醒）

![SheetProof 中文核验结果截图](docs/assets/screenshot-results-zh.png)

---

## 核心能力

- **100% 本机离线与只读保护**：零遥测、零联网请求、零自动更新、零文件上传；输入工作簿以只读方式打开，并在扫描前后通过 SHA-256 校验确保原文件字节零修改。
- **深度 OOXML 隐私残留检测**：
  - 可见工作表、隐藏工作表、深度隐藏工作表、隐藏行列与公式保存值
  - 透视表缓存字典、直接缓存记录、索引引用还原、多透视表共享同一缓存及部件合法改名
  - 未引用共享字符串、传统批注、文档属性、超链接与公式文本常量
  - 图表系列/分类/数值缓存、线程批注与人员元数据、绘图文字/替代文字、外链离线缓存（全程零外连）
- **独立统计口径重算**：
  - 不盲信 Excel 公式缓存，独立按组和总计行重算
  - 精确整数分制 / 任意精度十进制运算，彻底避免浮点漂移
  - 自动识别总计一致但组间正负相抵的隐蔽错误
  - 支持明细行数 / 主键组内去重 / 全局去重、多维复合分组键与显式舍入容差策略
- **诚实覆盖与防误放行机制**：
  - 未扫描对象（如未做 OCR 的图片、嵌入二进制对象、数据模型等）明确列为人工复核，绝不静默报“通过”
  - 强制 ZIP/XML 解压上限、内存预算与超时控制，防止压缩炸弹或异常崩溃
  - 导出的外发摘要 JSON 自动剥离原值、本地路径、工作表名、列名和组名
- **中英文双语桌面端**：
  - 启动时根据操作系统语言自动选择中文或英文（中文系统默认简体中文，其他系统默认英文）
  - 随时可在顶部 **设置** 中切换「跟随系统语言 / 简体中文 / English」，立即生效
- **命令行（CLI）与无 GUI Rust SDK**：
  - 提供明确退出码（`0` 通过、`1` 需修改、`2` 参数/格式/规则错误、`3` 需人工复核、`4` 覆盖缺口或读取失败、`5` 已取消），可直接接入自动化流水线
  - 提供 `scan-single` 单文件结构检查子命令（独立输出契约，不替代双表核验）
  - 提供纯 Rust `sheetproof-core` 核心库，零 Tauri/GUI 依赖

---

## 安装与部署指南

### 方式一：下载 Windows x64 离线包（推荐）

1. 前往 [GitHub Releases](https://github.com/congcn666-ux/SheetProof/releases/latest) 下载最新版 `sheetproof-0.1.0-win-x64.zip` 与 `SHA256SUMS.txt`。
2. 在 PowerShell 中校验 SHA-256：
   ```powershell
   Get-FileHash .\sheetproof-0.1.0-win-x64.zip -Algorithm SHA256
   ```
3. 解压后执行用户级离线安装脚本（无需管理员权限、不联网）：
   ```powershell
   powershell -NoProfile -ExecutionPolicy Bypass -File .\install.ps1
   ```
   也可以直接从解压目录双击运行 `sheetproof-desktop.exe` 或使用命令行 `sheetproof.exe`。

> **运行前提**：本机需具备 Microsoft Edge WebView2 Runtime（Windows 11 默认自带）。SheetProof 安装与运行绝不联网下载组件。更多离线部署与零残留卸载说明见 [docs/INSTALL-WINDOWS.md](docs/INSTALL-WINDOWS.md)。

### 方式二：从源码编译部署

**环境要求**：
- Rust `1.85+`（CI 锁定版本 `1.97.1`）与 Windows MSVC 构建工具
- Node.js `20+`（构建桌面前端界面）

```powershell
# 1. 运行核心与命令行测试并编译 CLI
cargo test --workspace --locked -- --include-ignored
cargo build --release --locked -p sheetproof-cli

# 2. 构建桌面前端与 Tauri 桌面程序
Push-Location desktop
npm ci
npm run build
Pop-Location
cargo build --release --locked --manifest-path desktop/src-tauri/Cargo.toml

# 3. （可选）打包完整的 Windows x64 离线压缩包
python tools/package_windows.py
```

---

## 命令行（CLI）使用示例

### 双表核验（原表对照发布表）

```powershell
# 使用保存的规则 JSON 执行核验，并导出不含原值和路径的外发摘要
sheetproof check `
  --source fixtures/synthetic/m0-02-source.xlsx `
  --published fixtures/synthetic/m3-05-exact.xlsx `
  --policy fixtures/policies/t01.json `
  --report summary.json
```

### 单文件结构筛查（无原表时）

```powershell
# 检查隐藏表、隐藏行列、透视缓存、未引用共享字符串及受限格式候选
sheetproof scan-single --file fixtures/synthetic/m0-03-pivot-hidden.xlsx
```

（单文件模式使用独立契约 `sheetproof.single_file.v1`，明确标明无原表与统计真值，不可用于放行双表发布门禁。）

### 常用子命令与退出码

- `sheetproof inspect --source <原表.xlsx> --published <发布表.xlsx>` — 双文件只读结构探测
- `sheetproof validate --source <原表.xlsx> --published <发布表.xlsx> --policy <规则.json>` — 校验规则绑定是否有效

| 退出码 | 含义 |
|---:|---|
| `0` | 通过：所选支持范围内未发现隐私泄露和统计差异 |
| `1` | 需修改：检出高风险隐私残留或统计差异 |
| `2` | 参数错误、文件格式不支持或规则绑定失效 |
| `3` | 需人工复核：存在疑似匹配或图片等不支持自动判定的对象 |
| `4` | 核验未完整执行、部件读取失败或超出资源预算 |
| `5` | 用户主动取消 |

详细参数、Schema 与规则编号见 [docs/CLI.md](docs/CLI.md) 与 [docs/RULES-CATALOG.md](docs/RULES-CATALOG.md)。

---

## Rust SDK 集成

可直接引入 `sheetproof-core` 将隐私核验与统计重算嵌入自研 Rust 服务或批处理工具，无需任何 GUI 依赖。参考独立消费端示例 [examples/sdk-consumer](examples/sdk-consumer/src/main.rs)：

```powershell
Push-Location examples/sdk-consumer
cargo run --locked
Pop-Location
```

---

## 项目目录结构

```text
├── crates/
│   ├── sheetproof-core/   # 只读 OOXML 解析、隐私检测器、精确统计引擎与 SDK
│   └── sheetproof-cli/    # 命令行工具与 CI 退出码契约
├── desktop/               # 中英文双语 React + TypeScript 界面与 Tauri v2 桌面壳
├── examples/
│   └── sdk-consumer/      # 无 GUI 外部 Rust SDK 调用示例
├── fixtures/              # 纯虚构合成样本、规则与独立真值（零真实数据）
├── schemas/               # policy-v1 与 report-v1 JSON Schema
├── tools/                 # 离线打包、自动化验证与性能压测脚本
└── docs/                  # 安装手册、CLI 文档、规则目录、支持边界与压测报告
```

---

## 平台支持与边界

| 平台 | 当前状态 | 说明 |
|---|---|---|
| **Windows 11 x64** | **已实测支持** | 已完成离线打包、零网络与落盘审计、10 万行压测（最坏 P95 `6.05s`，峰值 `187 MiB`） |
| **Windows 10 x64** | 未实测 | 需独立 Windows 10 实机补测（[docs/PLATFORM-FEASIBILITY.md](docs/PLATFORM-FEASIBILITY.md)） |
| **macOS / Linux** | 未验证 | Rust 核心跨平台，桌面端系统适配尚未在 macOS/Linux 实机验证 |
| **浏览器 WASM** | 暂缓支持 | 已完成分块读取可行性验证，因 `wasm32` 内存上限与扩展侧信道风险暂缓正式支持（[docs/BROWSER-WASM-FEASIBILITY.md](docs/BROWSER-WASM-FEASIBILITY.md)） |

完整说明：[支持矩阵与隐私承诺](docs/SUPPORT-AND-LIMITS.md) · [性能基线报告](docs/PERF-BASELINE.md) · [许可与贡献指南](docs/LICENSES-AND-CONTRIBUTING.md)

---

## 许可证

本项目采用 **MIT + No Capture License (MITNC-1.1)**（`SPDX-License-Identifier: LicenseRef-MITNC-1.1`）。该源码可用协议向普通开发者、研究者与商业用户授予类 MIT 宽松使用权，同时对符合排除条款的 AI 捕获方保留文本与数据挖掘及使用权。

完整条款见 [LICENSE](LICENSE)，第三方依赖许可归属见 [docs/LICENSES-AND-CONTRIBUTING.md](docs/LICENSES-AND-CONTRIBUTING.md)。
