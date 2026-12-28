import { useRef, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { keys, type Inputs } from './useInputs'
import { useI18n } from './i18n'

type Kind = 'policy' | 'summary'
type Preview = { ticket: string, json: string }

export function Exports({ view, id }: {view: Inputs, id: string}) {
  const { t, isEn } = useI18n()
  const dialog = useRef<HTMLDialogElement>(null)
  const opener = useRef<HTMLButtonElement | null>(null)
  const [kind, setKind] = useState<Kind>('summary')
  const [preview, setPreview] = useState<Preview>()
  const [busy, setBusy] = useState(false)
  const [note, setNote] = useState('')
  const [error, setError] = useState('')
  const title = kind === 'summary' ? t('摘要', 'Summary') : t('规则', 'Policy')

  async function open(next: Kind) {
    setError('')
    setNote('')
    setKind(next)
    setBusy(true)
    try {
      const result = await invoke<Preview>('preview_export', {keys: keys(view), id, kind: next})
      setPreview(result)
      dialog.current?.showModal()
    } catch {
      setError(t('无法生成预览，请重新核验。', 'Unable to build preview. Please re-verify.'))
    } finally { setBusy(false) }
  }

  async function save() {
    if (!preview || busy) return
    setBusy(true)
    try {
      const saved = await invoke<boolean>('save_export', { keys: keys(view), id, ticket: preview.ticket })
      setNote(saved ? (isEn ? `${title} saved` : title + '已保存') : t('已取消保存', 'Save cancelled'))
    } catch (cause) {
      setError(cause === 'exists'
        ? t('文件重名，请预览后换一个新文件名。', 'File already exists. Preview again and choose a new filename.')
        : cause === 'target'
          ? t('请在本地目录新建 .json 文件。', 'Create a new .json file in a local directory.')
          : t('无法保存，请重新预览并检查目录权限。', 'Unable to save. Preview again and check folder permissions.'))
    } finally {
      dialog.current?.close()
      setPreview(undefined)
      setBusy(false)
    }
  }
  return <div className="exports">
    {error && <span role="alert">{error}</span>}
    {note && <span role="status">{note}</span>}
    <button className="back" disabled={busy} onClick={e => { opener.current = e.currentTarget; void open('policy') }}>{t('预览规则', 'Preview Policy')}</button>
    <button className="next" disabled={busy} onClick={e => { opener.current = e.currentTarget; void open('summary') }}>{t('预览摘要', 'Preview Summary')}</button>
    <dialog ref={dialog} aria-labelledby="preview-title" onClose={() => {
      if (!dialog.current?.open) {
        setPreview(undefined)
        requestAnimationFrame(() => opener.current?.focus())
      }
    }}
      onCancel={event => { if (busy) event.preventDefault() }}>
      <h2 id="preview-title">{isEn ? `${title} Preview` : `${title}预览`}</h2>
      <p>{kind === 'summary'
        ? t(
          '摘要省略原值、文件路径、表名、列名和组名。仍含计数与部分位置，转发前请确认是否适合接收方。',
          'Summary omits raw cell values, file paths, sheet names, column headers, and group names. Counts and structural refs remain — review before sharing.',
        )
        : t(
          '规则可能含工作表名、列名和统计口径，仅供可信环境复用。请勿随公示文件发送。',
          'Policy files may include sheet names, column headers, and statistics rules for reuse in trusted environments only. Do not share alongside public files.',
        )}</p>
      {preview && <pre tabIndex={0} aria-label={t('待保存的 JSON', 'JSON to be saved')}>{preview.json}</pre>}
      <div className="actions">
        <button className="back" disabled={busy} onClick={() => dialog.current?.close()}>{t('关闭预览', 'Close Preview')}</button>
        <button className="next" disabled={busy || !preview} onClick={save}>{isEn ? `Save ${title}` : `保存${title}`}</button>
      </div>
    </dialog>
  </div>
}
