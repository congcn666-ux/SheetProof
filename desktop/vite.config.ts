import { copyFileSync } from 'node:fs'
import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'

export default defineConfig({
  plugins: [
    react(),
    {
      name: 'bundle-font-license',
      writeBundle() {
        copyFileSync('node_modules/@fontsource-variable/noto-sans-sc/LICENSE', 'dist/OFL.txt')
      },
    },
  ],
  build: { assetsInlineLimit: 0, sourcemap: false, target: 'es2022' },
})
