<div align="center">

# SheetProof

**Offline, Read-Only Excel (`.xlsx`) Privacy Leak Detector & Statistics Reconciliation Engine**

*Catch hidden pivot table caches, hidden worksheets, unreferenced shared strings, and summary mismatches — locally before you publish.*

[English](README.md) · [简体中文](README.zh-CN.md)

[![CI](https://github.com/congcn666-ux/SheetProof/actions/workflows/synthetic.yml/badge.svg)](https://github.com/congcn666-ux/SheetProof/actions/workflows/synthetic.yml)
[![License: MITNC-1.1](https://img.shields.io/badge/License-MITNC--1.1-blue.svg)](LICENSE)
[![Platform: Windows 11 x64](https://img.shields.io/badge/Platform-Windows%2011%20x64-0078D6.svg)](docs/SUPPORT-AND-LIMITS.md)
[![Offline & Read-Only](https://img.shields.io/badge/Privacy-100%25%20Offline%20%26%20Read--Only-08775f.svg)](docs/SUPPORT-AND-LIMITS.md)

</div>

---

## Why SheetProof?

Deleting sensitive columns (ID numbers, phone numbers, bank accounts) or hiding worksheets in Excel does **not** guarantee that personal data is gone from the `.xlsx` file.

Real-world data breaches — including public sector and university disclosures — happen when published summary spreadsheets still carry thousands of original records inside:

- **PivotTable caches** (`pivotCacheDefinition` dictionaries & `pivotCacheRecords`) surviving even after source sheets are deleted
- **Hidden / Very Hidden worksheets**, hidden rows, and hidden columns
- **Unreferenced Shared Strings** (`sharedStrings.xml`) left over after edits
- **Chart caches, threaded comments & person metadata, drawing text, and offline external-link caches**

At the same time, manual redaction and aggregation often introduce **silent statistical errors** (wrong headcounts, off-by-one totals, or offsetting errors across groups where the grand total still looks right).

**SheetProof** compares your internal **Source Workbook** against the **Published Workbook** you intend to share — 100% locally, offline, and read-only — locating residual private data and independently recalculating published counts and exact minor-unit totals before a single file leaves your computer.

---

## Screenshots

### Workbook Selection (English / 中文 — Auto-detected from OS locale & switchable in Settings)

![SheetProof Desktop Home — English](docs/assets/screenshot-home-en.png)

### Verification Results — Pivot Cache Trace, Hidden Sheet Leaks, Statistics Diff & Uncovered Objects

![SheetProof Verification Results — English](docs/assets/screenshot-results-en.png)

---

## Key Features

- **100% Local, Offline & Read-Only**: Zero telemetry, zero network requests, zero auto-updates, zero cloud uploads. Both input workbooks are opened read-only and verified unchanged by SHA-256 before and after scanning.
- **Deep OOXML Privacy Audit**:
  - Visible, hidden, and `veryHidden` worksheets, hidden rows/columns, and formula cached values
  - PivotTable cache dictionaries, inline cache records, indexed lookups, shared caches across multiple pivot tables, and renamed package parts
  - Unreferenced shared strings, legacy comments, document properties, hyperlinks, and formula string literals
  - Chart series/category/value caches, threaded comments & person lists, drawing shape text/alt-text, and offline external-link caches (zero outbound requests)
- **Independent Statistics Reconciliation**:
  - Group-level and total-row recalculation without trusting Excel formula caches
  - Exact integer minor-unit arithmetic (`ExactDecimal` / fen/cents) — zero floating-point drift
  - Detects offsetting errors across groups even when the grand total matches
  - Supports row counts vs. distinct-key headcounts, multi-dimensional composite keys, and explicit rounding/tolerance policies
- **Honest Coverage & Anti-False-Pass Guardrails**:
  - Unscanned objects (e.g. embedded images without OCR, embedded binaries, data models) are explicitly flagged for manual review — never silently reported as "safe"
  - Strict ZIP/XML decompression, memory, and timeout budgets prevent zip bombs and crashes
  - Exportable safe summary JSON omits raw cell values, local file paths, sheet names, column titles, and group names
- **Bilingual Desktop App (English & Simplified Chinese)**:
  - Automatically matches your operating system language (`zh*` → Chinese, others → English)
  - Switch freely anytime under **Settings** without restarting
- **Automation-Ready CLI & Rust SDK**:
  - Deterministic exit codes (`0` clear, `1` fix required, `2` invalid input/policy, `3` manual review, `4` read/coverage failure, `5` cancelled)
  - Standalone `scan-single` mode for structural inspection when only one workbook is available
  - Pure-Rust `sheetproof-core` library with zero GUI/Tauri dependencies for embedding into your own pipelines

---

## Installation & Quick Start

### Option 1: Prebuilt Windows x64 Offline Package (Recommended)

1. Download `sheetproof-0.1.0-win-x64.zip` and `SHA256SUMS.txt` from [GitHub Releases](https://github.com/congcn666-ux/SheetProof/releases/latest).
2. Verify the archive checksum in PowerShell:
   ```powershell
   Get-FileHash .\sheetproof-0.1.0-win-x64.zip -Algorithm SHA256
   ```
3. Extract the archive and install for the current user (no admin rights required, no network access):
   ```powershell
   powershell -NoProfile -ExecutionPolicy Bypass -File .\install.ps1
   ```
   Or run `sheetproof-desktop.exe` / `sheetproof.exe` directly from the extracted folder.

> **Prerequisite**: Microsoft Edge WebView2 Runtime (pre-installed on Windows 11). SheetProof never downloads WebView2 online. See [docs/INSTALL-WINDOWS.md](docs/INSTALL-WINDOWS.md) for air-gapped deployment and clean uninstall instructions.

### Option 2: Build from Source

**Requirements**:
- Rust `1.85+` (pinned CI toolchain: `1.97.1`) with MSVC build tools on Windows
- Node.js `20+` (for building the desktop frontend)

```powershell
# 1. Build and test the core engine & CLI
cargo test --workspace --locked -- --include-ignored
cargo build --release --locked -p sheetproof-cli

# 2. Build the desktop frontend & Tauri desktop app
Push-Location desktop
npm ci
npm run build
Pop-Location
cargo build --release --locked --manifest-path desktop/src-tauri/Cargo.toml

# 3. (Optional) Assemble the complete offline Windows x64 zip package
python tools/package_windows.py
```

---

## CLI Usage

SheetProof ships a deterministic CLI (`sheetproof.exe`) suitable for local scripts and CI/CD quality gates.

### Dual-File Verification (Source vs. Published)

```powershell
# Verify using a saved policy JSON and write a redacted safe summary report
sheetproof check `
  --source fixtures/synthetic/m0-02-source.xlsx `
  --published fixtures/synthetic/m3-05-exact.xlsx `
  --policy fixtures/policies/t01.json `
  --report summary.json
```

### Single-File Structural Screening (No Source Workbook)

```powershell
# Inspect hidden sheets, hidden rows/columns, pivot caches, unused shared strings, and heuristic format candidates
sheetproof scan-single --file fixtures/synthetic/m0-03-pivot-hidden.xlsx
```

*(Single-file mode outputs an isolated contract `sheetproof.single_file.v1` and can never clear a dual-file release gate.)*

### Other Commands

- `sheetproof inspect --source <src.xlsx> --published <pub.xlsx>` — Read-only structural probe of both workbooks
- `sheetproof validate --source <src.xlsx> --published <pub.xlsx> --policy <policy.json>` — Validate policy bindings without running a full scan

### Exit Codes

| Code | Meaning |
|---:|---|
| `0` | Clear — no privacy leaks or statistical differences found within supported scope |
| `1` | Fix required — high-risk privacy leak or statistical mismatch detected |
| `2` | Invalid arguments, unsupported workbook format, or policy binding error |
| `3` | Manual review required — suspected matches or unsupported objects (e.g. images) present |
| `4` | Incomplete verification, read/coverage error, or resource budget exceeded |
| `5` | Cancelled by user or signal |

See [docs/CLI.md](docs/CLI.md) and [docs/RULES-CATALOG.md](docs/RULES-CATALOG.md) for complete schemas and rule codes.

---

## Rust SDK

Embed `sheetproof-core` directly into Rust services or batch tools with zero GUI dependencies. See the standalone example in [examples/sdk-consumer](examples/sdk-consumer/src/main.rs):

```powershell
Push-Location examples/sdk-consumer
cargo run --locked
Pop-Location
```

---

## Architecture & Repository Layout

```text
├── crates/
│   ├── sheetproof-core/   # Read-only OOXML parser, privacy detectors, exact stats engine, SDK
│   └── sheetproof-cli/    # Command-line interface & CI exit-code contract
├── desktop/               # Bilingual React + TypeScript UI & Tauri v2 Windows shell
├── examples/
│   └── sdk-consumer/      # Standalone GUI-free Rust SDK integration example
├── fixtures/              # 100% synthetic test workbooks, policies, and independent ground truth
├── schemas/               # JSON Schemas for policy-v1 and report-v1
├── tools/                 # Offline packaging, verification, and benchmark scripts
└── docs/                  # Installation, CLI reference, rules catalog, support matrix, benchmarks
```

---

## Platform Support & Boundaries

| Platform | Status | Notes |
|---|---|---|
| **Windows 11 x64** | **Verified & Supported** | Full offline packaging, zero-network audit, 100k-row benchmark (`6.05s` P95, `187 MiB` peak) |
| **Windows 10 x64** | Unverified | Requires dedicated Win10 hardware verification ([docs/PLATFORM-FEASIBILITY.md](docs/PLATFORM-FEASIBILITY.md)) |
| **macOS / Linux** | Unverified | Core Rust crate is cross-platform; desktop shell OS adapters not yet tested on macOS/Linux |
| **Browser WASM** | On Hold | Chunked reading verified; held due to `wasm32` memory limits and extension side-channels ([docs/BROWSER-WASM-FEASIBILITY.md](docs/BROWSER-WASM-FEASIBILITY.md)) |

Full details: [Support Matrix & Privacy Guarantees](docs/SUPPORT-AND-LIMITS.md) · [Performance Baseline](docs/PERF-BASELINE.md) · [Licenses & Contributing](docs/LICENSES-AND-CONTRIBUTING.md)

---

## License

SheetProof is licensed under the **MIT + No Capture License (MITNC-1.1)** (`SPDX-License-Identifier: LicenseRef-MITNC-1.1`), a source-available license granting permissive MIT-style rights to developers, researchers, and businesses while reserving text-and-data-mining and usage rights against excluded AI capture entities.

See [LICENSE](LICENSE) for the full text and [docs/LICENSES-AND-CONTRIBUTING.md](docs/LICENSES-AND-CONTRIBUTING.md) for third-party dependency attributions.
