import { test, expect, type Page } from '@playwright/test'

async function tabTo(page: Page, match: { role?: string, name: RegExp | string }) {
  for (let i = 0; i < 60; i++) {
    const hit = await page.evaluate(({ role, pattern }) => {
      const el = document.activeElement as HTMLElement | null
      if (!el || el === document.body) return false
      const tag = el.tagName.toLowerCase()
      const explicitRole = el.getAttribute('role')
      const inferred = explicitRole
        ?? (tag === 'button' ? 'button'
          : tag === 'input' ? ((el as HTMLInputElement).type === 'checkbox' ? 'checkbox'
            : (el as HTMLInputElement).type === 'radio' ? 'radio' : 'textbox')
          : tag === 'select' ? 'combobox' : tag)
      if (role && inferred !== role) return false
      const label = (
        el.getAttribute('aria-label')
        || (el.closest('label')?.textContent ?? '')
        || el.textContent
        || ''
      ).replace(/\s+/g, ' ').trim()
      return new RegExp(pattern).test(label)
    }, { role: match.role, pattern: typeof match.name === 'string' ? match.name : match.name.source })
    if (hit) return
    await page.keyboard.press('Tab')
  }
  throw new Error('Could not reach control via keyboard Tab: ' + String(match.name))
}

test('仅键盘完成从导入到复查全流程，风险不依赖颜色且弹窗归还焦点', async ({ page }) => {
  await page.addInitScript(() => {
    let rev = 1
    let runs = 0
    let ready = false
    let hasBaseline = false
    let source: { name: string, token: string, sheets: number } | null = null
    let published: { name: string, token: string, sheets: number } | null = null
    const view = () => ({ revision: String(rev), source, published })
    const report = (runId: number) => ({
      message: runId === 1 ? '建议修改后再发布，仍有内容未核验' : '未发现所选规则范围内的匹配',
      decision: runId === 1 ? 'fix' : 'clean',
      execution: runId === 1 ? 'partial' : 'complete',
      privacy: runId === 1 ? 'matched' : 'no_match',
      statistics: 'not_requested',
      coverage: runId === 1 ? 'unsupported' : 'checked',
      scope: '统计未请求',
      totals: [],
      matches: runId === 1
        ? { total: 1, items: [{ kind: '高风险 · 透视缓存', name: '字段 1 · 学号', lines: ['2 个缓存记录，2 个不同值'], advice: '新建空白工作簿。' }] }
        : { total: 0, items: [] },
      differences: { total: 0, items: [] },
      gaps: runId === 1
        ? { total: 1, items: [{ kind: '图片文字未检查', name: '说明 · 部件 5', lines: [], advice: '人工打开原图核对。' }] }
        : { total: 0, items: [] },
      recheck: runId > 1 ? {
        previous_name: '泄露版.xlsx',
        compatibility: { kind: 'comparable' },
        summary: '复查对照：已解决 1 项。',
        comparison: {
          compatibility: { kind: 'comparable' },
          still_present: 0, resolved: 1, new_issues: 0, scope_expanded: 0, uncomparable: 0,
          items: [{ domain: 'privacy', status: 'resolved', rule: 'PRIV-PIVOT', label: '第 2 列「学号」 · 透视缓存', detail: '新包清单已确认不包含透视缓存，原问题已解决。' }],
        },
      } : null,
    })
    Object.assign(window, { isTauri: true, __TAURI_INTERNALS__: {
      async invoke(cmd: string, args: { change?: { action: string, side?: string }, side?: string }) {
        if (cmd === 'inputs') return view()
        if (cmd === 'change_inputs') {
          rev++
          ready = false
          if (args.change?.side === 'source') source = { name: '内部原表.xlsx', token: 's' + rev, sheets: 1 }
          if (args.change?.side === 'published') published = { name: hasBaseline ? '干净新版.xlsx' : '泄露版.xlsx', token: 'p' + rev, sheets: 1 }
          return view()
        }
        if (cmd === 'recheck_state') {
          if (!hasBaseline) return null
          return {
            previous_name: '泄露版.xlsx', stale: !ready, source_matches: true,
            statistics_requested: false, can_quick_recheck: !ready,
            previous_results: !ready ? report(1) : null,
          }
        }
        if (cmd === 'prepare_recheck') return { status: 'ready', ticket: 'recheck', statistics_requested: false }
        if (cmd === 'inspect_area') {
          return {
            sheets: [{ order: 1, name: '获奖明细', state: 'visible', available: true }],
            candidates: [{ row: 1, columns: 2, likely: true }],
            suggested: 'A2:B5',
            columns: [{ index: 1, letter: 'A', title: '学院', empty: 0 }, { index: 2, letter: 'B', title: '学号', empty: 0 }],
            hidden_rows: 0, empty_rows: 0,
          }
        }
        if (cmd === 'review_fields') return [{ column: 2, blank: 0, distinct: 2, duplicates: 0, placeholders: 0, precision_risk: 1, unreadable: 0, cached: 0 }]
        if (cmd === 'review_plan') return { ticket: 'go', description: '统计未请求' }
        if (cmd === 'start_check') { runs++; ready = true; hasBaseline = true; return String(runs) }
        if (cmd === 'check_status') return { state: 'ready', execution: runs === 1 ? 'partial' : 'complete' }
        if (cmd === 'result_page') return report(runs)
        if (cmd === 'issue_detail') return { locations: ['汇总 → 透视表 1 → 学号'], consumers: 1, evidence: ['缓存第 1 条记录'], truncated: false }
        if (cmd === 'preview_export') return { ticket: 't1', json: '{"exit_code":3}' }
        throw 'unexpected:' + cmd
      },
    } })
  })

  await page.goto('/')
  // 键盘打开和关闭帮助弹窗，焦点回到触发按钮
  await tabTo(page, { role: 'button', name: /使用说明/ })
  await page.keyboard.press('Enter')
  await expect(page.getByRole('dialog')).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(page.getByRole('dialog')).toBeHidden()
  await expect(page.getByRole('button', { name: /使用说明/ })).toBeFocused()

  // 仅键盘选择双文件并进入下一步
  await tabTo(page, { role: 'button', name: /选择内部原表/ })
  await page.keyboard.press('Enter')
  await expect(page.getByText('内部原表.xlsx')).toBeVisible()
  await tabTo(page, { role: 'button', name: /选择准备发出的版本/ })
  await page.keyboard.press('Enter')
  await expect(page.getByText('泄露版.xlsx')).toBeVisible()
  await tabTo(page, { role: 'button', name: /^下一步$/ })
  await page.keyboard.press('Enter')

  // 仅键盘确认原表范围
  await expect(page.getByRole('heading', { name: '确认原表范围' })).toBeFocused()
  await tabTo(page, { role: 'button', name: /第 1 行/ })
  await page.keyboard.press('Enter')
  await tabTo(page, { role: 'button', name: /^确认范围$/ })
  await page.keyboard.press('Enter')
  await tabTo(page, { role: 'button', name: /选择禁发字段/ })
  await page.keyboard.press('Enter')

  // 仅键盘勾选禁发字段并验证非颜色文字风险提示
  await tabTo(page, { role: 'checkbox', name: /学号/ })
  await page.keyboard.press('Space')
  await tabTo(page, { role: 'button', name: /检查字段质量/ })
  await page.keyboard.press('Enter')
  await expect(page.getByText('长数字可能已丢失精度，请对照原始记录。')).toBeVisible()
  await tabTo(page, { role: 'button', name: /^统计口径$/ })
  await page.keyboard.press('Enter')

  // 仅键盘进入单选组并用方向键选择跳过统计，再开始核验
  await tabTo(page, { role: 'radio', name: /同时核对统计/ })
  await page.keyboard.press('ArrowDown')
  await expect(page.getByRole('radio', { name: /仅核验隐私/ })).toBeChecked()
  await tabTo(page, { role: 'button', name: /^确认口径$/ })
  await page.keyboard.press('Enter')
  await tabTo(page, { role: 'button', name: /^开始核验$/ })
  await page.keyboard.press('Enter')

  // 结果页：文字标识风险，键盘展开详情与预览弹窗并验证关闭后焦点归还
  await expect(page.getByRole('heading', { name: /建议修改后再发布/ })).toBeFocused()
  await expect(page.locator('.results')).toContainText('高风险 · 透视缓存')
  await expect(page.locator('.results')).toContainText('图片文字未检查')
  await tabTo(page, { role: 'button', name: /查看位置/ })
  await page.keyboard.press('Enter')
  await expect(page.getByText('汇总 → 透视表 1 → 学号')).toBeVisible()
  await tabTo(page, { role: 'button', name: /^预览摘要$/ })
  await page.keyboard.press('Enter')
  await expect(page.getByRole('dialog')).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(page.getByRole('button', { name: /^预览摘要$/ })).toBeFocused()

  // 仅键盘换入新版复查并确认已解决
  await page.keyboard.press('Shift+Tab')
  await page.keyboard.press('Shift+Tab')
  await expect(page.getByRole('button', { name: /^换入新版复查$/ })).toBeFocused()
  await page.keyboard.press('Enter')
  await expect(page.getByRole('heading', { name: /已换入新文件，旧结论已标为上一版本/ })).toBeFocused()
  await tabTo(page, { role: 'button', name: /按原规则复查新版/ })
  await page.keyboard.press('Enter')
  await expect(page.locator('.recheck-counts')).toContainText('已解决 1')
})

test('各步骤发生校验错误后，焦点自动回到可修正项', async ({ page }) => {
  await page.addInitScript(() => {
    let pickAttempt = 0
    const view = {
      revision: '1',
      source: { name: '原表.xlsx', token: 's1', sheets: 1 },
      published: null as { name: string, token: string, sheets: number } | null,
    }
    Object.assign(window, { isTauri: true, __TAURI_INTERNALS__: {
      async invoke(cmd: string, args: { query?: { header?: number, data?: string }, fields?: { column: number }[], draft?: { statistics?: { rules?: { total?: { row: number } } } } }) {
        if (cmd === 'inputs') return view
        if (cmd === 'recheck_state') return null
        if (cmd === 'change_inputs') {
          pickAttempt++
          if (pickAttempt === 1) throw 'same_file'
          view.published = { name: '公示.xlsx', token: 'p1', sheets: 1 }
          view.revision = '2'
          return { ...view }
        }
        if (cmd === 'inspect_area') {
          if (args.query?.data === 'BAD') throw 'invalid_selection'
          return {
            sheets: [{ order: 1, name: '表1', state: 'visible', available: true }],
            candidates: [{ row: 1, columns: 3, likely: true }],
            suggested: 'A2:C4',
            columns: ['学院', '学号', '空列'].map((title, i) => ({ index: i + 1, letter: 'ABC'[i], title, empty: i === 2 ? 3 : 0 })),
            hidden_rows: 0, empty_rows: 0,
          }
        }
        if (cmd === 'review_fields') {
          return (args.fields ?? []).map(f => ({
            column: f.column, blank: f.column === 3 ? 3 : 0, distinct: f.column === 3 ? 0 : 2,
            duplicates: 0, placeholders: 0, precision_risk: 0, unreadable: 0, cached: 0,
          }))
        }
        if (cmd === 'review_plan') {
          if (args.draft?.statistics?.rules?.total?.row === 3) throw 'invalid_selection'
          return { ticket: 'ok', description: '口径确认' }
        }
        throw 'unexpected:' + cmd
      },
    } })
  })

  await page.goto('/')
  // 1. 导入重复文件报错 -> 焦点回到触发侧选择按钮
  const pickPub = page.getByRole('button', { name: '选择准备发出的版本' })
  await pickPub.click()
  await expect(page.getByRole('alert')).toContainText('同一个文件')
  await expect(pickPub).toBeFocused()
  await pickPub.click()
  await page.getByRole('button', { name: '下一步' }).click()

  // 2. 非法表头行号 -> 焦点回到表头行输入框
  const headerInput = page.getByRole('textbox', { name: '表头行' })
  await headerInput.fill('0')
  await page.getByRole('button', { name: '读取表头' }).click()
  await expect(page.getByRole('alert')).toContainText('表头行号')
  await expect(headerInput).toBeFocused()

  // 3. 非法数据范围 -> 焦点回到数据范围输入框
  await page.getByRole('button', { name: /第 1 行/ }).click()
  const rangeInput = page.getByRole('textbox', { name: '数据范围' })
  await rangeInput.fill('BAD')
  await page.getByRole('button', { name: '确认范围' }).click()
  await expect(page.getByRole('alert')).toContainText('数据范围')
  await expect(rangeInput).toBeFocused()

  await rangeInput.fill('A2:C4')
  await page.getByRole('button', { name: '确认范围' }).click()
  await page.getByRole('button', { name: '选择禁发字段' }).click()

  // 4. 空列阻断 -> 焦点回到该空列复选框
  const emptyCheckbox = page.getByRole('checkbox', { name: /空列/ })
  await emptyCheckbox.check()
  await page.getByRole('button', { name: '检查字段质量' }).click()
  await expect(page.getByRole('alert')).toContainText('空列')
  await expect(emptyCheckbox).toBeFocused()

  await emptyCheckbox.uncheck()
  await page.getByRole('checkbox', { name: /学号/ }).check()
  await page.getByRole('button', { name: '检查字段质量' }).click()
  await page.getByRole('button', { name: '统计口径' }).click()

  // 5. 统计口径总计行冲突 -> 焦点回到总计行输入框
  await page.getByRole('radio', { name: /同时核对统计/ }).check()
  await page.getByRole('button', { name: /第 1 行/ }).click()
  await page.getByRole('button', { name: '确认范围' }).click()
  const set = (name: string, val: string) => page.getByRole('combobox', { name, exact: true }).selectOption(val)
  await set('原表分组列', '1')
  await set('发布表分组列', '1')
  await set('人数口径', 'rows')
  await set('发布表人数列', '2')
  await set('总计口径', 'group_sum')
  const totalRow = page.getByRole('textbox', { name: '发布表总计行' })
  await totalRow.fill('3')
  await page.getByRole('button', { name: '确认口径' }).click()
  await expect(page.getByRole('alert')).toContainText('总计行')
  await expect(totalRow).toBeFocused()
})

test('200% 缩放等效小视口、超长表名与结果及透视表多页分页均可触达且无水平溢出', async ({ page }) => {
  // 1120x760 窗口在 200% 缩放下对应 560x380 CSS 视口
  await page.setViewportSize({ width: 560, height: 380 })
  const longName = '2026年度全校各学院国家励志奖学金初审汇总与复核对照明细工作簿_超长无空格名称测试'.repeat(2)
  await page.addInitScript(longName => {
    const view = {
      revision: '1',
      source: { name: longName + '.xlsx', token: 's1', sheets: 1 },
      published: { name: '公示_' + longName + '.xlsx', token: 'p1', sheets: 1 },
    }
    const allMatches = Array.from({ length: 12 }, (_, i) => ({
      kind: '高风险 · 透视缓存',
      name: `第 ${i + 1} 项 · ${longName}`,
      lines: [`${i + 1} 个缓存记录`],
      advice: '新建空白工作簿。',
    }))
    const allLocations = Array.from({ length: 12 }, (_, i) => `${longName} → 透视表 ${i + 1} → 学号`)
    Object.assign(window, { isTauri: true, __TAURI_INTERNALS__: {
      async invoke(cmd: string, args: { offsets?: number[], offset?: number }) {
        if (cmd === 'inputs') return view
        if (cmd === 'recheck_state') return null
        if (cmd === 'inspect_area') {
          return {
            sheets: [{ order: 1, name: longName, state: 'visible', available: true }],
            candidates: [{ row: 1, columns: 2, likely: true }],
            suggested: 'A2:B5',
            columns: [{ index: 1, letter: 'A', title: longName, empty: 0 }, { index: 2, letter: 'B', title: '学号_' + longName, empty: 0 }],
            hidden_rows: 0, empty_rows: 0,
          }
        }
        if (cmd === 'review_fields') return [{ column: 2, blank: 0, distinct: 2, duplicates: 0, placeholders: 0, precision_risk: 0, unreadable: 0, cached: 0 }]
        if (cmd === 'review_plan') return { ticket: 'go', description: '统计未请求' }
        if (cmd === 'start_check') return '1'
        if (cmd === 'check_status') return { state: 'ready', execution: 'complete' }
        if (cmd === 'result_page') {
          const start = args.offsets?.[0] ?? 0
          return {
            message: '建议修改后再发布', decision: 'fix', execution: 'complete',
            privacy: 'matched', statistics: 'not_requested', coverage: 'checked',
            scope: '统计未请求', totals: [],
            matches: { total: 12, items: allMatches.slice(start, start + 10) },
            differences: { total: 0, items: [] },
            gaps: { total: 0, items: [] },
          }
        }
        if (cmd === 'issue_detail') {
          const off = args.offset ?? 0
          return { locations: allLocations.slice(off, off + 10), consumers: 12, evidence: ['缓存记录 1'], truncated: false }
        }
        throw 'unexpected:' + cmd
      },
    } })
  }, longName)

  const assertNoOverflow = async () => {
    const overflow = await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth)
    expect(overflow).toBeLessThanOrEqual(1)
  }

  await page.goto('/')
  await assertNoOverflow()
  await page.getByRole('button', { name: '下一步' }).click()
  await assertNoOverflow()
  await page.getByRole('button', { name: /第 1 行/ }).click()
  await page.getByRole('button', { name: '确认范围' }).click()
  await page.getByRole('button', { name: '选择禁发字段' }).click()
  await assertNoOverflow()
  await page.getByRole('checkbox', { name: /学号/ }).check()
  await page.getByRole('button', { name: '检查字段质量' }).click()
  await page.getByRole('button', { name: '统计口径' }).click()
  await page.getByRole('radio', { name: /仅核验隐私/ }).check()
  await page.getByRole('button', { name: '确认口径' }).click()
  await assertNoOverflow()
  await page.getByRole('button', { name: '开始核验' }).click()
  await assertNoOverflow()

  // 结果页多页分页与焦点管理
  await expect(page.getByText('1–10 / 12')).toBeVisible()
  await page.getByRole('button', { name: '下一页' }).click()
  await expect(page.getByText('11–12 / 12')).toBeVisible()
  await expect(page.locator('#section-0')).toBeFocused()
  await page.getByRole('button', { name: '上一页' }).click()
  await expect(page.getByText('1–10 / 12')).toBeVisible()

  // 关联透视表多组分页
  await page.getByRole('button', { name: /查看位置.*第 1 项/ }).click()
  await expect(page.getByText('共 12 个透视表使用同一缓存')).toBeVisible()
  await expect(page.getByRole('navigation', { name: '关联透视表分页' })).toContainText('1–10 / 12')
  await page.getByRole('button', { name: '下一组' }).click()
  await expect(page.getByRole('navigation', { name: '关联透视表分页' })).toContainText('11–12 / 12')
  await assertNoOverflow()

  // 关键动作（预览摘要、换入新版复查）在 200% 缩放小视口下可滚动触达
  const summaryBtn = page.getByRole('button', { name: '预览摘要' })
  await summaryBtn.scrollIntoViewIfNeeded()
  await expect(summaryBtn).toBeVisible()
  const recheckBtn = page.getByRole('button', { name: '换入新版复查' })
  await recheckBtn.scrollIntoViewIfNeeded()
  await expect(recheckBtn).toBeVisible()
})
