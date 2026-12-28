# SheetProof 其他桌面平台可行性评估与验证记录（X2-04）

> **核心结论**：截至当前评估，**仅 Windows 11 x64 完成实机构建、只读、断网、三端一致与安装卸载验证**；**Windows 10 x64、macOS（arm64/x86_64）与 Linux（x86_64/aarch64）均明确列为「未验证」，绝不直接复制 Windows 支持承诺。**

## 1. 逐平台实测状态与阻塞矩阵

| 平台 | 实际构建状态 | 只读与路径保护 | 断网与落盘实测 | 三端一致性 | 当前状态 | 阻塞与前置条件 |
|---|---|---|---|---|---|---|
| **Windows 11 x64** (`NT 10.0.26300.0`) | 已通过（`rustc 1.97.1`，WebView2 `159.0.4402.78`） | 已验证（Win32 ACL 只读、重解析点/UNC/云占位拒绝） | 已验证（出站 `0`、敏感泄露 `0`） | 已验证（Desktop/CLI/Core 3/3 一致） | **已实测支持** | — |
| **Windows 10 x64** | 未实测 | 未实测 | 未实测 | 未实测 | **未验证** | 缺少独立 Win10 x64 实机与离线 WebView2 安装器实测 |
| **macOS（arm64 / x86_64）** | 未构建（本机仅装 `x86_64-pc-windows-msvc` 目标） | 未实现 POSIX/APFS 层 | 未实测 | 未实测 | **未验证** | 缺 macOS 实机与 Apple 工具链；需补 POSIX 只读/防符号链接/iCloud dataless 校验与 `NSOpenPanel`/`NSSavePanel` 适配 |
| **Linux（x86_64 / aarch64）** | 未构建（本机仅装 `x86_64-pc-windows-msvc` 目标） | 未实现 POSIX 层 | 未实测 | 未实测 | **未验证** | 缺 Linux 实机；需补 `O_NOFOLLOW`/`statfs` 本地盘校验、XDG Portal 文件对话框与 WebKitGTK 4.1 离线打包策略 |

## 2. 代码库跨平台边界审计（实测清点）

对 `crates/` 与 `desktop/src-tauri/src/` 执行全量源码审计：

1. **纯平台无关核心（已可跨平台复用）**：
   - OOXML ZIP32 流式解包与 XML 解析（`package/container.rs`、`xml.rs`、`relations.rs`、`workbook.rs`、`catalog.rs`）
   - 单元格解码、样式、共享字符串、表头探测与选区绑定（`spreadsheet/*`）
   - 全部隐私索引、透视缓存、批注/属性/公式文本、X1 四类扩展检测器（图表/线程批注/外链/绘图）、单文件结构检查（`single_file.rs`）与明细对照（`detail_diff.rs`）
   - 全部统计重算、多维类型化分组、受限筛选与无浮点精确舍入容差（`stats/*`）
   - 本次审计同步发现并修复了一处真实跨平台依赖问题：`single_file.rs` 无条件使用了 `sha2`，此前 `sha2` 仅声明在 `[target.'cfg(windows)'.dependencies]` 中；现已提升至 `crates/sheetproof-core/Cargo.toml` 通用 `[dependencies]`（零新增外部 crate，`Cargo.lock` 不变）。
2. **当前绑定 Windows 的原生适配层（需逐平台重写，不可照搬）**：
   - **文件句柄与只读本地校验（`crates/sheetproof-core/src/package/input.rs`）**：当前依赖 Win32 `GetFileAttributesW`、`FILE_FLAG_OPEN_REPARSE_POINT`、`FILE_ATTRIBUTE_OFFLINE` / 云占位符标志及 `GetFileInformationByHandle` 文件唯一标识。
     - **macOS 所需实现**：`open(O_RDONLY | O_NOFOLLOW | O_CLOEXEC)` + `fstat` (`st_dev`, `st_ino` 防同文件与中途替换) + `fstatfs` 拒绝网络挂载（SMB/NFS/AFP）+ 检查 `SF_DATALESS` 拒绝 iCloud 按需下载占位文件。
     - **Linux 所需实现**：`open(O_RDONLY | O_NOFOLLOW | O_CLOEXEC)` + `fstat` (`st_dev`, `st_ino`) + `fstatfs` 拒绝 `NFS_SUPER_MAGIC`/`CIFS_MAGIC_NUMBER`/`SMB2_SUPER_MAGIC`/`FUSE` 远程挂载；使用 `fs::OpenOptions` 原子 `rename`/防覆盖写入。
   - **桌面文件选择与新建另存（`desktop/src-tauri/src/{import,save,template}.rs`）**：当前直接调用 Win32 `GetOpenFileNameW` / `GetSaveFileNameW`。
     - **macOS 所需实现**：调用原生 `NSOpenPanel` / `NSSavePanel`（或在隔离沙箱下结合 Security-Scoped Bookmarks），关闭最近文档记录。
     - **Linux 所需实现**：调用 XDG Desktop Portal (`org.freedesktop.portal.FileChooser`)，处理 Flatpak/桌面环境路径映射差异。
   - **CLI 中断信号（`crates/sheetproof-cli/src/check.rs`）**：当前使用 Win32 `SetConsoleCtrlHandler`；POSIX 需改用 `SIGINT`/`SIGTERM` 原子取消位。
   - **安全随机数与本地导出（`report/safe.rs`、`report/export.rs`、`engine/session.rs`）**：核心逻辑本身不依赖 Win32，仅当前以 `#[cfg(windows)]` 门控并依赖 `package/input.rs` 的 `InputPair`/`SelectedInput` 抽象；抽象出 `PlatformFile` trait 后可统一解除 `#[cfg(windows)]` 限制。

## 3. 运行时与离线安装包差异

| 维度 | macOS | Linux |
|---|---|---|
| WebView 运行时 | 系统内置 `WKWebView`（无需随包携带，但仍需独立复测 `WKWebsiteDataStore.nonPersistent()` 的落盘边界） | 依赖系统 `WebKitGTK 4.1`（不同发行版版本差异大，离线终端可能缺少依赖库） |
| 离线分发与签名 | `.app` + `.dmg`，正式分发需要 Apple Developer ID 签名与公证（Notarization），否则 Gatekeeper 拦截 | `.deb` / `.rpm` / AppImage；需评估离线库依赖与沙箱隔离 |
| 隔离自动化测试 | 无法复用 Windows `CreateDesktopW`；需在受控 macOS Runner 上以无外网沙箱 + `pf`/代理监测复跑 | 可在无网络命名空间（`unshare -rn`）+ `Xvfb` 下复跑断网与落盘审计 |

## 4. 进入「已支持」状态的硬性门槛

任意新增平台（含 Windows 10 x64、macOS、Linux）必须在该目标实机上独立完成并归档以下 5 项证据，否则一律维持「未验证」：
1. 离线构建与原生安装包安装/启停/零残留卸载通过；
2. 黄金样本（`t01-clean`、`t11-diff`、`t06-leak`、T14 复查、T15 脱敏、T16 只读与超限）三端（Core/CLI/Desktop）逐字段一致；
3. 只读目录、符号链接、远程挂载、云占位文件与防覆盖另存逐项通过；
4. 网络监测确认出站请求为 `0`，WebView 系统运行时目录逐文件扫描确认敏感标记泄露为 `0`；
5. 按 [PERF-BASELINE.md](./PERF-BASELINE.md) 同口径测量 10 万行耗时、峰值内存与取消响应。
