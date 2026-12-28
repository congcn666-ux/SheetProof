import { useRef, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { keys, type Inputs } from './useInputs'
import { useI18n, type Locale } from './i18n'

type TemplateAreaSummary = { sheet_order: number, sheet_name: string, header_row: number, data: string }
type TemplateFieldSummary = { column: number, letter: string, title: string, semantic: string }
type TemplatePreview = {
  policy_version: number, normalization_version: number,
  source: TemplateAreaSummary, fields: TemplateFieldSummary[],
  statistics_requested: boolean, published?: TemplateAreaSummary | null, json: string,
}
type TemplateShift = {
  role: 'source' | 'published', kind: 'column_moved' | 'sheet_moved' | 'range_changed',
  title?: string | null, from_letter?: string | null, to_letter?: string | null,
  from_range?: string | null, to_range?: string | null,
}
type TemplateConflict = {
  role: 'source' | 'published',
  code: 'sheet_missing' | 'header_missing' | 'header_ambiguous' | 'empty_field' | 'invalid_merge' | 'range_invalid' | 'statistics_invalid',
  title?: string | null,
}
type TemplateLoadResult = {
  status: 'exact' | 'needs_confirmation' | 'conflict',
  token?: string | null,
  preview: TemplatePreview,
  shifts: TemplateShift[],
  conflicts: TemplateConflict[],
}
export type AppliedTemplate = {
  ticket: string, description: string, can_undo: boolean, rebound: boolean,
}
type SavePreview = { save_ticket: string, json: string }

const roleName = (r: 'source' | 'published', locale: Locale) =>
  locale === 'en' ? (r === 'source' ? 'Source' : 'Published') : (r === 'source' ? '原表' : '发布表')

function describeShift(s: TemplateShift, locale: Locale): string {
  const side = roleName(s.role, locale)
  if (locale === 'en') {
    if (s.kind === 'column_moved') {
      return `${side} column "${s.title ?? ''}" moved: ${s.from_letter ?? ''} → ${s.to_letter ?? ''}`
    }
    if (s.kind === 'sheet_moved') {
      return `${side} worksheet "${s.title ?? ''}" moved: ${s.from_range ?? ''} → ${s.to_range ?? ''}`
    }
    return `${side} data range changed: ${s.from_range ?? ''} → ${s.to_range ?? ''}`
  }
  if (s.kind === 'column_moved') {
    return `${side}列「${s.title ?? ''}」已移动：${s.from_letter ?? ''} 列 → ${s.to_letter ?? ''} 列`
  }
  if (s.kind === 'sheet_moved') {
    return `${side}工作表「${s.title ?? ''}」位置变更：${s.from_range ?? ''} → ${s.to_range ?? ''}`
  }
  return `${side}数据范围变更：${s.from_range ?? ''} → ${s.to_range ?? ''}`
}

function describeConflict(c: TemplateConflict, locale: Locale): string {
  const side = roleName(c.role, locale)
  if (locale === 'en') {
    const label = c.title ? ` "${c.title}"` : ''
    switch (c.code) {
      case 'sheet_missing': return `${side} is missing worksheet${label}; cannot apply template.`
      case 'header_missing': return `${side} header row is missing column${label}; select columns manually.`
      case 'header_ambiguous': return `${side} has duplicate headers${label}; automatic rebinding was rejected.`
      case 'empty_field': return `${side} restricted column${label} is empty in the selected range.`
      case 'invalid_merge': return `${side} has merged-cell conflicts; adjust the workbook and retry.`
      case 'statistics_invalid': return 'Statistics rules conflict with the published workbook layout; configure manually.'
      default: return `${side} selection range is invalid; cannot apply template.`
    }
  }
  const label = c.title ? `「${c.title}」` : ''
  switch (c.code) {
    case 'sheet_missing': return `${side}缺少工作表${label}，无法应用模板。`
    case 'header_missing': return `${side}表头行缺少列${label}，请手动选列。`
    case 'header_ambiguous': return `${side}存在多个同名列${label}，为防误绑已拒绝自动重绑。`
    case 'empty_field': return `${side}禁发列${label}在当前选区为空，无法建立对照集。`
    case 'invalid_merge': return `${side}存在合并单元格冲突，请调整后重试。`
    case 'statistics_invalid': return '统计口径与当前发布表结构冲突，请手动配置。'
    default: return `${side}选区范围无效，无法应用模板。`
  }
}

function loadErrorText(cause: unknown, locale: Locale): string {
  if (locale === 'en') {
    switch (cause) {
      case 'version_unsupported': return 'Unsupported template version. Active configuration unchanged.'
      case 'too_large': return 'Template file exceeds the 1 MiB limit. Active configuration unchanged.'
      case 'unreadable': return 'Unable to read the selected template file. Ensure it is a local .json file.'
      case 'busy': return 'A verification job is running; cannot load or undo templates right now.'
      case 'target': return 'Select a local .json rule template file.'
      default: return 'Invalid template or forbidden fields detected (e.g. raw values or file paths). Active configuration unchanged.'
    }
  }
  switch (cause) {
    case 'version_unsupported': return '模板版本不受支持，现有配置未受影响。'
    case 'too_large': return '模板文件超过大小限制（1 MiB），现有配置未受影响。'
    case 'unreadable': return '无法读取所选模板文件，请确认其为本机普通 .json 文件，现有配置未受影响。'
    case 'busy': return '当前有正在运行的核验任务，暂不能载入或撤销模板。'
    case 'target': return '请选择本机 .json 规则模板文件。'
    default: return '模板格式无效或包含禁止保存的字段（如原表值或文件路径），已拒绝载入，现有配置未受影响。'
  }
}

export function TemplateBar({ view, confirmedTicket, canUndo, onApplied, onUndone }: {
  view: Inputs, confirmedTicket?: string, canUndo: boolean,
  onApplied: (applied: AppliedTemplate) => void,
  onUndone: (restoredTicket?: string | null) => void,
}) {
  const { t, locale, isEn } = useI18n()
  const loadDialog = useRef<HTMLDialogElement>(null)
  const saveDialog = useRef<HTMLDialogElement>(null)
  const opener = useRef<HTMLButtonElement | null>(null)
  const [loaded, setLoaded] = useState<TemplateLoadResult>()
  const [confirmedMove, setConfirmedMove] = useState(false)
  const [savePreview, setSavePreview] = useState<SavePreview>()
  const [busy, setBusy] = useState(false)
  const [note, setNote] = useState('')
  const [error, setError] = useState('')

  async function handleLoad(trigger: HTMLButtonElement) {
    if (busy) return
    opener.current = trigger
    setError('')
    setNote('')
    setBusy(true)
    try {
      const res = await invoke<TemplateLoadResult | null>('load_template', { keys: keys(view) })
      if (!res) {
        setNote(t('已取消载入模板', 'Template load cancelled'))
        return
      }
      setLoaded(res)
      setConfirmedMove(false)
      loadDialog.current?.showModal()
    } catch (cause) {
      setError(loadErrorText(cause, locale))
    } finally {
      setBusy(false)
    }
  }

  async function handleApply() {
    if (!loaded?.token || busy) return
    const needsConfirm = loaded.status === 'needs_confirmation'
    if (needsConfirm && !confirmedMove) return
    setBusy(true)
    setError('')
    try {
      const applied = await invoke<AppliedTemplate>('apply_template', {
        keys: keys(view),
        token: loaded.token,
        confirmRebind: needsConfirm,
      })
      loadDialog.current?.close()
      setLoaded(undefined)
      setNote(applied.rebound
        ? t('已确认列移动并应用重绑后的规则模板', 'Column shifts confirmed and rebound template applied')
        : t('已应用规则模板', 'Rule template applied'))
      onApplied(applied)
    } catch (cause) {
      setError(cause === 'confirmation_required'
        ? t('请先勾选确认列移动与范围变化后再应用。', 'Confirm the column shifts and range changes before applying.')
        : t('模板应用失败，现有配置未受影响。', 'Failed to apply template. Active configuration unchanged.'))
    } finally {
      setBusy(false)
    }
  }

  async function handleUndo() {
    if (busy || !canUndo) return
    setBusy(true)
    setError('')
    setNote('')
    try {
      const res = await invoke<{ restored_ticket?: string | null }>('undo_template', { keys: keys(view) })
      setNote(t('已撤销模板并恢复应用前状态', 'Template undone — previous configuration restored'))
      onUndone(res.restored_ticket ?? null)
    } catch {
      setError(t('无法撤销模板，当前状态已变化。', 'Cannot undo template because current state changed.'))
    } finally {
      setBusy(false)
    }
  }

  async function handlePreviewSave(trigger: HTMLButtonElement) {
    if (!confirmedTicket || busy) return
    opener.current = trigger
    setError('')
    setNote('')
    setBusy(true)
    try {
      const res = await invoke<SavePreview>('preview_approved_template', {
        keys: keys(view),
        ticket: confirmedTicket,
      })
      setSavePreview(res)
      saveDialog.current?.showModal()
    } catch {
      setError(t('无法生成模板预览，请先确认口径。', 'Unable to preview template. Confirm rules first.'))
    } finally {
      setBusy(false)
    }
  }

  async function handleSave() {
    if (!confirmedTicket || !savePreview || busy) return
    setBusy(true)
    try {
      const saved = await invoke<boolean>('save_approved_template', {
        keys: keys(view),
        ticket: confirmedTicket,
        saveTicket: savePreview.save_ticket,
      })
      setNote(saved ? t('规则模板已保存', 'Rule template saved') : t('已取消保存模板', 'Template save cancelled'))
    } catch (cause) {
      setError(cause === 'exists'
        ? t('目标文件已存在，请重新预览并更换文件名。', 'Target file already exists. Preview again and pick a new filename.')
        : cause === 'target'
          ? t('请在本地目录新建 .json 文件。', 'Create a new .json file in a local directory.')
          : t('无法保存规则模板，请检查目录权限。', 'Unable to save template. Check folder permissions.'))
    } finally {
      saveDialog.current?.close()
      setSavePreview(undefined)
      setBusy(false)
    }
  }

  return <section className="template-bar" aria-label={t('规则模板管理', 'Rule templates')}>
    <div className="template-actions">
      <button type="button" className="back" disabled={busy}
        onClick={e => void handleLoad(e.currentTarget)}>{t('载入规则模板', 'Load Template')}</button>
      {confirmedTicket && <button type="button" className="back" disabled={busy}
        onClick={e => void handlePreviewSave(e.currentTarget)}>{t('保存为模板', 'Save as Template')}</button>}
      {canUndo && <button type="button" className="back" disabled={busy}
        onClick={() => void handleUndo()}>{t('撤销模板', 'Undo Template')}</button>}
    </div>
    {note && <p role="status" className="template-note">{note}</p>}
    {error && <p role="alert" className="error">{error}</p>}

    <dialog ref={loadDialog} aria-labelledby="tpl-load-title" onClose={() => {
      if (!loadDialog.current?.open) {
        setLoaded(undefined)
        setConfirmedMove(false)
        requestAnimationFrame(() => opener.current?.focus())
      }
    }}>
      <h2 id="tpl-load-title">
        {loaded?.status === 'needs_confirmation' ? t('模板列位置已变化，请确认重绑', 'Columns shifted — confirm rebinding')
          : loaded?.status === 'conflict' ? t('模板与当前工作簿存在冲突', 'Template conflicts with current workbooks')
          : t('规则模板预览', 'Rule Template Preview')}
      </h2>
      {loaded && <>
        <p>{isEn ? (
          <>Source "<bdi>{loaded.preview.source.sheet_name}</bdi>" {loaded.preview.source.data}, restricted fields: {loaded.preview.fields.map(f => `${f.letter}·${f.title}`).join(', ')}.
            {loaded.preview.published
              ? ` Published "${loaded.preview.published.sheet_name}" ${loaded.preview.published.data}.`
              : ' Privacy-only check (statistics skipped).'}</>
        ) : (
          <>原表「<bdi>{loaded.preview.source.sheet_name}</bdi>」范围 {loaded.preview.source.data}，禁发字段：
            {loaded.preview.fields.map(f => `${f.letter}·${f.title}`).join('、')}。
            {loaded.preview.published
              ? ` 统计发布表「${loaded.preview.published.sheet_name}」${loaded.preview.published.data}。`
              : ' 仅核验隐私，跳过统计。'}</>
        )}</p>
        {loaded.shifts.length > 0 && <div className="template-shifts" role="status">
          <strong>{t('检测到列移动或范围变化（必须人工确认后生效）：', 'Column or range shifts detected (explicit confirmation required):')}</strong>
          <ul>{loaded.shifts.map((s, i) => <li key={i}>{describeShift(s, locale)}</li>)}</ul>
          <label className="tick">
            <input type="checkbox" checked={confirmedMove}
              onChange={e => setConfirmedMove(e.target.checked)}/>
            {t('我已核对以上列移动与范围变化，确认按新列重绑', 'I have verified these column and range shifts and approve rebinding')}
          </label>
        </div>}
        {loaded.conflicts.length > 0 && <div className="template-conflicts" role="alert">
          <strong>{t('以下冲突阻止应用此模板（现有配置保持不变）：', 'The following conflicts prevent applying this template (active settings unchanged):')}</strong>
          <ul>{loaded.conflicts.map((c, i) => <li key={i}>{describeConflict(c, locale)}</li>)}</ul>
        </div>}
        <pre tabIndex={0} aria-label={t('模板内容预览', 'Template JSON preview')}>{loaded.preview.json}</pre>
      </>}
      <div className="template-dialog-actions">
        <button type="button" className="back" disabled={busy}
          onClick={() => loadDialog.current?.close()}>{t('关闭', 'Close')}</button>
        {loaded?.status === 'exact' && <button type="button" className="next" disabled={busy}
          onClick={() => void handleApply()}>{t('应用模板', 'Apply Template')}</button>}
        {loaded?.status === 'needs_confirmation' && <button type="button" className="next"
          disabled={busy || !confirmedMove} onClick={() => void handleApply()}>{t('确认列移动并应用', 'Confirm Shifts & Apply')}</button>}
      </div>
    </dialog>

    <dialog ref={saveDialog} aria-labelledby="tpl-save-title" onClose={() => {
      if (!saveDialog.current?.open) {
        setSavePreview(undefined)
        requestAnimationFrame(() => opener.current?.focus())
      }
    }}>
      <h2 id="tpl-save-title">{t('保存规则模板预览', 'Save Rule Template Preview')}</h2>
      <p>{t(
        '规则模板仅保存工作表名、列名与统计口径，不包含任何原表单元格值或本机文件路径。仍建议仅在可信环境留存。',
        'Rule templates store only sheet names, column headers, and statistics rules — never raw cell values or local file paths. Keep templates in trusted environments.',
      )}</p>
      {savePreview && <pre tabIndex={0} aria-label={t('待保存的模板 JSON', 'Template JSON to save')}>{savePreview.json}</pre>}
      <div className="template-dialog-actions">
        <button type="button" className="back" disabled={busy}
          onClick={() => saveDialog.current?.close()}>{t('关闭预览', 'Close Preview')}</button>
        <button type="button" className="next" disabled={busy || !savePreview}
          onClick={() => void handleSave()}>{t('新建保存模板', 'Save New Template')}</button>
      </div>
    </dialog>
  </section>
}
