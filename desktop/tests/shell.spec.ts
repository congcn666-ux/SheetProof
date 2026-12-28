import { test, expect } from '@playwright/test'

test('空白任务只加载本地资源，帮助可用键盘关闭', async ({ page, baseURL }) => {
  const external: string[] = []
  await page.route('**/*', route => {
    const url = new URL(route.request().url())
    if (url.origin === baseURL) return route.continue()
    external.push(url.protocol)
    return route.abort()
  })
  await page.goto('/')
  await expect(page.getByRole('heading', { name: '选择两份工作簿' })).toBeVisible()
  await expect(page.getByText('尚未核验')).toBeVisible()
  await expect(page.getByRole('button', { name: '下一步' })).toBeDisabled()
  await page.evaluate(() => document.fonts.ready)
  expect(await page.evaluate(() => [...document.fonts].some(f =>
    f.family.includes('Noto Sans SC') && f.status === 'loaded'))).toBe(true)
  await page.context().setOffline(true)
  await page.keyboard.press('Tab')
  const help = page.getByRole('button', { name: '使用说明' })
  await expect(help).toBeFocused()
  await page.keyboard.press('Enter')
  await expect(page.getByRole('dialog')).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(help).toBeFocused()
  expect(external).toEqual([])
  expect(await page.evaluate(() => localStorage.length + sessionStorage.length)).toBe(0)
})

test('两种文件角色在窄窗口与常规窗口均可辨认', async ({ page }) => {
  for (const width of [1120, 800, 400]) {
    await page.setViewportSize({ width, height: 760 })
    await page.goto('/')
    await page.evaluate(() => document.fonts.ready)
    for (const name of ['内部原表', '准备发出的版本']) {
      await expect(page.getByRole('heading', { name })).toBeVisible()
    }
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(width)
    await page.screenshot({path: 'test-results/shell-' + width + '.png', fullPage: true})
  }
})
