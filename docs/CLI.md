# 在 Windows 上使用 SheetProof 命令行工具

本指南介绍如何通过 `sheetproof.exe` 完成结构探测、规则校验与隐私/统计核验。示例全部基于仓库内已审查的[合成样本](../fixtures/LEDGER.md)，无需安装 Excel，并在独立临时目录输出不含敏感原值的安全摘要。

从仓库根目录的 PowerShell（Windows PowerShell 5.1 或 PowerShell 7 均可）依次执行；构建需 Windows x64、Rust 1.85+ MSVC 工具链及 Visual Studio C++ 构建工具（实测使用 Rust 1.97.1）。若已通过[离线候选包](./INSTALL-WINDOWS.md)安装，可直接将 `$cli` 指向安装目录下的 `sheetproof.exe`。

## 1. 构建并检查规则绑定

首次运行若本地尚无依赖缓存，先执行 `cargo fetch --locked`。已有缓存时可直接离线构建：

```powershell
$ErrorActionPreference = 'Stop'
cargo build --release --locked --offline -p sheetproof-cli
if ($LASTEXITCODE -ne 0) { throw '构建失败' }

$cli = (Resolve-Path '.\target\release\sheetproof.exe').Path
$src = 'fixtures/synthetic/m0-02-source.xlsx'
$dst = 'fixtures/synthetic/m3-05-exact.xlsx'
$policy = 'fixtures/policies/t01.json'
$out = New-Item -ItemType Directory -Path (Join-Path ([IO.Path]::GetTempPath()) ('sheetproof-cli-' + [guid]::NewGuid().ToString('N'))) -Force

$preview = & $cli inspect --source $src --published $dst
if ($LASTEXITCODE -ne 0 -or ($preview | ConvertFrom-Json).operation -ne 'inspect') { throw '探测失败' }
$bound = & $cli validate-policy --source $src --published $dst --policy $policy
if ($LASTEXITCODE -ne 0 -or ($bound | ConvertFrom-Json).bindings -ne 'valid') { throw '绑定失败' }
```

`inspect` 探测工作表序号、实际边界、隐藏状态和透视缓存部件数量；`validate-policy` 校验规则格式及表头绑定。两者均返回 `not_checked`，退出码 `0` 只表示探测或绑定检查成功，**不能据此放行**。实际核验必须执行 `check`。

[示范规则](../fixtures/policies/t01.json)选择原表第 1 张表的 `A2:C5`，禁止公开 B 列学号。隐私核验覆盖发布包内所有受支持的存储位置；统计仅比较公示表 `A2:C3` 的分组及第 4 行总计（每组按学号去重、金额按分累计、全局人数再去重）。修改表名、范围、表头或口径后应重新执行 `validate-policy`。

## 2. 复现通过、阻断与未完成三种结果

以下脚本演示在独立目录中验证真实进程退出码、新建报告、契约字段与标准输出一致性（使用 .NET UTF-8 无 BOM 写入，兼容 Windows PowerShell 5.1 与 7）：

```powershell
function Test-SheetProofExample($name, $book, $rules, $expected, $decision) {
    $file = Join-Path $out.FullName "$name.report.json"
    if (Test-Path -LiteralPath $file) { throw '请从开头重新创建本次运行目录' }
    $raw = (& $cli check --source $src --published $book --policy $rules --report $file) -join ''
    $code = $LASTEXITCODE
    if ($code -ne $expected -or !(Test-Path -LiteralPath $file -PathType Leaf)) { throw "退出码不符或缺报告: got $code expected $expected" }
    $saved = [IO.File]::ReadAllText($file, [Text.UTF8Encoding]::new($false)).TrimEnd("`r", "`n")
    if (!$raw -or $raw -cne $saved) { throw '报告与本次标准输出不一致' }
    $doc = $saved | ConvertFrom-Json
    if ($doc.report_version -ne 1 -or $doc.engine_version -ne '0.1.0' -or
        $doc.policy_version -ne 1 -or $doc.budget_version -ne 1 -or
        $doc.run_id -cnotmatch '^[0-9a-f]{32}$' -or $doc.exit_code -ne $code -or
        $doc.decision -ne $decision) { throw '报告契约或预期结论不符' }
    $doc | Select-Object exit_code, decision, privacy, statistics, coverage, execution, run_id
}

# 通过（exit 0, clear）
Test-SheetProofExample 'clean' $dst $policy 0 'clear'

# 阻断：总计口径不一致（exit 1, fix）
$changed = Get-Content -LiteralPath $policy -Raw -Encoding UTF8 | ConvertFrom-Json
$changed.statistics.verify.total.mode = 'group_sum'
$group = Join-Path $out.FullName 'group.policy.json'
[IO.File]::WriteAllText($group, ($changed | ConvertTo-Json -Depth 20), [Text.UTF8Encoding]::new($false))
Test-SheetProofExample 'blocked-stat' $dst $group 1 'fix'

# 暂停复核：隐藏表与透视缓存短学号残留及扩展对象（仅隐私规则，exit 3, review）
$priv = Get-Content -LiteralPath $policy -Raw -Encoding UTF8 | ConvertFrom-Json
$priv.statistics = 'off'
$priv.automation.require_statistics = $false
$privPolicy = Join-Path $out.FullName 'privacy-only.policy.json'
[IO.File]::WriteAllText($privPolicy, ($priv | ConvertTo-Json -Depth 20), [Text.UTF8Encoding]::new($false))
Test-SheetProofExample 'review-leak' 'fixtures/synthetic/m0-03-pivot-hidden.xlsx' $privPolicy 3 'review'

# 未完成：金额浮点偏差导致关键指标缺口（exit 4, review）
Test-SheetProofExample 'incomplete' 'fixtures/synthetic/m0-02-published.xlsx' $policy 4 'review'
```

| 样本 | 为什么得到这个结论 | 如何定位 |
|---|---|---|
| `clean` | 甲院 2 人、乙院 1 人，1 人跨院，全局去重总计 2 人，金额合计 150.30 元 | `decision=clear`，隐私/统计/覆盖三个列表均为空 |
| `blocked-stat` | 总计口径改为 `group_sum` 后应为 3 人，但公示 B4 写了 2 | 查 `findings.statistics.items` 的两项 `STAT-TOTAL` |
| `review-leak` | 隐藏工作表与透视缓存中保留了原表 4 位短学号（按 T09 规则记为疑似 `REVIEW-VALUE`）且含透视扩展 | 查 `findings.privacy.items` 中的 `REVIEW-VALUE`（`cell` 与 `record`）及 `findings.coverage.items` 的 `COVER-OBJECT` |
| `incomplete` | Excel 导出 C4 实存 `150.30000000000001`，无法精确到分 | 查 `reasons` 中的 `metric_gap` 和 `COVER-READ` 金额项 |

## 3. 解读报告与退出码

完整规则目录、四维状态及退出码语义见 [规则目录与退出码说明](./RULES-CATALOG.md) 和 [摘要契约](../schemas/report-v1.schema.json)。关键约定：

- 单元格（`cell`）、未引用共享字符串（`unused_string`）、透视缓存字典项（`dictionary_item`）、缓存记录（`record`）和文本项（`text`）**分开计数，不可相加当成人数**。
- `truncated: true` 表示列表因上限被截断；`lower_bound: true` 表示计数只是下限。
- `--report` 可省略；指定时仅允许新建不存在的普通文件，拒绝覆盖已有文件、输入文件及其硬链接/大小写别名/设备名/NTFS ADS 流。
- 诊断信息仅输出封闭枚举码到标准错误（`stderr`），不含路径、表名或单元格原值。

| 退出码 | 处理方式 |
|---|---|
| `0` | 本次必选项完成。若 `decision=privacy_only`，统计未请求，不能宣称已核对人数或金额 |
| `1` | 已确认隐私命中或统计差异，停止交付并修改副本后重验 |
| `2` | 参数、规则、绑定或格式不支持，修正输入后重试 |
| `3` | 存在疑似项或未支持对象（如图片、批注扩展），暂停并人工复核 |
| `4` | 读取失败、预算超限、输入中途变化、关键指标缺失或写报告失败，排查后重跑 |
| `5` | 用户取消（运行中可按 `Ctrl+C` / `Ctrl+Break`），严禁沿用旧报告 |

## 4. 自动化交付边界

仓库的 [GitHub Actions 工作流](../.github/workflows/synthetic.yml) 仅允许运行合成回归。真实业务核验必须在受控本机或内网离线环境执行，使用可信版本的程序与规则。规则文件包含原表表头名称，严禁将业务工作簿、规则文件、摘要或日志上传至公共 CI 或第三方服务。

若需要在隔离 Python 3.11 环境中启用外部 `jsonschema` 校验脚本，可使用 `python -m pip install --only-binary=:all: --no-deps -r tools/requirements-ci.txt` 预装离线 wheel 后运行：

```powershell
python tools/check_delivery.py --exe $cli --source $src --published $dst --policy $policy
if ($LASTEXITCODE -ne 0) { throw '干净对照未通过' }
python tools/verify_delivery.py
if ($LASTEXITCODE -ne 0) { throw '放行条件回归失败' }
```
