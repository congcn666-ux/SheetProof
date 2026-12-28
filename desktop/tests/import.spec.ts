import { test, expect, type Page } from '@playwright/test'

async function setup(page: Page, picks: string[]) {
  await page.addInitScript((queue: string[]) => {
    type File = { token: string, name: string, sheets: number }
    type Command = { action: string, side: 'source' | 'published', ticket?: string }
    const view = { revision: '0', source: null as File | null, published: null as File | null }
    const names = { first: '内部.xlsx', second: '公示.xlsx' }
    const bridge = {
      async invoke(cmd: string, args: { keys: Record<string, string|null>, change: Command }) {
        if (cmd === 'inputs') return structuredClone(view)
        const { keys, change } = args
        if (cmd !== 'change_inputs' || keys.revision !== view.revision ||
          keys.source !== (view.source?.token ?? null) || keys.published !== (view.published?.token ?? null))
          throw 'binding_changed'
        if (change.action === 'swap') {
          const old = view.source
          view.source = view.published
          view.published = old
        } else if (change.action === 'clear') {
          view[change.side] = null
        } else {
          const name = change.action === 'drop'
            ? names[change.ticket as keyof typeof names] : queue.shift()
          if (!name) return structuredClone(view)
          if (name.startsWith('!')) throw name.slice(1)
          if (name === view[change.side === 'source' ? 'published' : 'source']?.name) throw 'same_file'
          view[change.side] = { name, token: 'ticket' + view.revision, sheets: 2 }
        }
        view.revision = String(Number(view.revision) + 1)
        return structuredClone(view)
      },
    }
    Object.assign(window, { isTauri: true, __TAURI_INTERNALS__: bridge })
  }, picks)
  await page.goto('/')
  await expect(page.getByRole('button', { name: '选择内部原表' })).toBeEnabled()
}

async function drop(page: Page, side: string, ticket: string) {
  await page.locator('[data-side="' + side + '"] h2').evaluate((el, ticket) => {
    const { x, y } = el.getBoundingClientRect()
    window.dispatchEvent(new CustomEvent('sheetproof-drop', {
      detail: { ticket, x: (x + 3) * devicePixelRatio, y: (y + 3) * devicePixelRatio },
    }))
  }, ticket)
}

test('键盘选择、取消、拒绝重复、交换、替换和清空', async ({ page }) => {
  await setup(page, ['原始.xlsx', '', '原始.xlsx', '新公示.xlsx', '替换.xlsx'])
  await page.keyboard.press('Tab')
  await page.keyboard.press('Tab')
  await page.keyboard.press('Tab')
  await expect(page.getByRole('button', { name: '选择内部原表' })).toBeFocused()
  await page.keyboard.press('Enter')
  const src = page.locator('[data-side="source"]')
  const dst = page.locator('[data-side="published"]')
  await expect(src).toContainText('原始.xlsx')
  await src.getByRole('button', { name: '更换内部原表' }).click()
  await expect(src).toContainText('原始.xlsx')
  const choose = dst.getByRole('button', { name: '选择准备发出的版本' })
  await choose.click()
  await expect(page.getByRole('alert')).toContainText('同一个文件')
  await expect(page.getByRole('button', { name: '下一步' })).toBeDisabled()
  await choose.click()
  await expect(page.getByRole('alert')).toHaveCount(0)
  await page.getByRole('button', { name: '交换两份文件' }).click()
  await expect(src).toContainText('新公示.xlsx')
  await expect(dst).toContainText('原始.xlsx')
  await src.getByRole('button', { name: '更换内部原表' }).click()
  await expect(src).toContainText('替换.xlsx')
  await src.getByRole('button', { name: '清空内部原表' }).click()
  await expect(src.getByRole('button', { name: '选择内部原表' })).toBeFocused()
  await expect(src).not.toContainText('替换.xlsx')
  await expect(dst).toContainText('原始.xlsx')
})

test('双区按物理坐标分配拖入票据，拒绝多选', async ({ page }) => {
  await setup(page, [])
  await drop(page, 'published', '')
  await expect(page.getByRole('alert')).toContainText('一份')
  await drop(page, 'published', 'second')
  await drop(page, 'source', 'first')
  await expect(page.locator('[data-side="source"]')).toContainText('内部.xlsx')
  await expect(page.locator('[data-side="published"]')).toContainText('公示.xlsx')
  await page.screenshot({ path: 'test-results/selected.png', fullPage: true })
})

test('错误只用可控提示，外来文件名按文本显示', async ({ page }) => {
  const name = '<i>合成</i>' + 'a'.repeat(180) + '.xlsx'
  await setup(page, ['!strict_workbook', '!macro_workbook', '!compound_document', '!PRIVATE_PATH', name])
  for (const label of ['Strict', '宏', '加密', '无法读取']) {
    await page.getByRole('button', { name: '选择内部原表' }).click()
    await expect(page.getByRole('alert')).toContainText(label)
    await expect(page.locator('body')).not.toContainText('PRIVATE_PATH')
  }
  await page.getByRole('button', { name: '选择内部原表' }).click()
  await expect(page.getByText(name)).toBeVisible()
  await expect(page.locator('i')).toHaveCount(0)
  expect(await page.evaluate(() => localStorage.length + sessionStorage.length)).toBe(0)
})
