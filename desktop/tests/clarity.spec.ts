import { test, expect, type Page } from '@playwright/test'

async function openResult(page: Page, report: Record<string, unknown>, execution: 'complete' | 'partial' = 'complete') {
  await page.addInitScript(({ report, execution }) => {
    const view = {
      revision: '1',
      source: { name: '内部获奖明细.xlsx', token: 's1', sheets: 1 },
      published: { name: '准备公示.xlsx', token: 'p1', sheets: 1 },
    }
    Object.assign(window, { isTauri: true, __TAURI_INTERNALS__: {
      async invoke(cmd: string) {
        if (cmd === 'inputs') return view
        if (cmd === 'recheck_state') return null
        if (cmd === 'inspect_area') {
          return {
            sheets: [{ order: 1, name: '获奖明细', state: 'visible', available: true }],
            candidates: [{ row: 1, columns: 2, likely: true }],
            suggested: 'A2:B5',
            columns: [{ index: 1, letter: 'A', title: '学院', empty: 0 }, { index: 2, letter: 'B', title: '学号', empty: 0 }],
            hidden_rows: 0, empty_rows: 0,
          }
        }
        if (cmd === 'review_fields') return [{ column: 2, blank: 0, distinct: 2, duplicates: 0, placeholders: 0, precision_risk: 0, unreadable: 0, cached: 0 }]
        if (cmd === 'review_plan') return { ticket: 'go', description: '统计未请求' }
        if (cmd === 'start_check') return '1'
        if (cmd === 'check_status') return { state: 'ready', execution }
        if (cmd === 'result_page') return report
        throw 'unexpected:' + cmd
      },
    } })
  }, { report, execution })

  await page.goto('/')
  await page.getByRole('button', { name: '下一步' }).click()
  await page.getByRole('button', { name: /第 1 行/ }).click()
  await page.getByRole('button', { name: '确认范围' }).click()
  await page.getByRole('button', { name: '选择禁发字段' }).click()
  await page.getByRole('checkbox', { name: /学号/ }).check()
  await page.getByRole('button', { name: '检查字段质量' }).click()
  await page.getByRole('button', { name: '统计口径' }).click()
  await page.getByRole('radio', { name: /仅核验隐私/ }).check()
  await page.getByRole('button', { name: '确认口径' }).click()
  await page.getByRole('button', { name: '开始核验' }).click()
}

test('干净结果与仅隐私结果均明确边界，防止误解为绝对安全', async ({ page }) => {
  await openResult(page, {
    message: '所选禁发字段未发现匹配，统计未核对',
    decision: 'privacy_only',
    execution: 'complete',
    privacy: 'no_match',
    statistics: 'not_requested',
    coverage: 'checked',
    scope: '统计未请求',
    totals: [],
    matches: { total: 0, items: [] },
    differences: { total: 0, items: [] },
    gaps: { total: 0, items: [] },
  })
  const results = page.locator('.results')
  await expect(results).toContainText('统计未核对')
  await expect(results).toContainText('统计未请求')
  await expect(results).toContainText('不代表文件绝对安全')
  await expect(results).toContainText('人工核对未检查内容')
  const text = await results.innerText()
  for (const misleading of ['100% 安全', '100%安全', '彻底安全', '可以放心发送', '已自动批准']) {
    expect(text).not.toContain(misleading)
  }
})

test('含泄露、T11 分组相抵与未检查图片时，首页给出通俗修改和复查指引且默认折叠底层路径', async ({ page }) => {
  await openResult(page, {
    message: '建议修改后再发布，仍有内容未核验',
    decision: 'fix',
    execution: 'partial',
    privacy: 'matched',
    statistics: 'different',
    coverage: 'unsupported',
    scope: '按学号组内去重。',
    totals: ['分组合计一致 · 84 人'],
    matches: {
      total: 1,
      items: [{ kind: '高风险 · 透视缓存', name: '字段 1 · 学号', lines: ['326 个缓存记录，320 个不同值'], advice: '在空白工作簿仅粘贴汇总值，避免复制透视对象和数据源。' }],
    },
    differences: {
      total: 2,
      items: [
        { kind: '统计差异', name: '第 1 组 · 软件学院', lines: ['原表 48 人，发布表 46 人，差额 −2 人'], advice: '复核人数口径。' },
        { kind: '统计差异', name: '第 2 组 · 教育学院', lines: ['原表 36 人，发布表 38 人，差额 +2 人'], advice: '复核人数口径。' },
      ],
    },
    gaps: {
      total: 1,
      items: [{ kind: '图片文字未检查', name: '说明 · 部件 9', lines: [], advice: '请在可信环境人工检查对象及其关联内容。' }],
    },
  }, 'partial')
  const results = page.locator('.results')
  for (const cue of [
    '新建空白工作簿，仅粘贴需要公开的汇总值',
    '仅隐藏工作表或删除可见列不能保证清除内部缓存',
    '换入新版复查',
    '不同位置可能涉及同一人，不能相加计算人数',
    '差额 −2 人',
    '差额 +2 人',
    '图片文字未检查',
  ]) {
    await expect(results).toContainText(cue)
  }
  const text = await results.innerText()
  for (const jargon of ['xl/pivotCache', 'sharedStrings.xml', 'pivotCacheRecords', 'OOXML']) {
    expect(text).not.toContain(jargon)
  }
})

test('T14 损坏版复查不报解决，干净版复查标已解决同时保留非绝对安全边界', async ({ page }) => {
  await openResult(page, {
    message: '需要人工复核',
    decision: 'review',
    execution: 'partial',
    privacy: 'unknown',
    statistics: 'not_requested',
    coverage: 'read_failed',
    scope: '统计未请求',
    totals: [],
    matches: { total: 0, items: [] },
    differences: { total: 0, items: [] },
    gaps: { total: 1, items: [{ kind: '读取失败', name: '公示 · 部件 5', lines: [], advice: '重建可读取的副本后复查。' }] },
    recheck: {
      previous_name: '准备公示-第一版.xlsx',
      compatibility: { kind: 'comparable' },
      summary: '复查对照：无法比较 2 项。',
      comparison: {
        compatibility: { kind: 'comparable' },
        still_present: 0, resolved: 0, new_issues: 0, scope_expanded: 0, uncomparable: 2,
        items: [
          { domain: 'privacy', status: 'uncomparable', rule: 'PRIV-PIVOT', label: '第 2 列「学号」 · 透视缓存', detail: '新发布文件存在读取失败、断链或未完整检查的部件，无法确认原问题已解决。' },
        ],
      },
    },
  }, 'partial')
  const results = page.locator('.results')
  await expect(results).toContainText('已解决 0')
  await expect(results).toContainText('无法比较 2')
  await expect(results).toContainText('无法确认原问题已解决')
  await expect(results).toContainText('换入新版复查')
})
