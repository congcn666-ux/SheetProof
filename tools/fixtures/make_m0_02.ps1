# M0-02：用 Excel 生成虚构明细原表和纯值发布表。
# 只用虚构数据。输出到 fixtures/synthetic/。
# 用法: powershell -NoProfile -File tools/fixtures/make_m0_02.ps1
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$out = Join-Path $root 'fixtures\synthetic'
New-Item -ItemType Directory -Path $out -Force | Out-Null

$college = [string][char]0x5B66 + [char]0x9662            # 学院
$sid = [string][char]0x5B66 + [char]0x53F7                 # 学号
$amt = [string][char]0x91D1 + [char]0x989D                 # 金额
$jia = [string][char]0x7532 + [char]0x9662                 # 甲院
$yi = [string][char]0x4E59 + [char]0x9662                  # 乙院
$detailName = [string][char]0x83B7 + [char]0x5956 + [char]0x660E + [char]0x7EC6  # 获奖明细
$pubName = [string][char]0x516C + [char]0x793A                                    # 公示
$dept = [string][char]0x9662 + [char]0x7CFB                                       # 院系
$cnt = [string][char]0x4EBA + [char]0x6570                                        # 人数
$paid = [string][char]0x53D1 + [char]0x653E + [char]0x91D1 + [char]0x989D         # 发放金额
$total = [string][char]0x603B + [char]0x8BA1                                      # 总计

$xl = New-Object -ComObject Excel.Application
$xl.Visible = $false
$xl.DisplayAlerts = $false
try {
  # 原表
  $wb = $xl.Workbooks.Add()
  while ($wb.Worksheets.Count -gt 1) { $wb.Worksheets.Item($wb.Worksheets.Count).Delete() }
  $ws = $wb.Worksheets.Item(1)
  $ws.Name = $detailName
  $ws.Range('B2:B5').NumberFormat = '@'
  $ws.Cells.Item(1,1).Value2 = $college
  $ws.Cells.Item(1,2).Value2 = $sid
  $ws.Cells.Item(1,3).Value2 = $amt
  $rows = @(@($jia,'S001',0.10), @($jia,'S001',0.20), @($jia,'S002',100.00), @($yi,'S002',50.00))
  for ($i = 0; $i -lt 4; $i++) {
    $ws.Cells.Item($i+2,1).Value2 = $rows[$i][0]
    $ws.Cells.Item($i+2,2).Value2 = $rows[$i][1]
    $ws.Cells.Item($i+2,3).Value2 = [double]$rows[$i][2]
  }
  $ws.Range('C2:C5').NumberFormat = '0.00'
  $wb.RemoveDocumentInformation(99)
  $p = Join-Path $out 'm0-02-source.xlsx'
  if (Test-Path $p) { Remove-Item $p }
  $wb.SaveAs($p, 51)
  $wb.Close($false)

  # 纯值发布表
  $wb = $xl.Workbooks.Add()
  while ($wb.Worksheets.Count -gt 1) { $wb.Worksheets.Item($wb.Worksheets.Count).Delete() }
  $ws = $wb.Worksheets.Item(1)
  $ws.Name = $pubName
  $ws.Cells.Item(1,1).Value2 = $dept
  $ws.Cells.Item(1,2).Value2 = $cnt
  $ws.Cells.Item(1,3).Value2 = $paid
  $ws.Cells.Item(2,1).Value2 = $jia; $ws.Cells.Item(2,2).Value2 = [double]2; $ws.Cells.Item(2,3).Value2 = [double]100.30
  $ws.Cells.Item(3,1).Value2 = $yi;  $ws.Cells.Item(3,2).Value2 = [double]1; $ws.Cells.Item(3,3).Value2 = [double]50.00
  $ws.Cells.Item(4,1).Value2 = $total; $ws.Cells.Item(4,2).Value2 = [double]2; $ws.Cells.Item(4,3).Value2 = [double]150.30
  $ws.Range('C2:C4').NumberFormat = '0.00'
  $wb.RemoveDocumentInformation(99)
  $p = Join-Path $out 'm0-02-published.xlsx'
  if (Test-Path $p) { Remove-Item $p }
  $wb.SaveAs($p, 51)
  $wb.Close($false)
  'EXCEL_VERSION=' + $xl.Version + ' BUILD=' + $xl.Build
} finally {
  $xl.Quit()
  [void][System.Runtime.InteropServices.Marshal]::ReleaseComObject($xl)
}
