// Regenerate the Windows icon from our React mark. Run once when the mark changes.
import { readFileSync, writeFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { chromium } from '@playwright/test'
import { renderToStaticMarkup } from 'react-dom/server'
import ts from 'typescript'

const code = ts.transpileModule(readFileSync('src/Artwork.tsx', 'utf8'), {
  compilerOptions: { jsx: ts.JsxEmit.ReactJSX, module: ts.ModuleKind.CommonJS },
}).outputText
const components = {}
new Function('require', 'exports', code)(createRequire(import.meta.url), components)
const svg = renderToStaticMarkup(components.Mark()).replace('<svg ', '<svg xmlns="http://www.w3.org/2000/svg" ')
const browser = await chromium.launch({ channel: 'chrome', headless: true })
try {
  const page = await browser.newPage()
  const sizes = [256, 64, 48, 32, 24, 16]
  const header = Buffer.alloc(6 + sizes.length * 16)
  header.writeUInt16LE(1, 2)
  header.writeUInt16LE(sizes.length, 4)
  const icons = [header]
  let offset = header.length
  for (const [i, size] of sizes.entries()) {
    const image = await page.evaluate(async ({svg, size}) => {
      const source = new Image()
      source.src = 'data:image/svg+xml;charset=UTF-8,' + encodeURIComponent(svg)
      await source.decode()
      const c = document.createElement('canvas')
      c.width = c.height = size
      c.getContext('2d').drawImage(source, size / 36, 0, size * 34 / 36, size)
      return c.toDataURL().split(',')[1]
    }, {svg, size})
    const png = Buffer.from(image, 'base64')
    const entry = 6 + 16 * i
    header[entry] = header[entry+1] = size % 256
    header.writeUInt16LE(1, entry+4)
    header.writeUInt16LE(32, entry+6)
    header.writeUInt32LE(png.length, entry+8)
    header.writeUInt32LE(offset, entry+12)
    offset += png.length
    icons.push(png)
  }
  writeFileSync('src-tauri/icons/icon.ico', Buffer.concat(icons))
} finally {
  await browser.close()
}
