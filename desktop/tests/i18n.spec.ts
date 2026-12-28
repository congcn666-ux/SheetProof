import { expect, test } from '@playwright/test'

test.describe('bilingual UI & system language detection', () => {
  test.use({ locale: 'en-US' })

  test('defaults to English on non-Chinese system locale and switches freely in Settings', async ({ page }) => {
    await page.goto('/')
    await expect(page.locator('html')).toHaveAttribute('lang', 'en')
    await expect(page.getByRole('heading', { name: 'Select Two Workbooks' })).toBeVisible()
    await expect(page.getByRole('button', { name: 'Settings' })).toBeVisible()

    // Open Settings and switch to Simplified Chinese
    await page.getByRole('button', { name: 'Settings' }).click()
    const dialog = page.getByRole('dialog')
    await expect(dialog).toBeVisible()
    await dialog.getByLabel('简体中文').check()

    await expect(page.locator('html')).toHaveAttribute('lang', 'zh-CN')
    await expect(dialog.getByRole('heading', { name: '设置' })).toBeVisible()
    await dialog.getByRole('button', { name: '关闭设置' }).click()
    await expect(page.getByRole('heading', { name: '选择两份工作簿' })).toBeVisible()

    // Persists across reload
    await page.reload()
    await expect(page.locator('html')).toHaveAttribute('lang', 'zh-CN')
    await expect(page.getByRole('heading', { name: '选择两份工作簿' })).toBeVisible()

    // Switch back to Follow System -> returns to English (since browser locale is en-US)
    await page.getByRole('button', { name: '设置' }).click()
    await page.getByRole('dialog').getByLabel(/跟随系统语言/).check()
    await expect(page.locator('html')).toHaveAttribute('lang', 'en')
    await page.getByRole('dialog').getByRole('button', { name: 'Close settings' }).click()
    await expect(page.getByRole('heading', { name: 'Select Two Workbooks' })).toBeVisible()
  })
})

test.describe('Chinese system locale default', () => {
  test.use({ locale: 'zh-CN' })

  test('defaults to Chinese on zh-CN locale and switches to English in Settings', async ({ page }) => {
    await page.goto('/')
    await expect(page.locator('html')).toHaveAttribute('lang', 'zh-CN')
    await expect(page.getByRole('heading', { name: '选择两份工作簿' })).toBeVisible()

    await page.getByRole('button', { name: '设置' }).click()
    const dialog = page.getByRole('dialog')
    await dialog.getByLabel('English').check()
    await expect(page.locator('html')).toHaveAttribute('lang', 'en')
    await dialog.getByRole('button', { name: 'Close settings' }).click()
    await expect(page.getByRole('heading', { name: 'Select Two Workbooks' })).toBeVisible()
  })
})
