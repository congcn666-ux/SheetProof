import { useEffect, useRef } from 'react'
import { History, RefreshCw, AlertTriangle } from 'lucide-react'
import type { Report } from './Results'
import { useI18n } from './i18n'

export type Compatibility =
  | { kind: 'comparable' }
  | { kind: 'expanded', added_columns: number[], added_statistics: boolean }
  | { kind: 'incomparable', reason: string }

export type RecheckStatusKind =
  | 'still_present'
  | 'resolved'
  | 'new_issue'
  | 'scope_expanded'
  | 'uncomparable'

export type RecheckItem = {
  domain: 'privacy' | 'statistics',
  status: RecheckStatusKind,
  rule: string,
  label: string,
  detail: string,
}

export type RecheckComparison = {
  compatibility: Compatibility,
  still_present: number,
  resolved: number,
  new_issues: number,
  scope_expanded: number,
  uncomparable: number,
  items: RecheckItem[],
}

export type RecheckNote = {
  previous_name: string,
  compatibility: Compatibility,
  summary: string,
  comparison?: RecheckComparison,
}

const statusLabelsZh: Record<RecheckStatusKind, string> = {
  still_present: '仍存在',
  resolved: '已解决',
  new_issue: '新增',
  scope_expanded: '范围变化',
  uncomparable: '无法比较',
}
const statusLabelsEn: Record<RecheckStatusKind, string> = {
  still_present: 'Still present',
  resolved: 'Resolved',
  new_issue: 'New',
  scope_expanded: 'Scope changed',
  uncomparable: 'Uncomparable',
}

export type RecheckBanner = {
  previous_name: string,
  stale: boolean,
  source_matches: boolean,
  statistics_requested: boolean,
  can_quick_recheck: boolean,
  previous_results: Report | null,
}

export type RecheckPlan =
  | { status: 'ready', ticket: string, statistics_requested: boolean }
  | { status: 'need_published_scope' }
  | { status: 'need_configure', reason: string }

export function RecheckStatus({ note }: { note: RecheckNote }) {
  const { t, isEn } = useI18n()
  const statusLabels = isEn ? statusLabelsEn : statusLabelsZh
  const kind = note.compatibility.kind
  const heading = kind === 'incomparable'
    ? t('无法与上一版本比较', 'Not comparable with previous revision')
    : kind === 'expanded'
      ? t('复查范围已扩大', 'Recheck scope expanded')
      : t('复查基线一致', 'Recheck baseline matched')
  const c = note.comparison
  return <div className="recheck-note" data-compatibility={kind} role="status">
    <strong>
      {kind === 'incomparable' ? <AlertTriangle size={17} aria-hidden/> : <History size={17} aria-hidden/>}
      {heading} · {t('对照上一版本', 'vs. previous')} <bdi>{note.previous_name}</bdi>
    </strong>
    <p>{note.summary}</p>
    {c && <div className="recheck-counts" aria-label={t('复查分类统计', 'Recheck category counts')}>
      <span>{t(`仍存在 ${c.still_present}`, `Still present ${c.still_present}`)}</span>
      <span>{t(`已解决 ${c.resolved}`, `Resolved ${c.resolved}`)}</span>
      <span>{t(`新增 ${c.new_issues}`, `New ${c.new_issues}`)}</span>
      <span>{t(`范围变化 ${c.scope_expanded}`, `Scope changed ${c.scope_expanded}`)}</span>
      <span>{t(`无法比较 ${c.uncomparable}`, `Uncomparable ${c.uncomparable}`)}</span>
    </div>}
    {c && c.items.length > 0 && <ul className="recheck-list">
      {c.items.map((item, idx) => <li key={idx} data-status={item.status}>
        <span className="recheck-badge">{statusLabels[item.status]}</span>
        <span className="recheck-rule">{item.rule}</span>
        <bdi>{item.label}</bdi>
        <p>{item.detail}</p>
      </li>)}
    </ul>}
  </div>
}

export function StaleView({
  banner,
  currentPublishedName,
  busy,
  error,
  onQuickRecheck,
  onAdjustScope,
  onReplacePublished,
}: {
  banner: RecheckBanner,
  currentPublishedName?: string,
  busy: boolean,
  error: string,
  onQuickRecheck: () => void,
  onAdjustScope: () => void,
  onReplacePublished: () => void,
}) {
  const { t, isEn } = useI18n()
  const prev = banner.previous_results
  const heading = useRef<HTMLHeadingElement>(null)
  useEffect(() => { heading.current?.focus() }, [banner.previous_name, currentPublishedName])
  return <section className="job stale-view">
    <div className="stale-banner" role="status">
      <p className="stale-tag"><History size={17} aria-hidden/>{t('上一版本结果（尚未核验新文件）', 'Previous revision results (new file not yet scanned)')}</p>
      <h1 tabIndex={-1} ref={heading}>{t('已换入新文件，旧结论已标为上一版本', 'New file loaded — prior results marked outdated')}</h1>
      <p>
        {isEn ? (
          <>
            Shown below is the summary from previous revision <bdi>{banner.previous_name}</bdi>.
            {currentPublishedName
              ? <> The newly loaded file <bdi>{currentPublishedName}</bdi> has not been scanned yet; old conclusions do not apply.</>
              : ' No new published file is currently selected.'}
          </>
        ) : (
          <>
            以下展示的是上一版本 <bdi>{banner.previous_name}</bdi> 的核验摘要。
            {currentPublishedName
              ? <> 当前准备复查的新文件为 <bdi>{currentPublishedName}</bdi>，尚未重新扫描，不可将旧结论用于新文件。</>
              : ' 尚未选定用于复查的新发布文件。'}
          </>
        )}
      </p>
      {!banner.source_matches && <p role="alert">{t(
        '原表已发生变化，与上一版本结果不可比，请返回重新确认原表范围和规则。',
        'Source workbook changed and is not comparable with the previous run. Reconfirm source range and rules.',
      )}</p>}
      {error && <p role="alert">{error}</p>}
      <div className="actions">
        <button className="back" disabled={busy} onClick={onReplacePublished}>{t('更换发布文件', 'Replace Published File')}</button>
        <button className="back" disabled={busy} onClick={onAdjustScope}>{t('调整统计口径', 'Adjust Rules')}</button>
        {banner.can_quick_recheck && <button className="next" disabled={busy} onClick={onQuickRecheck}>
          <RefreshCw size={17} aria-hidden/>{busy ? t('正在核对绑定…', 'Checking bindings…') : t('按原规则复查新版', 'Recheck with Same Rules')}
        </button>}
      </div>
    </div>
    {prev && <div className="results stale-results" aria-label={t('上一版本核验结果', 'Previous revision results')}>
      <div className="intro" data-decision={prev.decision}>
        <p><bdi>{banner.previous_name}</bdi>　·　<span>{t('上一版本 · 仅供对照，不能作为新版结论或导出', 'Previous revision · comparison only, cannot be exported for new file')}</span></p>
        <h2>{prev.message}</h2>
      </div>
      <div className="result-section">
        <p>{isEn
          ? `Privacy leaks: ${prev.matches.total} · Statistics differences: ${prev.differences.total} · Uncovered: ${prev.gaps.total}`
          : `隐私残留：${prev.matches.total} 项　·　统计差异：${prev.differences.total} 项　·　未覆盖内容：${prev.gaps.total} 项`}</p>
        <p><bdi>{prev.scope}</bdi></p>
      </div>
    </div>}
  </section>
}
