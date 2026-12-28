import { test, expect, type Page } from '@playwright/test'

async function openStats(page: Page, mode: 'exact' | 'moved' | 'invalid' | 'conflict') {
  await page.addInitScript(scenario => {
    const view = {
      revision: '1',
      source: { name: '内部.xlsx', token: 'a', sheets: 1 },
      published: { name: '公示.xlsx', token: 'b', sheets: 1 },
    }
    const calls: string[] = []
    Object.assign(window, {
      __tplCalls: calls,
      isTauri: true,
      __TAURI_INTERNALS__: {
        async invoke(cmd: string, args: Record<string, unknown>) {
          calls.push(cmd)
          if (cmd === 'inputs') return view
          if (cmd === 'recheck_state') return null
          if (cmd === 'inspect_area') {
            const src = args.side === 'source'
            return {
              sheets: [{ order: 1, name: src ? '获奖明细' : '公示', state: 'visible', available: true }],
              candidates: [{ row: 1, columns: 3, likely: true }],
              suggested: src ? 'A2:C5' : 'A2:C3',
              columns: (src ? ['学院', '学号', '金额'] : ['院系', '人数', '发放金额']).map((title, i) => ({
                index: i + 1, letter: 'ABC'[i], title, empty: 0,
              })),
              hidden_rows: 0, empty_rows: 0,
            }
          }
          if (cmd === 'review_fields') {
            return [{ column: 2, blank: 0, distinct: 2, duplicates: 2, placeholders: 0, precision_risk: 0, unreadable: 0, cached: 0 }]
          }
          if (cmd === 'review_plan') {
            return { ticket: 'manual-1', description: '手工口径已确认（统计未请求）' }
          }
          if (cmd === 'preview_approved_template') {
            if (args.ticket !== 'manual-1') throw 'stale'
            return { save_ticket: 'save-1', json: '{"policy_version":1,"source":{"sheet_name":"获奖明细"}}' }
          }
          if (cmd === 'save_approved_template') {
            if (args.saveTicket !== 'save-1') throw 'stale'
            return true
          }
          if (cmd === 'load_template') {
            if (scenario === 'invalid') throw 'invalid_template'
            const preview = {
              policy_version: 1,
              normalization_version: 1,
              source: { sheet_order: 1, sheet_name: '获奖明细', header_row: 1, data: scenario === 'moved' ? 'A2:D5' : 'A2:C5' },
              fields: [{ column: scenario === 'moved' ? 3 : 2, letter: scenario === 'moved' ? 'C' : 'B', title: '学号', semantic: 'identifier' }],
              statistics_requested: true,
              published: { sheet_order: 1, sheet_name: '公示', header_row: 1, data: 'A2:C3' },
              json: '{"policy_version":1,"prohibited":[{"column":2}]}',
            }
            if (scenario === 'exact') {
              return { status: 'exact', token: 'tpl-exact', preview, shifts: [], conflicts: [] }
            }
            if (scenario === 'moved') {
              return {
                status: 'needs_confirmation',
                token: 'tpl-moved',
                preview,
                shifts: [{ role: 'source', kind: 'column_moved', title: '学号', from_letter: 'B', to_letter: 'C' }],
                conflicts: [],
              }
            }
            return {
              status: 'conflict',
              token: null,
              preview,
              shifts: [],
              conflicts: [{ role: 'source', code: 'header_ambiguous', title: '学号' }],
            }
          }
          if (cmd === 'apply_template') {
            if (args.token === 'tpl-moved' && !args.confirmRebind) throw 'confirmation_required'
            return {
              ticket: args.token === 'tpl-moved' ? 'tpl-rebound-ticket' : 'tpl-exact-ticket',
              description: args.token === 'tpl-moved' ? '原表「获奖明细」A2:D5，已按新列重绑。' : '原表「获奖明细」A2:C5，原模板精确匹配。',
              can_undo: true,
              rebound: args.token === 'tpl-moved',
            }
          }
          if (cmd === 'undo_template') {
            return { restored_ticket: 'manual-1' }
          }
          throw 'unexpected:' + cmd
        },
      },
    })
  }, mode)

  await page.goto('/')
  await page.getByRole('button', { name: '下一步' }).click()
  await page.getByRole('button', { name: /第 1 行/ }).click()
  await page.getByRole('button', { name: '确认范围' }).click()
  await page.getByRole('button', { name: '选择禁发字段' }).click()
  await page.getByRole('checkbox', { name: /学号/ }).check()
  await page.getByRole('button', { name: '检查字段质量' }).click()
  await page.getByRole('button', { name: '统计口径' }).click()
}

test('显式保存模板预览、载入匹配模板应用与撤销恢复原计划', async ({ page }) => {
  await openStats(page, 'exact')
  await page.getByRole('radio', { name: /仅核验隐私/ }).check()
  await page.getByRole('button', { name: '确认口径' }).click()
  await expect(page.getByText('手工口径已确认（统计未请求）')).toBeVisible()

  // 显式预览并保存模板
  await page.getByRole('button', { name: '保存为模板' }).click()
  const saveDlg = page.getByRole('dialog')
  await expect(saveDlg).toContainText('不包含任何原表单元格值或本机文件路径')
  await saveDlg.getByRole('button', { name: '新建保存模板' }).click()
  await expect(page.getByText('规则模板已保存')).toBeVisible()

  // 载入精确匹配模板并应用
  await page.getByRole('button', { name: '载入规则模板' }).click()
  const loadDlg = page.getByRole('dialog')
  await expect(loadDlg).toContainText('规则模板预览')
  await loadDlg.getByRole('button', { name: '应用模板' }).click()
  await expect(page.getByText('原表「获奖明细」A2:C5，原模板精确匹配。')).toBeVisible()
  await expect(page.getByRole('button', { name: '开始核验' })).toBeEnabled()

  // 撤销模板恢复原手工已确认计划
  await page.getByRole('button', { name: '撤销模板' }).click()
  await expect(page.getByText('已撤销模板并恢复应用前状态')).toBeVisible()
  await expect(page.getByText('手工口径已确认（统计未请求）')).toBeVisible()
})

test('列移动必须勾选确认后才可重绑应用', async ({ page }) => {
  await openStats(page, 'moved')
  await page.getByRole('button', { name: '载入规则模板' }).click()
  const dlg = page.getByRole('dialog')
  await expect(dlg).toContainText('原表列「学号」已移动：B 列 → C 列')
  const confirmBtn = dlg.getByRole('button', { name: '确认列移动并应用' })
  await expect(confirmBtn).toBeDisabled()
  await dlg.getByRole('checkbox', { name: /我已核对以上列移动/ }).check()
  await expect(confirmBtn).toBeEnabled()
  await confirmBtn.click()
  await expect(page.getByText('已确认列移动并应用重绑后的规则模板')).toBeVisible()
  await expect(page.getByText('原表「获奖明细」A2:D5，已按新列重绑。')).toBeVisible()
})

test('无效模板与同名列冲突均不影响已有已确认口径', async ({ page }) => {
  await openStats(page, 'invalid')
  await page.getByRole('radio', { name: /仅核验隐私/ }).check()
  await page.getByRole('button', { name: '确认口径' }).click()
  await expect(page.getByText('手工口径已确认（统计未请求）')).toBeVisible()

  await page.getByRole('button', { name: '载入规则模板' }).click()
  await expect(page.getByRole('alert')).toContainText('现有配置未受影响')
  // 原手工口径与开始核验按钮保持完好
  await expect(page.getByText('手工口径已确认（统计未请求）')).toBeVisible()
  await expect(page.getByRole('button', { name: '开始核验' })).toBeEnabled()
})

test('同名列歧义冲突禁止应用且不破坏现有状态', async ({ page }) => {
  await openStats(page, 'conflict')
  await page.getByRole('button', { name: '载入规则模板' }).click()
  const dlg = page.getByRole('dialog')
  await expect(dlg).toContainText('存在多个同名列「学号」')
  await expect(dlg.getByRole('button', { name: /应用/ })).toHaveCount(0)
  await dlg.getByRole('button', { name: '关闭' }).click()
})
