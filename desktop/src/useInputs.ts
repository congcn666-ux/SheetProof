import { invoke, isTauri } from '@tauri-apps/api/core'
import { useCallback, useEffect, useRef, useState } from 'react'
import { useI18n, type Locale } from './i18n'

export type Side = 'source' | 'published'
export type FileInfo = { token: string, name: string, sheets: number }
export type Inputs = { revision: string } & Record<Side, FileInfo | null>
export type Change = { action: 'pick' | 'clear', side: Side } |
  { action: 'drop', side: Side, ticket: string } | { action: 'swap' }

export function keys(view: Inputs) {
  return { revision: view.revision, source: view.source?.token ?? null, published: view.published?.token ?? null }
}

const errorsZh = new Map(Object.entries({
  same_file: '两边选中了同一个文件，请分别选择原表和准备发出的版本。',
  same_content: '两份文件内容完全相同，请核对并重新选择。',
  unsupported_extension: '请选择扩展名为 .xlsx 的工作簿。',
  unknown_container: '文件内容不是有效的 Excel 工作簿，请从 Excel 重新另存为 .xlsx。',
  compound_document: '文件可能已加密或采用旧版格式，请使用未加密的 .xlsx 副本。',
  encrypted_entry: '暂不支持加密的工作簿，请使用未加密的副本。',
  macro_workbook: '暂不支持含宏的工作簿，请另存为不含宏的 .xlsx。',
  strict_workbook: '暂不支持 Strict 严格格式，请另存为普通 Excel 工作簿。',
  non_local: '请选择存放在本机的文件。',
  needs_download: '文件尚未下载到本机，请先将文件保存到本地。',
  unsupported_path: '请选择本地文件，请勿使用链接或重定向目录。',
  input_too_large: '单个文件超过 100 MiB，请缩小文件后再试。',
  binding_changed: '文件选择已变化，请确认当前文件后重试。',
  invalid_zip: '工作簿压缩包不完整，请检查文件后重试。',
  timeout: '读取超时，请缩小文件后再试。',
}))

const errorsEn = new Map(Object.entries({
  same_file: 'The same file was selected for both slots. Choose distinct Source and Published workbooks.',
  same_content: 'Both files have identical contents. Verify and select different workbooks.',
  unsupported_extension: 'Select a workbook with the .xlsx file extension.',
  unknown_container: 'This file is not a valid Excel workbook. Re-save it as .xlsx from Excel.',
  compound_document: 'The file may be encrypted or in legacy .xls format. Use an unencrypted .xlsx copy.',
  encrypted_entry: 'Encrypted workbooks are not supported. Use an unencrypted copy.',
  macro_workbook: 'Macro-enabled workbooks are not supported. Save as a macro-free .xlsx file.',
  strict_workbook: 'Strict Open XML format is not supported. Re-save as a standard Excel .xlsx workbook.',
  non_local: 'Select a file stored on this computer.',
  needs_download: 'This cloud file is not downloaded locally yet. Download it to disk first.',
  unsupported_path: 'Select a regular local file (symlinks and redirected folders are not supported).',
  input_too_large: 'File exceeds the 100 MiB limit. Reduce file size and try again.',
  binding_changed: 'Selected files changed. Confirm current selections and retry.',
  invalid_zip: 'Workbook archive is incomplete or corrupted. Check the file and retry.',
  timeout: 'Reading timed out. Reduce file size and try again.',
}))

function errorMessage(code: string, locale: Locale): string {
  const table = locale === 'en' ? errorsEn : errorsZh
  return table.get(code) ?? (locale === 'en'
    ? 'Unable to read workbook. Ensure the file is accessible, unlocked, and valid.'
    : '无法读取工作簿，请确认文件可用、未被占用且格式正确。')
}

export function useInputs() {
  const { locale, t } = useI18n()
  const [view, setView] = useState<Inputs>()
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  const pending = useRef(false)
  useEffect(() => {
    if (!isTauri()) return
    let live = true
    invoke<Inputs>('inputs').then(v => {
      if (live) setView(v)
    }, () => {
      if (live) setError(t('无法连接本机核验程序，请重新打开应用。', 'Cannot reach the local verifier backend. Please restart the app.'))
    })
    return () => { live = false }
  }, [])

  const change = useCallback(async (change: Change) => {
    if (pending.current || !view) return
    pending.current = true
    setBusy(true)
    setError('')
    let failed = false
    try {
      const updated = await invoke<Inputs>('change_inputs', { change, keys: keys(view) })
      setView(updated)
    } catch (cause) {
      failed = true
      setError(errorMessage(String(cause), locale))
      if (cause === 'binding_changed') {
        setView(await invoke<Inputs>('inputs').catch(() => undefined))
      }
    } finally {
      pending.current = false
      setBusy(false)
      if (change.action === 'clear') {
        requestAnimationFrame(() => document.querySelector<HTMLButtonElement>(
          '[data-side="' + change.side + '"] .choose',
        )?.focus())
      } else if (failed) {
        requestAnimationFrame(() => document.querySelector<HTMLButtonElement>(
          change.action === 'swap' ? '.swap' : '[data-side="' + change.side + '"] .choose',
        )?.focus())
      }
    }
  }, [view, locale])

  useEffect(() => {
    function drop(event: Event) {
      if (pending.current || document.querySelector('dialog[open]') || !document.querySelector('.pair')) return
      const { x, y, ticket } = (event as CustomEvent).detail
      const target = document.elementFromPoint(x / devicePixelRatio, y / devicePixelRatio)
      const side = target?.closest<HTMLElement>('[data-side]')?.dataset.side
      if (side !== 'source' && side !== 'published') {
        setError(t('请把文件拖到对应的工作簿区域。', 'Drop the file onto the Source or Published workbook panel.'))
      } else if (!ticket) {
        setError(t('每次只能拖入一份工作簿。', 'Drop only one workbook at a time.'))
      } else {
        void change({ action: 'drop', side, ticket })
      }
    }
    window.addEventListener('sheetproof-drop', drop)
    return () => window.removeEventListener('sheetproof-drop', drop)
  }, [change, t])

  return { view, change, error, busy }
}
