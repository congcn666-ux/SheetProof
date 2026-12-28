"""Build an offline Windows x64 candidate package for SheetProof (desktop + CLI).

All builds run offline with locked dependencies. The package never downloads
WebView2 or updates at install or runtime.
"""

import argparse
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import zipfile


ROOT = Path(__file__).resolve().parents[1]
DESKTOP = ROOT / "desktop"
TAURI = DESKTOP / "src-tauri"
VERSION = "0.1.0"

INSTALL_PS1 = r"""param(
    [string]$InstallDir = (Join-Path $env:LOCALAPPDATA 'Programs\SheetProof'),
    [switch]$Isolated
)
$ErrorActionPreference = 'Stop'

$PackageRoot = Split-Path -Parent $MyInvocation.MyCommand.Path
$ManifestPath = Join-Path $PackageRoot 'MANIFEST.json'
if (-not (Test-Path -LiteralPath $ManifestPath)) {
    throw 'MANIFEST.json missing from candidate package.'
}
$Manifest = Get-Content -LiteralPath $ManifestPath -Raw -Encoding UTF8 | ConvertFrom-Json

function Get-WebView2Version {
    foreach ($key in @(
        'HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}',
        'HKLM:\SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}',
        'HKCU:\Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}'
    )) {
        $prop = Get-ItemProperty -Path $key -ErrorAction SilentlyContinue
        if ($prop -and $prop.pv -and $prop.pv -ne '0.0.0.0') {
            return [string]$prop.pv
        }
    }
    return $null
}

$wv2 = Get-WebView2Version
if (-not $wv2) {
    $offlineWv2 = Join-Path $PackageRoot 'deps\MicrosoftEdgeWebView2RuntimeInstallerX64.exe'
    if (Test-Path -LiteralPath $offlineWv2) {
        Write-Host 'Installing bundled offline WebView2 Runtime...'
        $proc = Start-Process -FilePath $offlineWv2 -ArgumentList '/silent', '/install' -Wait -PassThru
        if ($proc.ExitCode -ne 0) {
            throw "Offline WebView2 installer exited with code $($proc.ExitCode)."
        }
        $wv2 = Get-WebView2Version
    }
    if (-not $wv2) {
        throw 'WebView2 Runtime is not installed and no offline WebView2 installer was bundled. SheetProof will not download dependencies online.'
    }
}

function Get-Sha256Hex([string]$Path) {
    $sha = [System.Security.Cryptography.SHA256]::Create()
    $stream = [System.IO.File]::OpenRead($Path)
    try {
        $bytes = $sha.ComputeHash($stream)
        return ([System.BitConverter]::ToString($bytes) -replace '-', '').ToLowerInvariant()
    } finally {
        $stream.Dispose()
        $sha.Dispose()
    }
}

New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
foreach ($entry in $Manifest.files) {
    $src = Join-Path $PackageRoot $entry.path
    if (-not (Test-Path -LiteralPath $src)) {
        throw "Package file missing: $($entry.path)"
    }
    $actual = Get-Sha256Hex $src
    if ($actual -ne $entry.sha256) {
        throw "SHA-256 mismatch for $($entry.path)"
    }
    $dst = Join-Path $InstallDir $entry.path
    $dstParent = Split-Path -Parent $dst
    if ($dstParent) {
        New-Item -ItemType Directory -Path $dstParent -Force | Out-Null
    }
    Copy-Item -LiteralPath $src -Destination $dst -Force
}
Copy-Item -LiteralPath $ManifestPath -Destination (Join-Path $InstallDir 'MANIFEST.json') -Force
Copy-Item -LiteralPath (Join-Path $PackageRoot 'uninstall.ps1') -Destination (Join-Path $InstallDir 'uninstall.ps1') -Force

if (-not $Isolated) {
    $shortcutDir = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\SheetProof'
    New-Item -ItemType Directory -Path $shortcutDir -Force | Out-Null
    $shell = New-Object -ComObject WScript.Shell
    $lnk = $shell.CreateShortcut((Join-Path $shortcutDir 'SheetProof.lnk'))
    $lnk.TargetPath = Join-Path $InstallDir 'sheetproof-desktop.exe'
    $lnk.WorkingDirectory = $InstallDir
    $lnk.Save()

    $uninstKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\SheetProof'
    New-Item -Path $uninstKey -Force | Out-Null
    Set-ItemProperty -Path $uninstKey -Name 'DisplayName' -Value 'SheetProof'
    Set-ItemProperty -Path $uninstKey -Name 'DisplayVersion' -Value $Manifest.version
    Set-ItemProperty -Path $uninstKey -Name 'InstallLocation' -Value $InstallDir
    Set-ItemProperty -Path $uninstKey -Name 'UninstallString' -Value "powershell.exe -NoProfile -ExecutionPolicy Bypass -File `"$(Join-Path $InstallDir 'uninstall.ps1')`" -InstallDir `"$InstallDir`""
}

Write-Host "Installed SheetProof $($Manifest.version) to $InstallDir (WebView2 $wv2)."
"""

UNINSTALL_PS1 = r"""param(
    [string]$InstallDir = (Join-Path $env:LOCALAPPDATA 'Programs\SheetProof'),
    [switch]$Isolated
)
$ErrorActionPreference = 'Stop'

if (-not (Test-Path -LiteralPath $InstallDir)) {
    Write-Host 'Install directory already removed.'
    exit 0
}

$ManifestPath = Join-Path $InstallDir 'MANIFEST.json'
if (Test-Path -LiteralPath $ManifestPath) {
    $Manifest = Get-Content -LiteralPath $ManifestPath -Raw -Encoding UTF8 | ConvertFrom-Json
    foreach ($entry in $Manifest.files) {
        $target = Join-Path $InstallDir $entry.path
        if (Test-Path -LiteralPath $target) {
            Remove-Item -LiteralPath $target -Force
        }
    }
    Remove-Item -LiteralPath $ManifestPath -Force
}
foreach ($extra in @('uninstall.ps1', 'OFFLINE-INSTALL.txt')) {
    $target = Join-Path $InstallDir $extra
    if (Test-Path -LiteralPath $target) {
        Remove-Item -LiteralPath $target -Force
    }
}
$depsDir = Join-Path $InstallDir 'deps'
if ((Test-Path -LiteralPath $depsDir) -and -not (Get-ChildItem -LiteralPath $depsDir -Force)) {
    Remove-Item -LiteralPath $depsDir -Force
}
if ((Test-Path -LiteralPath $InstallDir) -and -not (Get-ChildItem -LiteralPath $InstallDir -Force)) {
    Remove-Item -LiteralPath $InstallDir -Force
}

if (-not $Isolated) {
    $shortcutDir = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\SheetProof'
    if (Test-Path -LiteralPath $shortcutDir) {
        Remove-Item -LiteralPath $shortcutDir -Recurse -Force
    }
    $uninstKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\SheetProof'
    if (Test-Path -Path $uninstKey) {
        Remove-Item -Path $uninstKey -Force
    }
}

Write-Host "Uninstalled SheetProof from $InstallDir."
"""

OFFLINE_README = """SheetProof 0.1.0 (Windows x64 离线候选包)

1. 离线前提
   - 本包仅在 Windows 11 x64 环境完成实测；Windows 10 x64 尚未实测，暂不宣称已支持。
   - 运行桌面应用需要本机已安装 Microsoft Edge WebView2 Runtime（Evergreen 或随分发介质附带的离线安装包 deps\\MicrosoftEdgeWebView2RuntimeInstallerX64.exe）。
   - 安装与运行过程绝不联网下载 WebView2、字体或更新。

2. 安装（默认安装到当前用户目录，不修改系统目录）
   powershell -NoProfile -ExecutionPolicy Bypass -File .\\install.ps1

   自定义目录：
   powershell -NoProfile -ExecutionPolicy Bypass -File .\\install.ps1 -InstallDir "D:\\Tools\\SheetProof"

3. 卸载（仅删除本包清单内的程序文件与快捷方式，不触碰任何用户工作簿）
   powershell -NoProfile -ExecutionPolicy Bypass -File "<安装目录>\\uninstall.ps1" -InstallDir "<安装目录>"
"""


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def run(cmd, cwd):
    subprocess.run(cmd, cwd=cwd, check=True)


def main():
    parser = argparse.ArgumentParser(description="Build offline Windows x64 candidate package.")
    parser.add_argument(
        "--out-dir",
        type=Path,
        default=ROOT / "scratch" / "candidate",
        help="Output directory for candidate folder and zip (default: scratch/candidate).",
    )
    parser.add_argument(
        "--webview2-installer",
        type=Path,
        default=None,
        help="Optional path to offline MicrosoftEdgeWebView2RuntimeInstallerX64.exe.",
    )
    args = parser.parse_args()

    # 1. Build frontend and production Rust binaries strictly offline & locked.
    run(["npm.cmd", "run", "build", "--", "--logLevel", "warn"], DESKTOP)
    run(["cargo", "build", "--release", "--offline", "--locked"], TAURI)
    run(["cargo", "build", "--release", "--offline", "--locked", "-p", "sheetproof-cli"], ROOT)

    desktop_exe = TAURI / "target" / "release" / "sheetproof-desktop.exe"
    cli_exe = ROOT / "target" / "release" / "sheetproof.exe"

    # 2. Verify production binary has zero test probe and zero forbidden features.
    if b"SheetProofNativeProbe" in desktop_exe.read_bytes():
        raise RuntimeError("Production desktop binary contains test probe marker")
    tree = subprocess.check_output(
        ["cargo", "tree", "-e", "features", "--offline", "--locked"],
        cwd=TAURI,
        text=True,
    )
    for forbidden in (
        "tauri-driver",
        'tauri feature "devtools"',
        "tauri-plugin-updater",
        "tauri-plugin-fs",
        "tauri-plugin-shell",
    ):
        if forbidden in tree:
            raise RuntimeError("Forbidden dependency/feature present: " + forbidden)

    # 3. Assemble candidate staging folder.
    stage = args.out_dir / f"sheetproof-{VERSION}-win-x64"
    if stage.exists():
        shutil.rmtree(stage)
    stage.mkdir(parents=True, exist_ok=True)

    shutil.copy2(desktop_exe, stage / "sheetproof-desktop.exe")
    shutil.copy2(cli_exe, stage / "sheetproof.exe")
    shutil.copy2(ROOT / "LICENSE", stage / "LICENSE")
    shutil.copy2(ROOT / "README.md", stage / "README.md")
    shutil.copy2(ROOT / "README.zh-CN.md", stage / "README.zh-CN.md")
    (stage / "install.ps1").write_text(INSTALL_PS1, encoding="utf-8")
    (stage / "uninstall.ps1").write_text(UNINSTALL_PS1, encoding="utf-8")
    (stage / "OFFLINE-INSTALL.txt").write_text(OFFLINE_README, encoding="utf-8")

    payload_files = [
        "sheetproof-desktop.exe",
        "sheetproof.exe",
        "LICENSE",
        "README.md",
        "README.zh-CN.md",
        "OFFLINE-INSTALL.txt",
    ]
    webview2_bundled = False
    if args.webview2_installer is not None:
        if not args.webview2_installer.is_file():
            raise RuntimeError("WebView2 installer not found: " + str(args.webview2_installer))
        deps = stage / "deps"
        deps.mkdir(exist_ok=True)
        dest = deps / "MicrosoftEdgeWebView2RuntimeInstallerX64.exe"
        shutil.copy2(args.webview2_installer, dest)
        payload_files.append("deps/MicrosoftEdgeWebView2RuntimeInstallerX64.exe")
        webview2_bundled = True

    git_sha = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
    rustc_ver = subprocess.check_output(["rustc", "--version"], cwd=ROOT, text=True).strip()
    manifest = {
        "product": "SheetProof",
        "version": VERSION,
        "target": "x86_64-pc-windows-msvc",
        "git_sha": git_sha,
        "rustc": rustc_ver,
        "webview2_mode": "bundled_offline_installer" if webview2_bundled else "system_evergreen_required_no_download",
        "tested_platforms": ["Windows 11 x64"],
        "untested_platforms": ["Windows 10 x64"],
        "files": [
            {
                "path": rel,
                "size": (stage / rel).stat().st_size,
                "sha256": sha256_file(stage / rel),
            }
            for rel in payload_files
        ],
    }
    (stage / "MANIFEST.json").write_text(
        json.dumps(manifest, indent=2, ensure_ascii=False) + "\n",
        encoding="utf-8",
    )

    archive = args.out_dir / f"sheetproof-{VERSION}-win-x64.zip"
    if archive.exists():
        archive.unlink()
    with zipfile.ZipFile(archive, "w", compression=zipfile.ZIP_DEFLATED) as zf:
        for file in sorted(stage.rglob("*")):
            if file.is_file():
                zf.write(file, file.relative_to(stage))

    print(json.dumps({
        "archive": archive.name,
        "archive_bytes": archive.stat().st_size,
        "archive_sha256": sha256_file(archive),
        "version": VERSION,
        "git_sha": git_sha,
        "rustc": rustc_ver,
        "file_count": len(manifest["files"]),
        "webview2_mode": manifest["webview2_mode"],
    }, ensure_ascii=False))


if __name__ == "__main__":
    main()
