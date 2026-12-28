# 用真实 Excel 只读打开手工构造样本，确认它们是 Excel 可以加载的有效包（M0-05 辅助验证）。
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$xl = New-Object -ComObject Excel.Application
$xl.Visible = $false
$xl.DisplayAlerts = $false
try {
  foreach ($n in 'm0-05-shared-cache','m0-05-mixed-cache','m0-05-allowed-only') {
    $p = Join-Path $root "fixtures\synthetic\$n.xlsx"
    try {
      $wb = $xl.Workbooks.Open($p, 0, $true)
      $pivots = 0
      foreach ($ws in $wb.Worksheets) { $pivots += $ws.PivotTables().Count }
      "$n OPEN_OK sheets=$($wb.Worksheets.Count) pivotTables=$pivots"
      $wb.Close($false)
    } catch { "$n OPEN_FAIL $($_.Exception.Message)" }
  }
} finally { $xl.Quit(); [void][System.Runtime.InteropServices.Marshal]::ReleaseComObject($xl) }
