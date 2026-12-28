# M0-03：在真实 Excel 中用同一份虚构明细创建透视表，保存多个变体。
# 用法: powershell -NoProfile -File tools/fixtures/make_m0_03.ps1   （需要 Excel COM，不能在沙箱内运行）
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$out = Join-Path $root 'fixtures\synthetic'
New-Item -ItemType Directory -Path $out -Force | Out-Null

$rows = @(@('甲院','S001',0.10), @('甲院','S001',0.20), @('甲院','S002',100.00), @('乙院','S002',50.00))

function New-DetailBook($xl) {
  $wb = $xl.Workbooks.Add()
  while ($wb.Worksheets.Count -gt 1) { $wb.Worksheets.Item($wb.Worksheets.Count).Delete() }
  $ws = $wb.Worksheets.Item(1)
  $ws.Name = '获奖明细'
  $ws.Range('B2:B5').NumberFormat = '@'
  $ws.Cells.Item(1,1).Value2 = '学院'
  $ws.Cells.Item(1,2).Value2 = '学号'
  $ws.Cells.Item(1,3).Value2 = '金额'
  for ($i = 0; $i -lt 4; $i++) {
    $ws.Cells.Item($i+2,1).Value2 = $rows[$i][0]
    $ws.Cells.Item($i+2,2).Value2 = $rows[$i][1]
    $ws.Cells.Item($i+2,3).Value2 = [double]$rows[$i][2]
  }
  $ws.Range('C2:C5').NumberFormat = '0.00'
  return $wb
}

function Add-Pivot($wb) {
  $ps = $wb.Worksheets.Add([Type]::Missing, $wb.Worksheets.Item($wb.Worksheets.Count))
  $ps.Name = '学院汇总'
  $pc = $wb.PivotCaches().Create(1, "'获奖明细'!R1C1:R5C3")
  $pt = $pc.CreatePivotTable($ps.Range('A3'), '透视表1')
  $pt.PivotFields('学院').Orientation = 1
  [void]$pt.AddDataField($pt.PivotFields('金额'), '金额合计', -4157)
  [void]$pt.AddDataField($pt.PivotFields('学号'), '记录数', -4112)
  return $pt
}

function Save-Variant($xl, $wb, $name) {
  $wb.RemoveDocumentInformation(99)
  $p = Join-Path $out $name
  if (Test-Path $p) { Remove-Item $p }
  $wb.SaveAs($p, 51)
  $wb.Close($false)
}

$xl = New-Object -ComObject Excel.Application
$xl.Visible = $false
$xl.DisplayAlerts = $false
try {
  # A：默认保存缓存，删除可见明细
  $wb = New-DetailBook $xl
  $pt = Add-Pivot $wb
  $pt.SaveData = $true
  $wb.Worksheets.Item('获奖明细').Delete()
  Save-Variant $xl $wb 'm0-03-pivot-deleted.xlsx'

  # B：不保存缓存记录，删除可见明细
  $wb = New-DetailBook $xl
  $pt = Add-Pivot $wb
  $pt.SaveData = $false
  $wb.Worksheets.Item('获奖明细').Delete()
  Save-Variant $xl $wb 'm0-03-pivot-nosave.xlsx'

  # C：默认保存缓存，明细表只是隐藏
  $wb = New-DetailBook $xl
  $pt = Add-Pivot $wb
  $pt.SaveData = $true
  $wb.Worksheets.Item('获奖明细').Visible = 0
  Save-Variant $xl $wb 'm0-03-pivot-hidden.xlsx'

  # D：学号曾作为行字段后又移出布局，缓存里应有学号字典和索引引用
  $wb = New-DetailBook $xl
  $pt = Add-Pivot $wb
  $pt.SaveData = $true
  $f = $pt.PivotFields('学号')
  $f.Orientation = 1
  $f.Orientation = 0
  $wb.Worksheets.Item('获奖明细').Delete()
  Save-Variant $xl $wb 'm0-03-pivot-idfield.xlsx'

  'EXCEL_VERSION=' + $xl.Version + ' BUILD=' + $xl.Build
} finally {
  $xl.Quit()
  [void][System.Runtime.InteropServices.Marshal]::ReleaseComObject($xl)
}
