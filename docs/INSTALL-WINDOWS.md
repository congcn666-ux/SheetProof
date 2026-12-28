# SheetProof Windows x64 离线候选包说明

## 支持与实测平台

| 平台 | 当前状态 | 实测环境说明 |
|---|---|---|
| Windows 11 x64 | 已实测 | `Microsoft Windows NT 10.0.26300.0`，WebView2 Runtime `159.0.4402.78` |
| Windows 10 x64 | **未实测（暂不宣称已支持）** | 需在独立 Windows 10 x64 机器上补做安装、启动、重启、核验与卸载实测后再更新 |

## 离线 WebView2 依赖策略

- `desktop/src-tauri/tauri.conf.json` 已将 `bundle.windows.webviewInstallMode.type` 显式设为 `skip`，禁用联网引导下载器（`downloadBootstrapper`）。
- 桌面与安装脚本绝不在安装或运行期访问外网下载 WebView2、字体或应用更新。
- 面向无 WebView2 Runtime 的纯离线终端，分发方可通过 `python tools/package_windows.py --webview2-installer <MicrosoftEdgeWebView2RuntimeInstallerX64.exe>` 将微软官方离线安装器一并打包到 `deps/` 目录，`install.ps1` 会先校验 SHA-256 再离线静默安装。

## 离线构建候选包

在已缓存锁定依赖的 Windows x64 构建环境中运行：

```powershell
python tools/package_windows.py
```

输出位于 `.gitignore` 忽略目录 `scratch/candidate/`：
- `sheetproof-0.1.0-win-x64/`：展开后的候选目录
- `sheetproof-0.1.0-win-x64.zip`：离线归档包

候选包内容清单：
- `sheetproof-desktop.exe`：离线生产桌面应用（不含测试探针、调试工具、更新器、任意文件系统或外部 shell 插件）
- `sheetproof.exe`：独立命令行核验工具
- `install.ps1` / `uninstall.ps1`：每用户离线安装与卸载脚本
- `MANIFEST.json`：版本号、Git SHA、工具链版本、WebView2 离线策略与各文件 SHA-256
- `OFFLINE-INSTALL.txt`：离线安装与卸载指引

## 安装与卸载

安装（默认安装到 `%LOCALAPPDATA%\Programs\SheetProof`，创建开始菜单快捷方式与当前用户卸载项）：

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\install.ps1
```

卸载（仅删除清单内安装文件、快捷方式及当前用户卸载项，不触碰任何用户工作簿）：

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "<安装目录>\uninstall.ps1" -InstallDir "<安装目录>"
```

## 隔离自动化验收

```powershell
python tools/verify_candidate.py
```

该脚本在独立临时目录和隔离 Windows 桌面（阻断代理与外部 DNS 解析）中完成：离线解压 → 隔离安装 → 逐文件 SHA-256 核对 → 生产桌面应用断网启动与关闭 → 重启与关闭 → 已安装 CLI 核验 T01 基线 → 彻底卸载并验证零残留。

更多内容见 [项目总览](../README.md)、[命令行用法](./CLI.md) 与 [支持矩阵、限制与隐私说明](./SUPPORT-AND-LIMITS.md)。
