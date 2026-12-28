import { useEffect, useRef, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { CheckCircle2, Table2 } from 'lucide-react'
import { keys, type Inputs, type Side } from './useInputs'
import { useI18n, type Locale } from './i18n'
import './area.css'

type Sheet = { order: number, name: string, state: 'visible' | 'hidden' | 'very_hidden', available: boolean }
type Candidate = { row: number, columns: number, likely: boolean, hidden: boolean, merged: boolean }
export type Column = {
  index: number, letter: string, title: string, duplicate: boolean, hidden: boolean, empty: number | null
}
type Query = { sheet?: number, header?: number, data?: string }
type Preview = {
  sheets: Sheet[], candidates: Candidate[], columns: Column[], suggested: string | null,
  hidden_rows: number, empty_rows: number,
}
export type Area = Required<Query> & { columns: Column[] }

const messagesZh = new Map(Object.entries({
  invalid_sheet: '工作表无法读取，请重新选择。',
  invalid_header: '这一行没有可用的标题，请确认表头行号。',
  invalid_selection: '请填写表头下方的数据范围，如 A5:C80，并包含至少一个有标题的列。',
  invalid_merge: '选区含合并单元格，请调整范围或先整理工作簿。',
  empty_selection: '所选范围内没有数据，请调整行号或列范围。',
  input_changed: '工作簿已发生变化，请返回重新选择文件。',
  binding_changed: '当前文件选择已失效，请返回重新选择文件。',
}))

const messagesEn = new Map(Object.entries({
  invalid_sheet: 'This worksheet cannot be read. Select another worksheet.',
  invalid_header: 'No usable column headers were found on this row. Check the header row number.',
  invalid_selection: 'Enter a data range below the header row (e.g. A5:C80) covering at least one titled column.',
  invalid_merge: 'Selection contains merged cells. Adjust the range or unmerge cells first.',
  empty_selection: 'No data rows found in the selected range. Adjust the row or column bounds.',
  input_changed: 'The workbook changed on disk. Go back and re-select the files.',
  binding_changed: 'File selection is no longer valid. Go back and re-select the files.',
}))

function areaError(code: string, locale: Locale): string {
  const table = locale === 'en' ? messagesEn : messagesZh
  return table.get(code) ?? (locale === 'en'
    ? 'Unable to read selection. Check the workbook and try again.'
    : '无法读取选区，请检查工作簿并重试。')
}

export function AreaPanel({ view, side, onChange }: {
  view: Inputs, side: Side, onChange: (next: Area | null) => void
}) {
  const { locale, t, isEn } = useI18n()
  const visibility = isEn
    ? { visible: '', hidden: ' · Hidden', very_hidden: ' · Very Hidden' }
    : { visible: '', hidden: ' · 隐藏', very_hidden: ' · 深度隐藏' }
  const [sheets, setSheets] = useState<Sheet[]>([])
  const [sheet, setSheet] = useState(0)
  const [candidates, setCandidates] = useState<Candidate[]>([])
  const [row, setRow] = useState('')
  const [data, setData] = useState('')
  const [header, setHeader] = useState<Preview>()
  const [bound, setBound] = useState<Preview>()
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const request = useRef(0)
  const sheetSelect = useRef<HTMLSelectElement>(null)
  const rowInput = useRef<HTMLInputElement>(null)
  const dataInput = useRef<HTMLInputElement>(null)

  async function inspect(query: Query, receive: (preview: Preview) => void, focusOnError?: HTMLInputElement | HTMLSelectElement | null) {
    const id = ++request.current
    setError('')
    setBusy(true)
    try {
      const result = await invoke<Preview>('inspect_area', { keys: keys(view), side, query })
      if (request.current === id) receive(result)
    } catch (cause) {
      if (request.current === id) {
        const code = String(cause)
        setError(areaError(code, locale))
        const target = code === 'invalid_sheet' ? sheetSelect.current
          : code === 'invalid_header' ? rowInput.current
          : (code === 'invalid_selection' || code === 'empty_selection' || code === 'invalid_merge') ? dataInput.current
          : focusOnError
        requestAnimationFrame(() => target?.focus())
      }
    } finally {
      if (request.current === id) setBusy(false)
    }
  }

  function resetBinding() {
    request.current++
    setError('')
    setBusy(false)
    setBound(undefined)
    onChange(null)
  }
  function changeRow(value: string) {
    resetBinding()
    setHeader(undefined)
    setRow(value)
    setData('')
  }
  function changeSheet(order: number) {
    changeRow('')
    setSheet(order)
    setCandidates([])
    if (order) void inspect({ sheet: order }, p => setCandidates(p.candidates))
  }
  const token = view[side]?.token
  useEffect(() => {
    void inspect({}, p => {
      setSheets(p.sheets)
      if (p.sheets.length === 1 && p.sheets[0].available) changeSheet(p.sheets[0].order)
    })
    return () => { request.current++ }
  }, [token, side])

  function readHeader(value: string) {
    changeRow(value)
    if (!/^[1-9]\d{0,6}$/.test(value) || Number(value) > 1048576) {
      setError(t('表头行号需在 1 到 1048576 之间。', 'Header row must be between 1 and 1,048,576.'))
      requestAnimationFrame(() => rowInput.current?.focus())
      return
    }
    void inspect({ sheet, header: Number(value) }, p => {
      setHeader(p)
      setData(p.suggested ?? '')
    }, rowInput.current)
  }

  function confirm() {
    resetBinding()
    const query = { sheet, header: Number(row), data: data.trim().toUpperCase() }
    setData(query.data)
    void inspect(query, p => {
      setBound(p)
      onChange({ ...query, columns: p.columns })
    }, dataInput.current)
  }

  const columns = (bound ?? header)?.columns
  return <div className="area" aria-busy={busy}>
    <section className="scope">
      <h2><Table2 size={20}/><bdi>{view[side]?.name}</bdi></h2>
      <label>{t('工作表', 'Worksheet')}
        <select ref={sheetSelect} value={sheet} onChange={e => changeSheet(Number(e.target.value))}>
          <option value={0}>{t('请选择工作表', 'Select a worksheet')}</option>
          {sheets.map(s => <option key={s.order} value={s.order} disabled={!s.available}>
            {s.order} · {s.name}{visibility[s.state]}{!s.available && t(' · 无法读取', ' · Unreadable')}
          </option>)}
        </select>
      </label>
      <form onSubmit={e => { e.preventDefault(); readHeader(row) }}>
        <label>{t('表头行', 'Header Row')}<input ref={rowInput} inputMode="numeric" placeholder={t('输入行号', 'Row number')} value={row}
          disabled={!sheet} onChange={e => changeRow(e.target.value)}/></label>
        <button disabled={!sheet || !row || busy}>{t('读取表头', 'Read Header')}</button>
      </form>
      {candidates.length > 0 && <div className="candidates" aria-label={t('候选表头', 'Candidate header rows')}>
        {candidates.map(c => <button key={c.row} disabled={busy}
          aria-pressed={!!header && Number(row) === c.row} onClick={() => readHeader(String(c.row))}>
          {t(`第 ${c.row} 行 · ${c.columns} 列`, `Row ${c.row} · ${c.columns} cols`)}
          <span>{c.hidden && t('隐藏 · ', 'Hidden · ')}{c.merged && t('合并 · ', 'Merged · ')}{c.likely ? t('推荐', 'Suggested') : t('需确认', 'Confirm')}</span>
        </button>)}
      </div>}
      <form onSubmit={e => { e.preventDefault(); confirm() }}>
        <label>{t('数据范围', 'Data Range')}<input ref={dataInput} placeholder={t('例如 A5:C80', 'e.g. A5:C80')} disabled={!header}
          value={data} onChange={e => { resetBinding(); setData(e.target.value) }}/></label>
        <button disabled={!header || !data.trim() || busy}>{t('确认范围', 'Confirm Range')}</button>
      </form>
      <p>{t('范围不含表头，包含隐藏行和隐藏列。', 'Exclude the header row; hidden rows and columns inside the range are included.')}</p>
    </section>
    <section className="columns">
      <h2>{t('列预览', 'Column Preview')}</h2>
      {busy && <p role="status">{t('正在读取工作簿…', 'Reading workbook…')}</p>}
      {error && <p className="error" role="alert">{error}</p>}
      {!columns && !error && !busy && <p>{sheet
        ? t('选择候选行或手动输入行号，读取后可按列字母区分同名标题。', 'Pick a candidate row or enter a row number. Duplicate headers can be distinguished by column letter.')
        : t('选择工作表后，可查看候选表头行。', 'Choose a worksheet to inspect candidate header rows.')}</p>}
      {bound && <p className="confirmed" role="status">
        <CheckCircle2 size={17}/>{t(
          `已确认 ${data} · ${bound.hidden_rows} 行隐藏 · ${bound.empty_rows} 行为空`,
          `Confirmed ${data} · ${bound.hidden_rows} hidden rows · ${bound.empty_rows} blank rows`,
        )}
      </p>}
      {columns && <div className="column-list">
        <table aria-label={t('选区列预览', 'Selection column preview')}>
          <thead><tr>
            <th>{t('列', 'Col')}</th>
            <th>{t('标题', 'Header')}</th>
            <th>{t('标记', 'Flags')}</th>
            <th>{t('空值数', 'Blanks')}</th>
          </tr></thead>
          <tbody>{columns.map(c => <tr key={c.index}>
            <td>{c.letter}</td><td><bdi>{c.title}</bdi></td>
            <td>{[c.duplicate && t('同名', 'Duplicate'), c.hidden && t('隐藏列', 'Hidden')].filter(Boolean).join(' · ') || '—'}</td>
            <td>{c.empty ?? '—'}</td>
          </tr>)}</tbody>
        </table>
      </div>}
      {header && !bound && !error && <p>{t('确认数据范围后显示各列空值数。', 'Confirm the data range to compute blank counts per column.')}</p>}
    </section>
  </div>
}
