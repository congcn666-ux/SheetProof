import { expect, test } from '@playwright/test'

test('低置信度表头需手选，更换范围、标题或工作表会撤销原绑定', async ({ page }) => {
  await page.addInitScript(() => {
    const view = {
      revision: '1', source: { token: 'x', name: '原表.xlsx', sheets: 2 },
      published: { token: 'y', name: '发布.xlsx', sheets: 1 },
    }
    Object.assign(window, { isTauri: true, __TAURI_INTERNALS__: {
      async invoke(cmd: string, args: {query: {sheet?: number, header?: number, data?: string}}) {
        if (cmd === 'inputs') return view
        if (cmd !== 'inspect_area') throw 'unexpected'
        const { sheet, header, data } = args.query
        const sheets = [
          { order: 1, name: '奖学金明细', state: 'visible', available: true },
          { order: 2, name: '备份', state: 'very_hidden', available: true },
        ]
        const candidates = [{ row: 4, columns: 3, likely: false, hidden: false, merged: false }]
        if (data === 'C9:C10') throw 'empty_selection'
        if (header && header !== 4) throw 'invalid_header'
        const columns = ['学院', '编号', '编号'].map((title,i) => ({
          index: i+1, title, letter: 'ABC'[i], duplicate: i>0, hidden: i===2, empty: data ? 2 : null,
        })).filter(c => data !== 'C5:C8' || c.index === 3)
        return {
          sheets, candidates: sheet ? candidates : [], suggested: header ? 'A5:C8' : null,
          columns: header ? columns : [], hidden_rows: 2, empty_rows: 1,
        }
      },
    } })
  })
  await page.goto('/')
  await page.getByRole('button', { name: '下一步' }).click()
  const sheet = page.getByRole('combobox', { name: '工作表', exact: true })
  const row = page.getByLabel('表头行', { exact: true })
  const data = page.getByLabel('数据范围', { exact: true })
  await sheet.selectOption('1')
  const candidate = page.getByRole('button', { name: /第 4 行/ })
  await expect(candidate).toContainText('需确认')
  await expect(row).toHaveValue('')
  await expect(page.getByText('编号', { exact: true })).toHaveCount(0)
  await candidate.click()
  await expect(data).toHaveValue('A5:C8')
  await expect(page.getByText('编号', { exact: true })).toHaveCount(2)
  await expect(page.getByRole('row').filter({ hasText: 'C' })).toContainText('隐藏列')
  await page.screenshot({ path: 'test-results/area.png', fullPage: true })
  await data.fill('c5:c8')
  const confirm = page.getByRole('button', { name: '确认范围' })
  await confirm.click()
  const bound = page.getByText(/已确认 C5:C8/)
  await expect(bound).toBeVisible()
  await expect(page.getByText('编号', { exact: true })).toHaveCount(1)
  await data.fill('C9:C10')
  await expect(bound).toHaveCount(0)
  await confirm.click()
  await expect(page.getByRole('alert')).toContainText('没有数据')
  await expect(bound).toHaveCount(0)
  await data.fill('C5:C8')
  await confirm.click()
  await expect(bound).toBeVisible()
  await row.fill('3')
  await expect(bound).toHaveCount(0)
  await expect(data).toHaveValue('')
  await row.fill('4')
  await page.getByRole('button', { name: '读取表头' }).click()
  await expect(data).toHaveValue('A5:C8')
  await confirm.click()
  await expect(page.getByText(/已确认 A5:C8/)).toBeVisible()
  await sheet.selectOption('2')
  await expect(page.getByText(/已确认/)).toHaveCount(0)
  await expect(row).toHaveValue('')
  await expect(page.getByRole('table')).toHaveCount(0)
  await expect(sheet.locator('option:checked')).toContainText('深度隐藏')
})
