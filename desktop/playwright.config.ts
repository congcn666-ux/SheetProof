import { defineConfig } from '@playwright/test'

const baseURL = 'http://127.0.0.1:4318'
export default defineConfig({
  testDir: './tests',
  workers: 1,
  use: { baseURL, channel: 'chrome', headless: true, serviceWorkers: 'block', locale: 'zh-CN' },
  webServer: { command: 'npm run preview', url: baseURL, reuseExistingServer: false },
})
