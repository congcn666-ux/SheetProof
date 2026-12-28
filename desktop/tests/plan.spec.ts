import { test, expect, type Page } from '@playwright/test'

async function plan(page: Page, scenario = 'cancel') {
  await page.addInitScript(scenario => {
    let starts = 0
    let cancelled = false
    let pending = 0
    const view = {
      revision: '1', source: { name: '内部.xlsx', token: 'a', sheets: 1 },
      published: { name: '公示.xlsx', token: 'b', sheets: 1 },
    }
    Object.assign(window, { isTauri: true, __TAURI_INTERNALS__: {
      async invoke(cmd: string, args: {
        id: string, kind: string, index: number, ticket: string, side: string, draft: {statistics: {mode: string, published?: {data: string},
          rules?: {count: {mode: {distinct: number}}, total: {mode: string, row: number},
            money: {published_unit: string}, published_group: number, source_group: number}}},
      }) {
        if (cmd === 'inputs') return view
        if (cmd === 'start_check') {
          starts++
          if (args.ticket !== (starts === 1 || scenario !== 'cancel' ? 'confirm' : 'retry')) throw 'binding_changed'
          return String(starts)
        }
        if (cmd === 'cancel_check') {
          if (args.id !== '1' || starts !== 1) throw 'binding_changed'
          cancelled = true
          return
        }
        if (cmd === 'check_status') {
          if (args.id !== String(starts)) throw 'binding_changed'
          if (starts === 2 || scenario !== 'cancel') return { state: 'ready', execution: 'partial' }
          if (cancelled && ++pending >= 4) return { state: 'stopped', code: 'cancelled', retry: 'retry' }
          return { state: 'running', cancelling: cancelled, stage: 'privacy', expanded_bytes: 4096 }
        }
        if (cmd === 'preview_export') {
          if (args.id !== String(starts)) throw 'binding_changed'
          return {ticket: args.kind, json: args.kind === 'policy' ? '{"title":"学号"}' : '{"exit_code":3}'}
        }
        if (cmd === 'save_export') {
          if (Object.keys(args).sort().join() !== 'id,keys,ticket') throw 'unexpected'
          if (args.ticket === 'summary') return false
          throw 'exists'
        }
        if (cmd === 'issue_detail') {
          if (args.id !== String(starts) || args.kind !== 'matches' || args.index !== 0) throw 'binding_changed'
          return { locations: ['汇总 → 透视表甲 → 学号','复核 → 透视表乙 → 学号'], consumers: 2,
            evidence: ['缓存第 1 条记录 → 字段索引 1 → 字典索引 0'], truncated: true }
        }
        if (cmd === 'result_page') {
          if (scenario === 'failed' || args.id !== String(starts)) throw 'binding_changed'
          const item = (kind: string, name: string, line: string) => ({ kind, name, lines: [line], advice: '核对原表后另存副本。' })
          return {
            message: '建议修改后再发布，仍有内容未核验', execution: 'partial', decision: 'fix',
            privacy: 'matched', coverage: 'unsupported', scope: scenario === 'cancel' ? '统计未请求' : '按学号组内去重。',
            statistics: scenario === 'cancel' ? 'not_requested' : 'different',
            totals: scenario === 'cancel' ? [] : ['分组合计一致 · 84 人'],
            matches: { total: 1, items: [item('高风险 · 透视缓存', '字段 1 · 学号', '326 个缓存记录，320 个不同值')] },
            gaps: { total: 1, items: [item('图片文字未检查', '说明 · 部件 9', '请打开原图核对。')] },
            differences: scenario === 'cancel' ? {total: 0, items: []} : { total: 2, items: [
              item('统计差异', '软件学院', '原表 48 人，发布表 46 人，差额 −2 人'),
              item('统计差异', '<style>body{display:none}</style>', '原表 36 人，发布表 38 人，差额 +2 人'),
            ] },
          }
        }
        if (cmd === 'inspect_area') {
          const src = args.side === 'source'
          return {
            sheets: [{ order: 1, name: src ? '获奖明细' : '汇总', state: 'visible', available: true }],
            candidates: [{ row: 1, columns: 3, likely: true }], suggested: src ? 'A2:C5' : 'A2:C4',
            columns: (src ? ['学院','学号','金额'] : ['院系','人数','发放金额']).map((title,i) =>
              ({ index: i+1, letter: 'ABC'[i], title, empty: 0 })), hidden_rows: 0, empty_rows: 0,
          }
        }
        if (cmd === 'review_fields') return [{ column: 2, blank: 0, distinct: 2, duplicates: 2,
          placeholders: 0, precision_risk: 0, unreadable: 0, cached: 0 }]
        if (cmd === 'review_plan') {
          const { mode, published, rules } = args.draft.statistics
          if (mode === 'skip' && !published && !rules) return { ticket: 'confirm', description: '统计未请求' }
          if (published?.data !== 'A2:C3' || rules?.count.mode.distinct !== 2 ||
            rules.source_group !== 1 || rules.published_group !== 1 || rules.money.published_unit !== 'yuan' ||
            rules.total.mode !== 'global_distinct' || rules.total.row !== 4) throw 'invalid_selection'
          return { ticket: 'confirm', description: '按学号组内去重，总计人数全局去重。', example: '原表 4 行，2 组，各组人数相加 3 人，全局去重 2 人，金额合计 150.30 元。' }
        }
        throw 'unexpected'
      },
    } })
  }, scenario)
  await page.goto('/')
  await page.getByRole('button', { name: '下一步' }).click()
  await page.getByRole('button', { name: /第 1 行/ }).click()
  await page.getByRole('button', { name: '确认范围' }).click()
  await page.getByRole('button', { name: '选择禁发字段' }).click()
  await page.getByRole('checkbox', { name: /学号/ }).check()
  await page.getByRole('button', { name: '检查字段质量' }).click()
  await page.getByRole('button', { name: '统计口径' }).click()
}

test('双击只启动一次，确认取消后等待线程退出，重试不沿用旧状态', async ({ page }) => {
  await plan(page)
  await page.getByRole('radio', { name: /仅核验隐私/ }).check()
  await page.getByRole('button', { name: '确认口径' }).click()
  await page.getByRole('button', { name: '开始核验' }).dblclick()
  await expect(page.getByText(/累计解压 4,096 字节/)).toBeVisible()
  await expect(page.getByText(/核验已完成/)).toHaveCount(0)
  const stop = page.getByRole('button', { name: '取消核验' })
  await stop.click()
  await page.getByRole('button', { name: '继续核验' }).click()
  await stop.click()
  await page.getByRole('button', { name: '确认取消' }).click()
  await expect(page.getByText('正在取消核验')).toBeVisible()
  await expect(page.getByRole('button', { name: '重新核验' })).toHaveCount(0)
  await expect(page.getByText('核验已取消')).toBeVisible()
  await page.getByRole('button', { name: '重新核验' }).click()
  await expect(page.getByText('核验未完整执行')).toBeVisible()
  await expect(page.locator('.results')).toContainText('统计未请求')
  await expect(page.getByText('核验已取消')).toHaveCount(0)
})

test('跳过统计须显式选择，不要求发布表选区', async ({ page }) => {
  await plan(page)
  await expect(page.getByRole('radio', { checked: true })).toHaveCount(0)
  await page.getByRole('radio', { name: /仅核验隐私/ }).check()
  await expect(page.getByRole('combobox')).toHaveCount(0)
  await page.getByRole('button', { name: '确认口径' }).click()
  await expect(page.getByText('统计未请求', { exact: true })).toBeVisible()
  await page.getByRole('radio', { name: /同时核对统计/ }).check()
  await expect(page.getByText('统计未请求', { exact: true })).toHaveCount(0)
})

test('任务已结束但结果不可读取时不展示结论', async ({ page }) => {
  await plan(page, 'failed')
  await page.getByRole('radio', { name: /仅核验隐私/ }).check()
  await page.getByRole('button', { name: '确认口径' }).click()
  await page.getByRole('button', { name: '开始核验' }).click()
  await expect(page.getByRole('alert')).toContainText('无法读取本次结果')
  await expect(page.getByText(/未发现问题/)).toHaveCount(0)
})

async function mapped(page: Page) {
  await plan(page, 'different')
  await page.getByRole('radio', { name: /同时核对统计/ }).check()
  await page.getByRole('button', { name: /第 1 行/ }).click()
  const data = page.getByRole('textbox', { name: '数据范围' })
  await expect(data).toHaveValue('A2:C4')
  await data.fill('A2:C3')
  await page.getByRole('button', { name: '确认范围' }).click()
  const set = (name: string, value: string) => page.getByRole('combobox', { name, exact: true }).selectOption(value)
  await set('原表分组列', '1')
  await set('发布表分组列', '1')
  await set('人数口径', 'distinct')
  await set('原表去重主键', '2')
  await set('发布表人数列', '2')
  await page.getByRole('checkbox', { name: '核对金额' }).check()
  await set('原表金额列', '3')
  await set('发布表金额列', '3')
  await set('原表金额单位', 'yuan')
  await set('发布表金额单位', 'yuan')
  await set('总计口径', 'global_distinct')
  const row = page.getByRole('textbox', { name: '发布表总计行' })
  const confirm = page.getByRole('button', { name: '确认口径' })
  await row.fill('3')
  await confirm.click()
  await expect(page.getByRole('alert')).toContainText('总计')
  await expect(page.getByRole('button', { name: '开始核验' })).toBeDisabled()
  await row.fill('4')
  await confirm.click()
  await expect(page.getByText(/150.30 元/)).toBeVisible()
  return { data, set }
}

test('合计相同仍保留两处差异、未覆盖图片和高风险，组名只能作文本', async ({ page }) => {
  await mapped(page)
  await page.getByRole('button', { name: '开始核验' }).click()
  const report = page.locator('.results')
  for (const label of ['建议修改后再发布，仍有内容未核验', '核验未完整执行', '图片文字未检查',
    '高风险 · 透视缓存', '分组合计一致 · 84 人', '差额 −2 人', '差额 +2 人', '<style>body{display:none}</style>', '只读']) {
    await expect(report).toContainText(label)
  }
  await expect(report.locator('style')).toHaveCount(0)
  await expect(report).toBeVisible()
  await page.screenshot({ path: 'test-results/results.png', fullPage: true })
})

test('按需查看两个透视表，标记只在本次有效，证据不全有提示', async ({ page }) => {
  await mapped(page)
  const start = page.getByRole('button', {name: '开始核验'})
  await start.click()
  const show = page.getByRole('button', { name: /查看位置.*隐私残留/ })
  await show.click()
  await expect(page.getByText(/透视表甲/)).toBeVisible()
  await expect(page.getByText(/透视表乙/)).toBeVisible()
  await expect(page.getByText(/字典索引 0/)).toBeHidden()
  await page.getByText('技术证据').click()
  await expect(page.getByText(/字典索引 0/)).toBeVisible()
  await expect(page.getByText(/只展示部分位置/)).toBeVisible()
  const seen = page.getByRole('checkbox', {name: /已人工查看/})
  await seen.check()
  await expect(page.getByRole('heading', { name: /仍有内容未核验/ })).toBeVisible()
  await page.getByRole('button', {name: /收起位置/}).click()
  await expect(page.getByText('本次已查看')).toBeVisible()
  await page.getByRole('button', {name: '返回统计口径'}).click()
  await page.getByRole('button', {name:'确认口径'}).click()
  await start.click()
  await show.click()
  await expect(seen).not.toBeChecked()
  await expect(page.getByText('本次已查看')).toHaveCount(0)
})

test('摘要和规则分别预览，取消、重名不会显示保存成功', async ({ page }) => {
  await mapped(page)
  await page.getByRole('button', { name:'开始核验' }).click()
  const dialog = page.getByRole('dialog')
  await page.getByRole('button', {name: '预览摘要'}).click()
  await expect(dialog).toContainText('省略')
  await expect(dialog.locator('pre')).not.toContainText('学号')
  await expect(dialog.locator('pre')).toContainText('exit_code')
  await dialog.getByRole('button', {name: '保存摘要'}).click()
  await expect(page.getByText('已取消保存')).toBeVisible()
  await page.getByRole('button', {name: '预览规则'}).click()
  await expect(dialog).toContainText('列名')
  await expect(dialog.locator('pre')).toContainText('学号')
  await dialog.getByRole('button', {name:'保存规则'}).click()
  await expect(page.getByRole('alert')).toContainText('重名')
  await expect(page.locator('.exports pre')).toHaveCount(0)
  await expect(page.getByText(/已保存/)).toHaveCount(0)
})

test('独立发布范围与四行口径，调整总计或列绑定立即失效', async ({ page }) => {
  const { data, set } = await mapped(page)
  await page.screenshot({ path: 'test-results/plan.png', fullPage: true })
  await set('发布表金额单位', 'fen')
  await expect(page.getByText(/150.30 元/)).toHaveCount(0)
  await data.fill('A3:C3')
  await expect(page.getByRole('combobox', { name: '人数口径' })).toHaveCount(0)
})
