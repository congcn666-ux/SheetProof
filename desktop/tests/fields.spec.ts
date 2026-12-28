import { test, expect, type Page } from '@playwright/test'

async function openFields(page: Page) {
  await page.addInitScript(() => {
    const view = {
      revision: 'r', source: { token: 's', name: '原表.xlsx', sheets: 1 },
      published: { token: 'p', name: '发布.xlsx', sheets: 1 },
    }
    let requests = 0
    Object.assign(window, { isTauri: true, __TAURI_INTERNALS__: {
      async invoke(cmd: string, args: {
        fields: {column: number}[], query: { header?: number }, column?: number,
      }) {
        if (cmd === 'inputs') return view
        if (cmd === 'inspect_area') return {
          sheets: [{ order: 1, name: '明细', state: 'visible', available: true }],
          candidates: [{ row: 1, columns: 3, likely: true }],
          suggested: 'A2:C5', hidden_rows: 0, empty_rows: 0,
          columns: args.query.header ? ['学院','学号','电子邮箱'].map((title,i) =>
            ({ index: i+1, title, letter: 'ABC'[i], empty: i === 2 ? 4 : 0 })) : [],
        }
        if (cmd === 'review_fields') return args.fields.map(({column}) => ({
          column, blank: column === 3 ? 4 : 0, distinct: column === 3 ? 0 : 3, duplicates: 1,
          precision_risk: 1, cached: 0, unreadable: 0, placeholders: 1,
        }))
        if (cmd === 'field_examples' && args.column === 2) {
          requests++
          if (requests > 1) await new Promise(resolve => setTimeout(resolve, 200))
          return ['SYNTHETIC_EXAMPLE_' + requests]
        }
        throw 'unexpected'
      },
    } })
  })
  await page.goto('/')
  await page.getByRole('button', { name: '下一步' }).click()
  await page.getByRole('button', { name: /第 1 行/ }).click()
  await page.getByRole('button', { name: '确认范围' }).click()
  await page.getByRole('button', { name: '选择禁发字段' }).click()
}

test('推荐不默认勾选，语义可改，空列阻止继续，改变字段撤销预检', async ({ page }) => {
  await openFields(page)
  const check = page.getByRole('button', { name: '检查字段质量' })
  await expect(page.locator('input:checked')).toHaveCount(0)
  await expect(check).toBeDisabled()
  const id = page.getByRole('checkbox', { name: /学号/ })
  const email = page.getByRole('checkbox', { name: /电子邮箱/ })
  await expect(page.locator('.field-panel').getByText('推荐', { exact: true })).toHaveCount(2)
  await id.check()
  const semantic = page.getByRole('combobox', { name: /学号/ })
  await expect(semantic).toHaveValue('identifier')
  await semantic.selectOption('text')
  await email.check()
  await check.click()
  await expect(page.getByRole('alert')).toContainText('取消勾选')
  await expect(page.getByText(/精度风险 1/).first()).toBeVisible()
  await email.uncheck()
  await expect(page.getByRole('alert')).toHaveCount(0)
  await check.click()
  await expect(page.getByText(/已检查 1 个字段/)).toBeVisible()
  await page.screenshot({ path: 'test-results/fields.png', fullPage: true })
  await semantic.selectOption('phone')
  await expect(page.getByText(/已检查/)).toHaveCount(0)
  await page.getByRole('button', { name: '返回原表范围' }).click()
  await page.getByRole('button', { name: '选择禁发字段' }).click()
  await expect(page.locator('input:checked')).toHaveCount(0)
})

test('样例只在主动预览时出现，关闭、失焦和迟到返回都不遗留', async ({ page }) => {
  await openFields(page)
  await page.getByRole('checkbox', { name: /学号/ }).check()
  const show = page.getByRole('button', { name: /查看.*学号.*样例/ })
  await show.click()
  await expect(page.getByRole('dialog')).toContainText('SYNTHETIC_EXAMPLE_1')
  await page.keyboard.press('Escape')
  await expect(show).toBeFocused()
  await expect(page.locator('body')).not.toContainText('SYNTHETIC_EXAMPLE')
  await show.click()
  await page.getByRole('button', { name: '关闭样例' }).click()
  await page.waitForTimeout(260)
  await expect(page.locator('body')).not.toContainText('SYNTHETIC_EXAMPLE')
  await show.click()
  await expect(page.getByRole('dialog')).toContainText('SYNTHETIC_EXAMPLE_3')
  await page.evaluate(() => window.dispatchEvent(new Event('blur')))
  await expect(page.locator('body')).not.toContainText('SYNTHETIC_EXAMPLE')
  expect(await page.evaluate(() => localStorage.length + sessionStorage.length)).toBe(0)
})
