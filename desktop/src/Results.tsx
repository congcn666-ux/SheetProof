import { useEffect, useRef, useState } from 'react'
import { BookOpenCheck, ShieldAlert, ListChecks, ScanSearch } from 'lucide-react'
import { invoke } from '@tauri-apps/api/core'
import { keys, type Inputs } from './useInputs'
import type { Area } from './AreaPanel'
import { IssueDetail } from './IssueDetail'
import { Exports } from './Exports'
import { RecheckStatus, type RecheckNote } from './Recheck'
import { useI18n } from './i18n'
import './results.css'

const privacyZh = { matched: '发现高风险匹配', suspected: '疑似匹配', no_match: '已查部分未发现匹配', unknown: '无法确认' }
const privacyEn = { matched: 'High-risk match found', suspected: 'Suspected match', no_match: 'No match in scanned parts', unknown: 'Unverifiable' }
const statisticsZh = { different: '存在差异', equal: '统计一致', incomplete: '无法完整核对', not_requested: '统计未请求' }
const statisticsEn = { different: 'Differences found', equal: 'Matched', incomplete: 'Incomplete check', not_requested: 'Skipped' }
const coverageZh = {
  checked: '支持范围内已检查', partial: '部分未检查', unsupported: '有不支持的内容',
  read_failed: '有内容读取失败', not_applicable: '不适用',
}
const coverageEn = {
  checked: 'All supported parts scanned', partial: 'Partially unchecked', unsupported: 'Unsupported content present',
  read_failed: 'Read failure in some parts', not_applicable: 'Not applicable',
}
type Section = { total: number, items: {kind: string, name: string, lines: string[], advice: string}[] }
export type Report = {
  message: string, decision: string, execution: 'complete' | 'partial', privacy: keyof typeof privacyZh,
  statistics: keyof typeof statisticsZh, coverage: keyof typeof coverageZh, scope: string, totals: string[],
  matches: Section, differences: Section, gaps: Section, recheck?: RecheckNote | null,
}
type Props = {
  view: Inputs, id: string, execution: Report['execution'], source: Area, published: Area | null,
  fieldCount: number, back: () => void, onReplacePublished?: () => void, replaceBusy?: boolean, replaceError?: string,
}

export function Results({view, id, execution, source, published, fieldCount, back, onReplacePublished, replaceBusy, replaceError}: Props) {
  const { t, locale, isEn } = useI18n()
  const privacy = isEn ? privacyEn : privacyZh
  const statistics = isEn ? statisticsEn : statisticsZh
  const coverage = isEn ? coverageEn : coverageZh
  const range = (area: Area) => isEn ? `Sheet ${area.sheet} ${area.data}` : `第 ${area.sheet} 张表 ${area.data}`

  const [offsets, setOffsets] = useState([0, 0, 0])
  const [shown, setShown] = useState(offsets)
  const [seen, setSeen] = useState(new Set<string>())
  const [data, setData] = useState<Report>()
  const [failed, setFailed] = useState(false)
  const [busy, setBusy] = useState(true)
  const heading = useRef<HTMLHeadingElement>(null)
  const target = useRef(-1)
  useEffect(() => {
    let current = true
    setBusy(true)
    const payload = isEn ? { keys: keys(view), id, offsets, locale } : { keys: keys(view), id, offsets }
    invoke<Report>('result_page', payload).then(report => {
      if (!current) return
      if (report.execution !== execution || !report.message) throw new Error()
      setData(report)
      setShown(offsets)
      setFailed(false)
      setBusy(false)
    }).catch(() => {
      if (current) { setData(undefined); setFailed(true); setBusy(false) }
    })
    return () => { current = false }
  }, [id, view, offsets, execution, locale, isEn])
  useEffect(() => {
    if (!busy) (document.getElementById('section-' + target.current) ?? heading.current)?.focus()
  }, [busy, data])
  const sections = data && [
    [t('隐私残留', 'Privacy Leaks'), ShieldAlert, data.matches, privacy[data.privacy]],
    [t('统计核对', 'Statistics Reconciliation'), ListChecks, data.differences, statistics[data.statistics]],
    [t('未覆盖内容', 'Uncovered Content'), ScanSearch, data.gaps, coverage[data.coverage]],
  ] as const
  function change(index: number, step: number) {
    target.current = index
    setOffsets(offsets.map((offset, i) => i === index ? offset + step : offset))
  }
  return <section className="job">
    {!data && <div className="intro">
      <h1 tabIndex={-1} ref={heading}>{failed ? t('结果暂不可用', 'Results Unavailable') : t('正在读取结果', 'Loading Results')}</h1>
      {failed && <p role="alert">{t(
        '无法读取本次结果，请返回重新核验，暂勿发送文件。',
        'Unable to load verification results. Go back and re-verify before sharing.',
      )}</p>}
    </div>}
    {data && sections && <div className="results" aria-busy={busy}>
      <div className="intro" data-decision={data.decision}>
        <p><bdi>{view.published?.name}</bdi>　·　<span>{execution === 'partial'
          ? t('核验未完整执行', 'Verification incomplete')
          : t('已完成所选核验', 'Verification complete')}</span></p>
        <h1 tabIndex={-1} ref={heading}>{data.message}</h1>
        {(data.decision === 'clear' || data.decision === 'privacy_only') && <p className="boundary-note">
          {t(
            '未发现匹配仅代表所选禁发字段在支持读取的范围内无命中，不代表文件绝对安全；发送前请确认未遗漏其他敏感列，并人工核对未检查内容。',
            'No matches means only that selected restricted fields had zero hits in supported parts — not absolute safety. Confirm no sensitive column was omitted and manually inspect any uncovered content.',
          )}
        </p>}
        {(data.decision === 'fix' || data.decision === 'review') && <p className="boundary-note">
          {data.privacy === 'matched' || data.privacy === 'suspected'
            ? t(
              '建议操作：新建空白工作簿，仅粘贴需要公开的汇总值并另存副本，再点下方「换入新版复查」。仅隐藏工作表或删除可见列不能保证清除内部缓存。',
              'Recommended fix: create a fresh blank workbook, paste values only for approved summary data, save a new copy, then click "Replace & Recheck" below. Hiding sheets or deleting visible columns does not clear internal caches.',
            )
            : t(
              '建议操作：按下方定位核实差异或未检查内容，修改并另存副本后，点击下方「换入新版复查」。',
              'Recommended action: review the flagged differences or uncovered parts below, save an updated copy, then click "Replace & Recheck".',
            )}
        </p>}
        <p><BookOpenCheck aria-hidden size={17}/> {t('本机核验，两个文件均以只读方式打开', 'Verified locally offline — both workbooks opened read-only')}</p>
      </div>
      {data.recheck && <RecheckStatus note={data.recheck}/>}
      <details className="scope-note">
        <summary>{isEn
          ? `Scope: Source ${range(source)} · ${fieldCount} restricted ${fieldCount === 1 ? 'field' : 'fields'}`
          : `核验范围　原表${range(source)} · ${fieldCount} 个禁发字段`}</summary>
        <p>{t(
          '检查发布文件中全部支持的位置，包含统计范围外的内容。',
          'Scans all supported parts of the published workbook, including areas outside the statistics range.',
        )}</p>
        {published && <p>{isEn ? `Published grouped data: ${range(published)}` : `发布表分组数据　${range(published)}`}</p>}
        <p><bdi>{data.scope}</bdi></p>
      </details>
      {sections.map(([label, Icon, section, status], index) =>
        <section className="result-section" key={index} aria-labelledby={'section-' + index}>
          <div className="section-title">
            <h2 id={'section-' + index} tabIndex={-1}><Icon size={20} aria-hidden/>{label}</h2>
            <strong>{status}{section.total > 0 && (isEn ? ` · ${section.total} ${section.total === 1 ? 'item' : 'items'}` : ` · ${section.total} 项`)}</strong>
          </div>
          {index === 0 && section.total > 0 && <p>{t(
            '不同位置可能涉及同一人，不能相加计算人数。',
            'Findings across different locations may refer to the same person; do not sum counts across items.',
          )}</p>}
          {index === 1 && data.totals.length > 0 && <p>{data.totals.join(isEn ? ' · ' : '　')}</p>}
          {index === 1 && data.statistics === 'incomplete' && <p>{t(
            '请核对统计范围和保存值，无法核验的指标不能按零处理。',
            'Review the statistics range and cached values; unverifiable metrics must not be treated as zero.',
          )}</p>}
          {section.items.map((item, n) => {
            const position = shown[index] + n
            const token = index + '-' + position
            return <article key={token}>
            <div><strong>{item.kind}</strong><bdi>{item.name}</bdi></div>
            <div>{item.lines.map((line,i) => <div key={i}>{line}</div>)}<p>{item.advice}</p></div>
            <IssueDetail id={id} view={view} kind={['matches','differences','gaps'][index]}
              index={position} name={isEn ? `${label} #${position+1}` : `${label}第 ${position+1} 项`} seen={seen.has(token)}
              toggle={() => setSeen(previous => {
                const next = new Set(previous)
                if (!next.delete(token)) next.add(token)
                return next
              })}/>
          </article>})}
          {section.total > 10 && <nav aria-label={isEn ? `${label} pagination` : `${label}分页`}>
            <button disabled={busy || offsets[index] === 0} onClick={() => change(index,-10)}>{t('上一页', 'Previous')}</button>
            <span>{shown[index]+1}–{shown[index]+section.items.length} / {section.total}</span>
            <button disabled={busy || offsets[index]+10 >= section.total} onClick={() => change(index,10)}>{t('下一页', 'Next')}</button>
          </nav>}
        </section>)}
    </div>}
    {replaceError && <p className="error" role="alert">{replaceError}</p>}
    <div className="actions">
      <button className="back" onClick={back}>{t('返回统计口径', 'Back to Statistics Rules')}</button>
      {data && onReplacePublished && <button className="back" disabled={replaceBusy} onClick={onReplacePublished}>{t('换入新版复查', 'Replace & Recheck')}</button>}
      {data && <Exports view={view} id={id}/>}
    </div>
  </section>
}
