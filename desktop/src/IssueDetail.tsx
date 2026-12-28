import { useEffect, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { ChevronDown, ChevronUp } from 'lucide-react'
import { keys, type Inputs } from './useInputs'
import { useI18n } from './i18n'

type Detail = { locations: string[], consumers: number, evidence: string[], truncated: boolean }
type Props = {
  id: string, view: Inputs, kind: string, index: number, name: string, seen: boolean, toggle: () => void,
}

export function IssueDetail({ id, view, kind, index, name, seen, toggle }: Props) {
  const { t, locale, isEn } = useI18n()
  const [open, setOpen] = useState(false)
  const [offset, setOffset] = useState(0)
  const [data, setData] = useState<Detail>()
  const [failed, setFailed] = useState(false)
  useEffect(() => {
    if (!open) return
    let current = true
    setFailed(false)
    const payload = isEn
      ? { id, keys: keys(view), kind, index, offset, locale }
      : { id, keys: keys(view), kind, index, offset }
    invoke<Detail>('issue_detail', payload).then(result => {
      if (current) setData(result)
    }).catch(() => { if (current) setFailed(true) })
    return () => { current = false }
  }, [open, id, view, kind, index, offset, locale, isEn])
  const action = open ? t('收起位置', 'Hide Locations') : t('查看位置', 'View Locations')
  const Icon = open ? ChevronUp : ChevronDown
  const page = (n: number) => { setData(undefined); setOffset(n) }
  return <div className="issue">
    <button aria-label={action + ' · ' + name} aria-expanded={open}
      onClick={() => { page(0); setOpen(!open) }}>{action}<Icon size={16} aria-hidden/></button>
    {seen && <span>{t('本次已查看', 'Reviewed')}</span>}
    {open && <div className="issue-body">
      {failed ? <p role="alert">{t('无法确认当前位置，请收起后重试。', 'Unable to load locations. Collapse and try again.')}</p>
        : !data ? <p role="status">{t('正在定位…', 'Loading locations…')}</p> : <>
        {data.consumers > 0 && <p>{isEn
          ? `${data.consumers} pivot ${data.consumers === 1 ? 'table shares' : 'tables share'} this cache`
          : `共 ${data.consumers} 个透视表使用同一缓存`}</p>}
        <ul>{data.locations.map((location, i) => <li key={i}><bdi>{location}</bdi></li>)}</ul>
        {data.consumers > 10 && <nav aria-label={t('关联透视表分页', 'Linked pivot tables pagination')}>
          <button disabled={!offset} onClick={() => page(offset-10)}>{t('上一组', 'Previous')}</button>
          <span>{offset+1}–{offset+data.locations.length} / {data.consumers}</span>
          <button disabled={offset+10 >= data.consumers} onClick={() => page(offset+10)}>{t('下一组', 'Next')}</button>
        </nav>}
        {data.truncated && <p>{t('只展示部分位置，请一并核对同类内容。', 'Showing a subset of locations; inspect all related parts as well.')}</p>}
        <details><summary>{t('技术证据', 'Technical Evidence')}</summary>
          <ul>{data.evidence.map((line, i) => <li key={i}><bdi>{line}</bdi></li>)}</ul>
        </details>
        <label><input type="checkbox" checked={seen} onChange={toggle}/>{t(
          '已人工查看（仅本次有效，核验结论与导出内容保持不变）',
          'Mark as reviewed (session only — does not alter findings or exports)',
        )}</label>
      </>}
    </div>}
  </div>
}
