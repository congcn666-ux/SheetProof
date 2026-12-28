import { test, expect, type Page } from '@playwright/test'

async function setupRecheck(page: Page, mode: 'compatible' | 'scope_changed' | 'incomparable') {
  await page.addInitScript(mode => {
    let rev = 1
    let runs = 0
    let ready = false
    let hasBaseline = false
    let sourceName = '原表.xlsx'
    let publishedName = '旧版公示.xlsx'
    let sourceToken = 's1'
    let publishedToken = 'p1'
    let previousName = ''

    const currentView = () => ({
      revision: String(rev),
      source: { name: sourceName, token: sourceToken, sheets: 1 },
      published: { name: publishedName, token: publishedToken, sheets: 1 },
    })

    const reportFor = (runId: number) => ({
      message: runId === 1 ? '建议修改后再发布' : '未发现所选规则范围内的匹配，统计核对一致',
      decision: runId === 1 ? 'fix' : 'clean',
      execution: 'complete',
      privacy: runId === 1 ? 'matched' : 'no_match',
      statistics: 'equal',
      coverage: 'checked',
      scope: '按学号组内去重。',
      totals: ['总计行一致 · 150.30 元'],
      matches: runId === 1
        ? { total: 1, items: [{ kind: '高风险 · 透视缓存', name: '字段 1 · 学号', lines: ['2 个缓存记录，2 个不同值'], advice: '新建空白工作簿。' }] }
        : { total: 0, items: [] },
      differences: { total: 0, items: [] },
      gaps: { total: 0, items: [] },
      recheck: runId > 1 ? (mode === 'incomparable'
        ? {
            previous_name: previousName,
            compatibility: { kind: 'incomparable', reason: 'statistics_changed' },
            summary: '无法与上一版本比较：统计口径已变化或已关闭。',
          }
        : {
            previous_name: previousName,
            compatibility: { kind: 'comparable' },
            summary: '已与上一版本核验建立复查对照：原表、规则和检测器版本一致。',
          }) : null,
    })

    Object.assign(window, { isTauri: true, __TAURI_INTERNALS__: {
      async invoke(cmd: string, args: { side?: string, change?: { action: string, side?: string }, ticket?: string }) {
        if (cmd === 'inputs') return currentView()
        if (cmd === 'change_inputs') {
          if (args.change?.action === 'pick' && args.change.side === 'published') {
            rev++
            ready = false
            publishedName = '修订版公示.xlsx'
            publishedToken = 'p' + rev
            return currentView()
          }
          if (args.change?.action === 'pick' && args.change.side === 'source') {
            rev++
            ready = false
            sourceName = '新原表.xlsx'
            sourceToken = 's' + rev
            return currentView()
          }
          return currentView()
        }
        if (cmd === 'recheck_state') {
          if (!hasBaseline) return null
          const stale = !ready
          const sourceMatches = sourceToken === 's1'
          return {
            previous_name: previousName,
            stale,
            source_matches: sourceMatches,
            statistics_requested: true,
            can_quick_recheck: stale && sourceMatches,
            previous_results: stale ? reportFor(1) : null,
          }
        }
        if (cmd === 'prepare_recheck') {
          if (mode === 'scope_changed') return { status: 'need_published_scope' }
          return { status: 'ready', ticket: 'recheck-ticket', statistics_requested: true }
        }
        if (cmd === 'inspect_area') {
          const src = args.side === 'source'
          return {
            sheets: [{ order: 1, name: src ? '获奖明细' : '公示', state: 'visible', available: true }],
            candidates: [{ row: 1, columns: 3, likely: true }],
            suggested: src ? 'A2:C5' : 'A2:C3',
            columns: (src ? ['学院', '学号', '金额'] : ['院系', '人数', '发放金额']).map((title, i) =>
              ({ index: i + 1, letter: 'ABC'[i], title, empty: 0 })),
            hidden_rows: 0, empty_rows: 0,
          }
        }
        if (cmd === 'review_fields') {
          return [{ column: 2, blank: 0, distinct: 2, duplicates: 2, placeholders: 0, precision_risk: 0, unreadable: 0, cached: 0 }]
        }
        if (cmd === 'review_plan') {
          return { ticket: 'confirm-' + rev, description: '按学号组内去重。', example: '原表 4 行，金额合计 150.30 元。' }
        }
        if (cmd === 'start_check') {
          runs++
          ready = true
          if (!hasBaseline) {
            hasBaseline = true
            previousName = publishedName
          }
          return String(runs)
        }
        if (cmd === 'check_status') {
          return { state: 'ready', execution: 'complete' }
        }
        if (cmd === 'result_page') {
          return reportFor(runs)
        }
        throw 'unexpected:' + cmd
      },
    } })
  }, mode)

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
  await expect(page.getByRole('heading', { name: '建议修改后再发布' })).toBeVisible()
}

test('换入新版发布文件未重跑时旧结果标旧版，按原规则复查后展示基线一致', async ({ page }) => {
  await setupRecheck(page, 'compatible')
  await page.getByRole('button', { name: '换入新版复查' }).click()
  await expect(page.getByText('上一版本结果（尚未核验新文件）')).toBeVisible()
  await expect(page.getByText(/修订版公示\.xlsx/)).toBeVisible()
  await expect(page.getByRole('button', { name: '预览摘要' })).toHaveCount(0)
  await expect(page.getByRole('button', { name: '预览规则' })).toHaveCount(0)
  await page.getByRole('button', { name: '按原规则复查新版' }).click()
  await expect(page.getByText(/复查基线一致/)).toBeVisible()
  await expect(page.getByText(/旧版公示\.xlsx/)).toBeVisible()
  await expect(page.getByRole('heading', { name: /未发现所选规则范围内的匹配/ })).toBeVisible()
})

test('新发布文件统计结构变化时阻断盲目复查并引导重选范围', async ({ page }) => {
  await setupRecheck(page, 'scope_changed')
  await page.getByRole('button', { name: '换入新版复查' }).click()
  await page.getByRole('button', { name: '按原规则复查新版' }).click()
  await expect(page.getByRole('alert')).toContainText('统计范围或表头已变化')
  await expect(page.getByRole('heading', { name: '确认统计口径' })).toBeVisible()
})

test('修改口径后重跑触发不可比提示，重开会话无历史记录', async ({ page }) => {
  await setupRecheck(page, 'incomparable')
  await page.getByRole('button', { name: '换入新版复查' }).click()
  await page.getByRole('button', { name: '调整统计口径' }).click()
  await page.getByRole('radio', { name: /仅核验隐私/ }).check()
  await page.getByRole('button', { name: '确认口径' }).click()
  await page.getByRole('button', { name: '开始核验' }).click()
  await expect(page.locator('.recheck-note')).toContainText('无法与上一版本比较')
  await expect(page.locator('.recheck-note')).toContainText('统计口径已变化或已关闭')
  const storage = await page.evaluate(() => localStorage.length + sessionStorage.length)
  expect(storage).toBe(0)
})

test('复查对照分别展示仍存在(326降到5)、已解决、新增、范围变化和无法比较，外来标签仅作纯文本', async ({ page }) => {
  await page.addInitScript(() => {
    let runs = 0
    const view = {
      revision: '1',
      source: { name: '原表.xlsx', token: 's1', sheets: 1 },
      published: { name: '修订版.xlsx', token: 'p2', sheets: 1 },
    }
    Object.assign(window, { isTauri: true, __TAURI_INTERNALS__: {
      async invoke(cmd: string) {
        if (cmd === 'inputs') return view
        if (cmd === 'recheck_state') return null
        if (cmd === 'inspect_area') {
          return {
            sheets: [{ order: 1, name: '获奖明细', state: 'visible', available: true }],
            candidates: [{ row: 1, columns: 3, likely: true }],
            suggested: 'A2:C5',
            columns: ['学院', '学号', '姓名'].map((title, i) => ({ index: i + 1, letter: 'ABC'[i], title, empty: 0 })),
            hidden_rows: 0, empty_rows: 0,
          }
        }
        if (cmd === 'review_fields') return [{ column: 2, blank: 0, distinct: 2, duplicates: 0, placeholders: 0, precision_risk: 0, unreadable: 0, cached: 0 }]
        if (cmd === 'review_plan') return { ticket: 't1', description: '统计未请求' }
        if (cmd === 'start_check') { runs++; return String(runs) }
        if (cmd === 'check_status') return { state: 'ready', execution: 'partial' }
        if (cmd === 'result_page') {
          return {
            message: '建议修改后再发布', decision: 'fix', execution: 'partial',
            privacy: 'matched', statistics: 'not_requested', coverage: 'partial',
            scope: '统计未请求', totals: [],
            matches: { total: 1, items: [] }, differences: { total: 0, items: [] }, gaps: { total: 0, items: [] },
            recheck: {
              previous_name: '泄露版.xlsx',
              compatibility: { kind: 'expanded', added_columns: [3], added_statistics: false },
              summary: '复查对照：仍存在 1 项，已解决 1 项，新增 1 项，范围变化 1 项，无法比较 1 项。',
              comparison: {
                compatibility: { kind: 'expanded', added_columns: [3], added_statistics: false },
                still_present: 1, resolved: 1, new_issues: 1, scope_expanded: 1, uncomparable: 1,
                items: [
                  { domain: 'privacy', status: 'still_present', rule: 'PRIV-PIVOT', label: '第 2 列「学号」（字段级）', detail: '命中位置从 326 降到 5，仍存在。' },
                  { domain: 'privacy', status: 'resolved', rule: 'PRIV-CELL', label: '第 2 列「学号」 · 工作表「汇总」', detail: '已完成全包检查，原命中已消失。' },
                  { domain: 'privacy', status: 'new_issue', rule: 'PRIV-SST', label: '第 2 列「学号」 · 共享字符串表', detail: '可比范围内新增命中。' },
                  { domain: 'privacy', status: 'scope_expanded', rule: 'PRIV-CELL', label: '第 3 列「<img src=x>」 · 工作表「汇总」', detail: '规则扩大新增禁发字段引入的发现。' },
                  { domain: 'privacy', status: 'uncomparable', rule: 'PRIV-PIVOT', label: '第 2 列「学号」 · 透视缓存（归属未知）', detail: '新发布文件存在断链，无法确认原问题已解决。' },
                ],
              },
            },
          }
        }
        throw 'unexpected:' + cmd
      },
    } })
  })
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
  const note = page.locator('.recheck-note')
  for (const text of ['仍存在 1', '已解决 1', '新增 1', '范围变化 1', '无法比较 1',
    '从 326 降到 5', '规则扩大新增禁发字段', '无法确认原问题已解决', '<img src=x>']) {
    await expect(note).toContainText(text)
  }
  await expect(note.locator('img')).toHaveCount(0)
})
