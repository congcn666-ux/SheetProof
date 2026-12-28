import { useEffect, useRef, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { ArrowRight, Eye, X } from 'lucide-react'
import type { Area, Column } from './AreaPanel'
import { keys, type Inputs } from './useInputs'
import { useI18n } from './i18n'
import './fields.css'

const semanticsZh = { text: '文本', name: '姓名', identifier: '标识符', phone: '电话', email: '邮箱' }
const semanticsEn = { text: 'Text', name: 'Name', identifier: 'Identifier', phone: 'Phone', email: 'Email' }
type Semantic = keyof typeof semanticsZh
export type Choice = { column: number, semantic: Semantic }
type Quality = {
  column: number, blank: number, distinct: number, duplicates: number, precision_risk: number,
  placeholders: number, unreadable: number, cached: number
}
function recommend(title: string): Semantic | undefined {
  const name = title.normalize('NFKC').replace(/\s/g, '').toLowerCase()
  if (/姓名|联系人姓名|^(name|fullname|studentname|学生名)$/.test(name)) return 'name'
  if (/手机|电话|联系方式|^(phone|mobile|tel)$/.test(name)) return 'phone'
  if (/邮箱|邮件地址|e-?mail/.test(name)) return 'email'
  if (/学号|工号|编号|证件号|身份证|银行卡|账号|^(id|studentid|nationalid|ssn|accountno)$/.test(name)) return 'identifier'
  if (/住址|家庭地址|通信地址|address/.test(name)) return 'text'
}

export function coordinates({ sheet, header, data }: Area) {
  return { sheet, header, data }
}

function Examples({ view, area, column, dismiss }: {
  view: Inputs, area: Area, column: Column, dismiss: () => void
}) {
  const { t } = useI18n()
  const dialog = useRef<HTMLDialogElement>(null)
  const list = useRef<HTMLDivElement>(null)
  useEffect(() => {
    const modal = dialog.current!
    const content = list.current!
    let live = true
    function close() {
      live = false
      content.replaceChildren()
      modal.close()
      dismiss()
    }
    modal.showModal()
    const timer = window.setTimeout(close, 15000)
    window.addEventListener('blur', close)
    document.addEventListener('visibilitychange', close)
    // 原值只作为当前弹窗的文本节点，绝不进入 React 状态、规则或持久化存储。
    invoke<string[]>('field_examples', { keys: keys(view), area: coordinates(area), column: column.index })
      .then(values => {
        if (!live || !modal.open) return
        content.textContent = values.join('\n') || t('没有可显示的常量样例。', 'No constant sample values available.')
      }, () => {
        if (live && modal.open) content.textContent = t('暂时无法读取样例，请重新确认范围。', 'Unable to read samples right now. Reconfirm the source range.')
      })
    return () => {
      live = false
      clearTimeout(timer)
      window.removeEventListener('blur', close)
      document.removeEventListener('visibilitychange', close)
      content.replaceChildren()
      modal.close()
    }
  }, [])
  return <dialog className="examples" aria-labelledby="sample-title" ref={dialog} onCancel={dismiss}>
    <div className="dialog-title">
      <h2 id="sample-title">{t(`${column.letter} 列样例`, `Column ${column.letter} Samples`)}</h2>
      <button aria-label={t('关闭样例', 'Close samples')} onClick={dismiss}><X size={20}/></button>
    </div>
    <p>{t(
      '仅展示前 3 个非空常量，长值会截断。15 秒后或切换窗口时自动关闭。',
      'Shows up to 3 non-empty constant values (long values truncated). Auto-closes after 15s or when switching windows.',
    )}</p>
    <div className="sample-values" aria-live="polite" ref={list}>{t('正在读取…', 'Loading…')}</div>
  </dialog>
}

export function Fields({ view, area, back, next }: {
  view: Inputs, area: Area, back: () => void, next?: (fields: Choice[]) => void
}) {
  const { t, isEn } = useI18n()
  const semantics = isEn ? semanticsEn : semanticsZh
  const [fields, setFields] = useState<Choice[]>([])
  const [sample, setSample] = useState<Column>()
  const opener = useRef<HTMLButtonElement | null>(null)
  function dismiss() {
    setSample(undefined)
    requestAnimationFrame(() => opener.current?.focus())
  }
  const [review, setReview] = useState<Quality[]>()
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const request = useRef(0)
  function change(column: number, semantic?: Semantic) {
    request.current++
    setReview(undefined)
    setError('')
    setBusy(false)
    const updated = fields.filter(f => f.column !== column)
    if (semantic) updated.push({ column, semantic })
    setFields(updated.sort((a,b) => a.column - b.column))
  }
  async function check() {
    const id = ++request.current
    setBusy(true)
    setError('')
    try {
      const result = await invoke<Quality[]>('review_fields', {
        keys: keys(view), area: coordinates(area), fields,
      })
      if (id !== request.current) return
      if (result.length !== fields.length || result.some((q,i) => q.column !== fields[i].column)) {
        setError(t('字段与预检结果不一致，请重新选择。', 'Field quality results do not match selection. Please re-select.'))
        return
      }
      setReview(result)
      const empty = result.find(q => !q.distinct)
      if (empty) {
        requestAnimationFrame(() => document.querySelector<HTMLInputElement>(
          '.field input[data-column="' + empty.column + '"]',
        )?.focus())
      }
    } catch {
      if (id === request.current) setError(t('无法完成预检，请重新确认文件和选区。', 'Field quality check failed. Reconfirm the files and source range.'))
    } finally {
      if (id === request.current) setBusy(false)
    }
  }
  const blocked = review?.some(q => !q.distinct)
  return <>
    <div className="intro">
      <h1 tabIndex={-1}>{t('选择禁发字段', 'Select Restricted Fields')}</h1>
      <p>{t(
        '勾选不应出现在发布文件中的列。推荐仅依据列名，你可以更改类型或不选。',
        'Check every column that must never leak into the published file. Suggestions are based on headers only — adjust semantics freely.',
      )}</p>
    </div>
    <section className="field-panel">
      <div className="field-heading">
        <h2>{t(`原表 · ${area.data}`, `Source · ${area.data}`)}</h2>
        <span>{t(`已选 ${fields.length} / ${area.columns.length} 列`, `Selected ${fields.length} / ${area.columns.length} cols`)}</span>
      </div>
      {area.columns.map(c => {
        const choice = fields.find(f => f.column === c.index)
        const quality = review?.find(q => q.column === c.index)
        const suggestion = recommend(c.title)
        const label = isEn ? `Column ${c.letter} ${c.title}` : `${c.letter} 列 ${c.title}`
        return <div key={c.index} className={'field' + (choice ? ' chosen' : '')}>
          <label>
            <input type="checkbox" data-column={c.index} checked={!!choice} aria-label={label}
              onChange={e => change(c.index, e.target.checked ? suggestion ?? 'text' : undefined)}/>
            <span className="letter">{c.letter}</span><bdi>{c.title}</bdi>
            {suggestion && <small>{t('推荐', 'Suggested')}</small>}{c.hidden && <small>{t('隐藏列', 'Hidden')}</small>}
          </label>
          <select aria-label={isEn ? `Type for ${label}` : label + '的类型'} value={choice?.semantic ?? suggestion ?? 'text'}
            disabled={!choice} onChange={e => change(c.index, e.target.value as Semantic)}>
            {Object.entries(semantics).map(([key,name]) => <option key={key} value={key}>{name}</option>)}
          </select>
          <span>{t(`空值 ${quality?.blank ?? c.empty}`, `Blanks: ${quality?.blank ?? c.empty}`)}</span>
          <button disabled={!choice} aria-label={isEn ? `Preview samples for ${label}` : '查看' + label + '的样例'} onClick={event => {
            opener.current = event.currentTarget
            setSample(c)
          }}>
            <Eye size={16}/>{t('查看样例', 'Samples')}
          </button>
          {quality && <p className="quality">
            {isEn ? (
              <>
                Distinct {quality.distinct} · Duplicates {quality.duplicates} · Placeholders {quality.placeholders}
                {' · '}<span className={quality.precision_risk ? 'risk' : ''}>Precision risk {quality.precision_risk}</span>
                {' · '}Unreadable {quality.unreadable} · Formula cache {quality.cached}
                {quality.precision_risk > 0 && <strong>Long numeric IDs may have lost precision in Excel; verify against source records.</strong>}
                {!quality.distinct && <strong>No comparable values found in this column.</strong>}
              </>
            ) : (
              <>
                不同值 {quality.distinct} · 重复 {quality.duplicates} · 疑似占位 {quality.placeholders}
                {' · '}<span className={quality.precision_risk ? 'risk' : ''}>精度风险 {quality.precision_risk}</span>
                {' · '}无法读取 {quality.unreadable} · 公式缓存 {quality.cached}
                {quality.precision_risk > 0 && <strong>长数字可能已丢失精度，请对照原始记录。</strong>}
                {!quality.distinct && <strong>此列没有可比对的值。</strong>}
              </>
            )}
          </p>}
        </div>
      })}
      <div className="field-summary">
        <p role="status">{busy ? t('正在检查字段质量…', 'Checking field quality…')
          : review ? t(`已检查 ${review.length} 个字段`, `Checked ${review.length} ${review.length === 1 ? 'field' : 'fields'}`)
          : t('查看样例会短暂显示原值，请留意周围环境。', 'Sample preview briefly displays raw values on screen — mind your surroundings.')}</p>
        <button className="back" disabled={!fields.length || busy} onClick={check}>{t('检查字段质量', 'Check Field Quality')}</button>
      </div>
    </section>
    {blocked && <p role="alert" className="error">{t(
      '所选列中有空列或无可用值，请取消勾选该列或返回调整原表范围。',
      'At least one selected column has no usable values. Uncheck it or adjust the source range.',
    )}</p>}
    {error && <p role="alert" className="error">{error}</p>}
    <div className="actions">
      <button className="back" onClick={back}>{t('返回原表范围', 'Back to Source Range')}</button>
      <button className="next" disabled={!next || !review || blocked || busy || !!error}
        onClick={() => next?.(fields)}>{t('统计口径', 'Statistics Rules')}<ArrowRight size={18}/></button>
    </div>
    {sample && <Examples column={sample} view={view} area={area} dismiss={dismiss}/>}
  </>
}
