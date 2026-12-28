import { useEffect, useRef, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { ArrowRight } from 'lucide-react'
import { keys, type Inputs } from './useInputs'
import { AreaPanel, type Area } from './AreaPanel'
import { coordinates, type Choice } from './Fields'
import { JobPanel, type useJob } from './Job'
import { Results } from './Results'
import { StaleView, type RecheckBanner, type RecheckPlan } from './Recheck'
import { TemplateBar, type AppliedTemplate } from './TemplateBar'
import { useI18n } from './i18n'
import './statistics.css'

type Unit = 'yuan' | 'fen'
type Rules = {
  source_group: number, published_group: number, group_mode: 'exact' | 'trim_confirmed', exclude_hidden: boolean,
  count?: { mode: 'rows' | { distinct: number }, published: number },
  money?: { source: number, published: number, source_unit: Unit, published_unit: Unit },
  total?: { row: number, mode: 'group_sum' | 'global_distinct' },
}
type Verify = { mode: 'verify', published: ReturnType<typeof coordinates>, rules: Rules }
export type Draft = {
  source: ReturnType<typeof coordinates>, fields: Choice[], statistics: {mode: 'skip'} | Verify
}
type Summary = { ticket: string, description: string, example?: string }

function ColumnSelect({ label, name, area }: { label: string, name: string, area: Area }) {
  const { t } = useI18n()
  return <label>{label}
    <select name={name} aria-label={label} required defaultValue="">
      <option value="">{t('选择列', 'Select column')}</option>
      {area.columns.map(c => <option key={c.index} value={c.index}>
        {c.letter} · {c.title}{c.hidden && t('（隐藏）', ' (Hidden)')}
      </option>)}
    </select>
  </label>
}

function UnitSelect({ side, name }: { side: string, name: string }) {
  const { t, isEn } = useI18n()
  const label = isEn ? `${side} Currency Unit` : `${side}金额单位`
  return <label>{label}
    <select name={name} aria-label={label} required defaultValue="">
      <option value="">{t('选择单位', 'Select unit')}</option>
      <option value="yuan">{t('元', 'CNY (Yuan)')}</option>
      <option value="fen">{t('分', 'Cents (Fen)')}</option>
    </select>
  </label>
}

function Mapping({ source, published }: { source: Area, published: Area }) {
  const { t } = useI18n()
  const [count, setCount] = useState('off')
  const [money, setMoney] = useState(false)
  const [total, setTotal] = useState('off')
  return <section className="mapping">
    <h2>{t('对照两份文件的列', 'Map Columns Across Workbooks')}</h2>
    <div>
      <ColumnSelect label={t('原表分组列', 'Source Group Column')} name="source_group" area={source}/>
      <ColumnSelect label={t('发布表分组列', 'Published Group Column')} name="published_group" area={published}/>
      <label className="tick"><input type="checkbox" name="trim"/>{t('分组时去除首尾空格', 'Trim leading/trailing spaces when grouping')}</label>
      <label className="tick"><input type="checkbox" name="exclude"/>{t('统计排除原表隐藏行', 'Exclude hidden source rows from statistics')}</label>
    </div>
    <div>
      <label>{t('人数口径', 'Headcount Rule')}<select name="count" value={count} aria-label={t('人数口径', 'Headcount Rule')} onChange={e => {
        setCount(e.target.value)
        if (total === 'global_distinct') setTotal('off')
      }}>
        <option value="off">{t('不核对人数', 'Skip count check')}</option>
        <option value="distinct">{t('按主键组内去重', 'Distinct by key per group')}</option>
        <option value="rows">{t('按明细行数', 'Count detail rows')}</option>
      </select></label>
      {count === 'distinct' && <ColumnSelect label={t('原表去重主键', 'Source Distinct Key')} name="key" area={source}/>}
      {count !== 'off' && <ColumnSelect label={t('发布表人数列', 'Published Count Column')} name="count_out" area={published}/>}
    </div>
    <div>
      <label className="tick"><input type="checkbox" name="money" checked={money}
        onChange={e => setMoney(e.target.checked)}/>{t('核对金额', 'Verify monetary amounts')}</label>
      {money && <>
        <ColumnSelect label={t('原表金额列', 'Source Amount Column')} name="amount" area={source}/>
        <UnitSelect name="unit" side={t('原表', 'Source')}/>
        <ColumnSelect label={t('发布表金额列', 'Published Amount Column')} name="amount_out" area={published}/>
        <UnitSelect name="unit_out" side={t('发布表', 'Published')}/>
      </>}
    </div>
    <div>
      <label>{t('总计口径', 'Total Row Rule')}<select name="total" aria-label={t('总计口径', 'Total Row Rule')} value={total} onChange={e => setTotal(e.target.value)}>
        <option value="off">{t('无总计行', 'No total row')}</option>
        <option value="group_sum">{t('各组相加', 'Sum of groups')}</option>
        {count === 'distinct' && <option value="global_distinct">{t('人数全局去重', 'Global distinct headcount')}</option>}
      </select></label>
      {total !== 'off' && <label>{t('发布表总计行', 'Published Total Row')}<input name="total_row" inputMode="numeric" required pattern="[1-9][0-9]{0,6}"/></label>}
      <p>{t('总计行应在表头下方、分组数据范围之外。', 'The total row must be below the header and outside the grouped data range.')}</p>
    </div>
  </section>
}

function mapping(form: HTMLFormElement, area: Area): Verify {
  const values = new FormData(form)
  const number = (name: string) => Number(values.get(name))
  const rules: Rules = {
    source_group: number('source_group'), published_group: number('published_group'),
    group_mode: values.has('trim') ? 'trim_confirmed' : 'exact', exclude_hidden: values.has('exclude'),
  }
  if (values.get('count') !== 'off') rules.count = {
    mode: values.get('count') === 'rows' ? 'rows' : { distinct: number('key') }, published: number('count_out'),
  }
  if (values.has('money')) rules.money = {
    source: number('amount'), published: number('amount_out'),
    source_unit: values.get('unit') as Unit, published_unit: values.get('unit_out') as Unit,
  }
  const total = values.get('total')
  if (total === 'group_sum' || total === 'global_distinct') rules.total = { mode: total, row: number('total_row') }
  return { mode: 'verify', published: coordinates(area), rules }
}

export function Statistics({ view, source, fields, back, task, recheckBanner, onReplacePublished, replaceBusy, replaceError }: {
  view: Inputs, source: Area, fields: Choice[], back: () => void, task: ReturnType<typeof useJob>,
  recheckBanner?: RecheckBanner | null, onReplacePublished?: () => void, replaceBusy?: boolean, replaceError?: string,
}) {
  const { t, locale, isEn } = useI18n()
  const [mode, setMode] = useState<'skip' | 'verify'>()
  const [published, setPublished] = useState<Area | null>(null)
  const [confirmed, setConfirmed] = useState<Summary>()
  const [previousConfirmed, setPreviousConfirmed] = useState<Summary>()
  const [canUndoTemplate, setCanUndoTemplate] = useState(false)
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  const [adjusting, setAdjusting] = useState(false)
  const [recheckBusy, setRecheckBusy] = useState(false)
  const [recheckError, setRecheckError] = useState('')
  const generation = useRef(0)
  useEffect(() => {
    generation.current++
    setConfirmed(undefined)
    setPreviousConfirmed(undefined)
    setCanUndoTemplate(false)
    setPublished(null)
    setError('')
    setBusy(false)
    setRecheckError('')
    setAdjusting(false)
  }, [view.revision])
  function invalidate() {
    generation.current++
    setConfirmed(undefined)
    setPreviousConfirmed(undefined)
    setCanUndoTemplate(false)
    setError('')
    setBusy(false)
  }
  function onTemplateApplied(applied: AppliedTemplate) {
    generation.current++
    setPreviousConfirmed(confirmed)
    setConfirmed({ ticket: applied.ticket, description: applied.description })
    setCanUndoTemplate(applied.can_undo)
    setError('')
    setBusy(false)
  }
  function onTemplateUndone(restoredTicket?: string | null) {
    generation.current++
    setCanUndoTemplate(false)
    if (restoredTicket && previousConfirmed?.ticket === restoredTicket) {
      setConfirmed(previousConfirmed)
    } else {
      setConfirmed(undefined)
    }
    setPreviousConfirmed(undefined)
    setError('')
  }
  async function quickRecheck() {
    if (recheckBusy) return
    setRecheckBusy(true)
    setRecheckError('')
    try {
      const plan = await invoke<RecheckPlan>('prepare_recheck', { keys: keys(view) })
      if (plan.status === 'ready') {
        void task.start(plan.ticket)
      } else if (plan.status === 'need_published_scope') {
        setAdjusting(true)
        setMode('verify')
        setPublished(null)
        setRecheckError(t(
          '新发布文件的统计范围或表头已变化，请重新确认发布表范围和列绑定后再复查。',
          'The new published workbook range or headers changed. Reconfirm the published range and column bindings before rechecking.',
        ))
      } else {
        setRecheckError(t(
          '原表已变化，无法沿用旧规则，请返回重新确认原表与规则。',
          'The source workbook changed, so previous rules cannot be reused. Reconfirm the source workbook and rules.',
        ))
      }
    } catch {
      setRecheckError(t(
        '无法启动复查，请确认两份工作簿可用后重试。',
        'Unable to start recheck. Verify both workbooks are accessible and try again.',
      ))
    } finally {
      setRecheckBusy(false)
    }
  }
  async function prepare(form: HTMLFormElement) {
    if (!mode || (mode === 'verify' && !published) || busy) return
    invalidate()
    setRecheckError('')
    const id = generation.current
    const draft: Draft = {
      source: coordinates(source), fields,
      statistics: mode === 'verify' && published ? mapping(form, published) : { mode: 'skip' },
    }
    if (draft.statistics.mode === 'verify' && !draft.statistics.rules.count && !draft.statistics.rules.money) {
      setError(t(
        '请至少选择人数或金额。只核验隐私时，请选择跳过统计。',
        'Select at least headcount or amount checks. Choose privacy-only mode to skip statistics.',
      ))
      requestAnimationFrame(() => form.querySelector<HTMLElement>('[name="count"]')?.focus())
      return
    }
    setBusy(true)
    try {
      const payload = isEn ? { keys: keys(view), draft, locale } : { keys: keys(view), draft }
      const summary = await invoke<Summary>('review_plan', payload)
      if (generation.current === id) setConfirmed(summary)
    } catch (cause) {
      if (generation.current === id) {
        setError(cause === 'invalid_selection'
          ? t(
            '请检查分组、主键、人数和金额列是否冲突，金额单位是否匹配，总计行是否在分组范围之外。',
            'Check for conflicting group/key/count/amount columns, mismatched units, or a total row inside the grouped range.',
          )
          : t(
            '无法确认口径，请返回检查禁发字段和两份工作簿的选区。',
            'Unable to confirm rules. Check restricted fields and workbook selections.',
          ))
        requestAnimationFrame(() => (
          form.querySelector<HTMLElement>('[name="total_row"]')
          ?? form.querySelector<HTMLElement>('[name="source_group"]')
          ?? form.querySelector<HTMLElement>('button')
        )?.focus())
      }
    } finally {
      if (generation.current === id) setBusy(false)
    }
  }
  const edit = () => { task.reset(); invalidate(); setAdjusting(true) }
  const showStale = !task.job && !!recheckBanner?.stale && !adjusting
  return <>
    {task.job?.state === 'ready'
      ? <Results key={task.job.id} view={view} id={task.job.id} execution={task.job.execution}
          source={source} published={published} fieldCount={fields.length} back={edit}
          onReplacePublished={onReplacePublished} replaceBusy={replaceBusy} replaceError={replaceError}/>
      : task.job
        ? <JobPanel task={task} back={edit}/>
        : showStale && recheckBanner && <StaleView
            banner={recheckBanner}
            currentPublishedName={view.published?.name}
            busy={recheckBusy || !!replaceBusy}
            error={recheckError || replaceError || ''}
            onQuickRecheck={() => void quickRecheck()}
            onAdjustScope={() => {
              setAdjusting(true)
              requestAnimationFrame(() => document.querySelector<HTMLElement>('.statistics h1')?.focus())
            }}
            onReplacePublished={() => onReplacePublished?.()}/>}
    <div className="statistics" hidden={!!task.job || showStale}>
    {recheckBanner?.stale && <div className="recheck-note" data-compatibility="stale" role="status">
      <strong>{t(
        `上一版本结果（${recheckBanner.previous_name}）尚未重跑`,
        `Previous revision (${recheckBanner.previous_name}) has not been re-verified`,
      )}</strong>
      <p>{t(
        '当前调整口径或更换文件后需重新核验，旧结论仅属上一版本。',
        'Run verification again after updating rules or files; old findings apply only to the previous revision.',
      )}</p>
    </div>}
    {recheckError && <p role="alert" className="error">{recheckError}</p>}
    <div className="intro">
      <h1 tabIndex={-1}>{t('确认统计口径', 'Configure Statistics Rules')}</h1>
      <p>{t(
        '发布表范围只用于统计。隐私核验仍会检查范围外支持读取的位置。',
        'The published range applies only to statistics reconciliation. Privacy checks still scan every supported part of the workbook.',
      )}</p>
    </div>
    <TemplateBar view={view} confirmedTicket={confirmed?.ticket} canUndo={canUndoTemplate}
      onApplied={onTemplateApplied} onUndone={onTemplateUndone}/>
    <fieldset className="modes">
      <legend>{t('是否核对统计', 'Statistics Verification Mode')}</legend>
      {(['verify', 'skip'] as const).map(m => <label key={m}>
        <input type="radio" name="mode" checked={mode === m} onChange={() => {
          invalidate()
          setPublished(null)
          setMode(m)
        }}/>{m === 'verify'
          ? t('同时核对统计', 'Verify privacy & statistics')
          : t('仅核验隐私，跳过统计', 'Privacy only (skip statistics)')}
      </label>)}
    </fieldset>
    {mode === 'verify' && <>
      <h2>{t('发布表分组数据范围', 'Published Grouped Data Range')}</h2>
      <p>{t(
        '若有总计行，请从数据范围中去掉该行，稍后单独指定行号。',
        'If a total row exists, exclude it from the grouped range and specify its row number below.',
      )}</p>
      <AreaPanel key={view.published?.token ?? 'none'} view={view} side="published" onChange={area => { invalidate(); setPublished(area) }}/>
    </>}
    <form onChange={invalidate} onSubmit={e => { e.preventDefault(); void prepare(e.currentTarget) }}>
      {published && <Mapping source={source} published={published}/>}
      {error && <p role="alert" className="error">{error}</p>}
      {confirmed && <div role="status" className="plan-summary">
        <p>{confirmed.description}</p>
        {confirmed.example && <p>{confirmed.example}</p>}
        <p>{t('尚未核验发布文件。', 'Published workbook has not been scanned yet.')}</p>
      </div>}
      <div className="actions">
        <button type="button" className="back" onClick={back}>{t('返回禁发字段', 'Back to Fields')}</button>
        <button className="back" disabled={!mode || busy || (mode === 'verify' && !published)}>
          {busy ? t('正在预检…', 'Checking…') : t('确认口径', 'Confirm Rules')}
        </button>
        <button type="button" className="next" disabled={!confirmed?.ticket}
          onClick={() => confirmed && task.start(confirmed.ticket)}>{t('开始核验', 'Start Verification')}<ArrowRight size={18}/></button>
      </div>
    </form>
    </div>
  </>
}
