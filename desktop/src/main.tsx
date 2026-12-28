import { StrictMode, useEffect, useRef, useState } from 'react'
import { createRoot } from 'react-dom/client'
import { invoke } from '@tauri-apps/api/core'
import { ArrowLeftRight, ArrowRight, CircleHelp, FilePlus2, LockKeyhole, Settings, ShieldCheck, X } from 'lucide-react'
import '@fontsource-variable/noto-sans-sc'
import { Mark, Workbook } from './Artwork'
import { keys, useInputs, type Side } from './useInputs'
import './style.css'
import { AreaPanel, type Area } from './AreaPanel'
import { Fields, type Choice } from './Fields'
import { Statistics } from './Statistics'
import { useJob } from './Job'
import type { RecheckBanner } from './Recheck'
import { I18nProvider, useI18n, type LanguagePref } from './i18n'

function Header() {
  const { t, pref, systemLocale, setPref } = useI18n()
  const help = useRef<HTMLDialogElement>(null)
  const helpTrigger = useRef<HTMLButtonElement>(null)
  const settings = useRef<HTMLDialogElement>(null)
  const settingsTrigger = useRef<HTMLButtonElement>(null)
  const [settingsOpen, setSettingsOpen] = useState(false)
  const options: { value: LanguagePref, label: string }[] = [
    {
      value: 'auto',
      label: t(
        `跟随系统语言（当前检测：${systemLocale === 'zh' ? '中文' : 'English'}）`,
        `Follow system language (detected: ${systemLocale === 'zh' ? '中文' : 'English'})`,
      ),
    },
    { value: 'en', label: 'English' },
    { value: 'zh', label: '简体中文' },
  ]
  return <>
    <header>
      <div className="brand"><Mark/>SheetProof</div>
      <div className="local"><LockKeyhole size={16}/>{t('本机只读', 'Offline Read-Only')}</div>
      <div className="header-tools">
        <button ref={helpTrigger} className="help" onClick={() => help.current?.showModal()}>
          <CircleHelp size={17}/>{t('使用说明', 'Guide')}
        </button>
        <button ref={settingsTrigger} className="settings-btn" onClick={() => {
          setSettingsOpen(true)
          settings.current?.showModal()
        }}>
          <Settings size={17}/>{t('设置', 'Settings')}
        </button>
      </div>
    </header>
    <dialog ref={settings} aria-labelledby="settings-title" onClose={() => {
      setSettingsOpen(false)
      requestAnimationFrame(() => settingsTrigger.current?.focus())
    }}>
      {settingsOpen && <>
        <div className="dialog-title">
          <h2 id="settings-title">{t('设置', 'Settings')}</h2>
          <button aria-label={t('关闭设置', 'Close settings')} onClick={() => settings.current?.close()}><X size={20}/></button>
        </div>
        <fieldset className="settings-group">
          <legend>{t('界面语言 / Language', 'Interface Language / 界面语言')}</legend>
          <div className="lang-options" role="radiogroup" aria-label={t('界面语言', 'Interface language')}>
            {options.map(opt => (
              <label key={opt.value} className={'lang-option' + (pref === opt.value ? ' active' : '')}>
                <input
                  type="radio"
                  name="sheetproof-lang"
                  value={opt.value}
                  checked={pref === opt.value}
                  onChange={() => setPref(opt.value)}
                />
                <span>{opt.label}</span>
              </label>
            ))}
          </div>
        </fieldset>
        <p className="settings-meta">
          {t(
            '所有核验均在本机离线以只读方式执行，语言偏好仅保存在本地窗口中，绝不上传任何数据。',
            'All verification runs locally offline in read-only mode. Language preference is stored locally only with zero network traffic.',
          )}
        </p>
      </>}
    </dialog>
    <dialog ref={help} aria-labelledby="guide-title" onClose={() => requestAnimationFrame(() => helpTrigger.current?.focus())}>
      <div className="dialog-title">
        <h2 id="guide-title">{t('核验前，请准备两个版本', 'Prepare Two Workbooks Before Verification')}</h2>
        <button aria-label={t('关闭', 'Close')} onClick={() => help.current?.close()}><X size={20}/></button>
      </div>
      <p>{t(
        '把完整明细作为内部原表，另存准备发出的副本。两份文件都应是本机未加密的 .xlsx 文件。',
        'Use the complete internal table as the Source Workbook and the redacted copy you intend to share as the Published Workbook. Both must be local, unencrypted .xlsx files.',
      )}</p>
      <p>{t(
        '选出不能公开的字段后，核验会覆盖发布文件中支持读取的位置，包括隐藏表和透视缓存。统计核对只使用你指定的范围。',
        'After selecting restricted columns, SheetProof scans every supported location in the published workbook, including hidden sheets and pivot caches. Statistics reconciliation checks only your selected range.',
      )}</p>
      <p>{t(
        '图片、嵌入对象等内容需要人工复核。即使没有发现匹配，也请在发送前检查未覆盖项。',
        'Images, embedded objects, and other unsupported parts require manual review. Always inspect uncovered items before publishing even when no matches are found.',
      )}</p>
    </dialog>
  </>
}

function FileArea({ side, inputs }: { side: Side, inputs: ReturnType<typeof useInputs> }) {
  const { t } = useI18n()
  const source = side === 'source'
  const { view, change, busy } = inputs
  const file = view?.[side]
  const title = source ? t('内部原表', 'Source Workbook') : t('准备发出的版本', 'Published Workbook')
  return <section data-side={side} className={'file-area ' + side + (file ? ' selected' : '')}>
    <Workbook source={source}/>
    <h2>{title}</h2>
    {file ? <p className="filename"><bdi title={file.name}>{file.name}</bdi>{t(`${file.sheets} 张工作表`, `${file.sheets} ${file.sheets === 1 ? 'worksheet' : 'worksheets'}`)}</p>
      : <p>{source
        ? t('保留完整字段和原始明细', 'Complete internal records with all original columns')
        : t('已整理或脱敏的公示文件', 'Redacted or summarized copy intended for sharing')}</p>}
    <div className="file-controls">
      <button className="choose" disabled={!view} aria-disabled={busy}
        onClick={() => change({ action: 'pick', side })}
        aria-label={t((file ? '更换' : '选择') + title, `${file ? 'Replace' : 'Select'} ${title}`)}>
        <FilePlus2 size={17}/>{file ? t('更换文件', 'Replace File') : t('选择文件', 'Select File')}
      </button>
      {file ? <button className="clear" aria-label={t('清空' + title, `Clear ${title}`)} aria-disabled={busy}
        onClick={() => change({ action: 'clear', side })}>{t('清空', 'Clear')}</button>
        : <span>{t('或拖入 .xlsx', 'or drop .xlsx')}</span>}
    </div>
  </section>
}

function App() {
  const { t, isEn } = useI18n()
  const steps = isEn
    ? ['Select Files', 'Scan Scope', 'Statistics Rules', 'Review Results']
    : ['选择文件', '核验范围', '统计口径', '查看结果']
  const inputs = useInputs()
  const { view, busy, error } = inputs
  const task = useJob(view)
  const status = task.job?.state
  const [page, setPage] = useState<'files' | 'area' | 'fields' | 'stats'>('files')
  const [area, setArea] = useState<Area | null>(null)
  const [fields, setFields] = useState<Choice[]>([])
  const [recheckBanner, setRecheckBanner] = useState<RecheckBanner | null>(null)
  const mounted = useRef(false)
  useEffect(() => {
    if (!mounted.current) {
      mounted.current = true
      return
    }
    const target = [...document.querySelectorAll('h1')].find(h => !h.closest('[hidden]'))
    target?.focus()
  }, [page])
  useEffect(() => {
    if (!view || status === 'starting' || status === 'running') return
    let live = true
    setRecheckBanner(prev => prev && status !== 'ready' ? { ...prev, stale: true } : prev)
    invoke<RecheckBanner | null>('recheck_state', { keys: keys(view) })
      .then(banner => { if (live) setRecheckBanner(banner ?? null) })
      .catch(() => { if (live) setRecheckBanner(null) })
    return () => { live = false }
  }, [view, status])
  const active = status === 'ready' ? 3 : page === 'files' ? 0 : page === 'stats' ? 2 : 1
  function navigate(next: typeof page) {
    setPage(next)
    if (next === 'files') setArea(null)
    if (next !== 'stats') setFields([])
  }
  return <>
    <Header/>
    <main>
      <ol className="steps" aria-label={t('核验步骤', 'Verification steps')}>
        {steps.map((name,i)=><li key={i} aria-current={i===active?'step':undefined}><span>{i+1}</span>{name}</li>)}
      </ol>
      {page !== 'files' && view ? <>
        <div hidden={page !== 'area'}>
        <div className="intro">
          <h1 tabIndex={-1}>{t('确认原表范围', 'Confirm Source Range')}</h1>
          <p>{t(
            '选择包含原始明细的工作表和表头行。这里的范围决定从哪些记录提取禁发值。',
            'Select the worksheet, header row, and data range containing the original records used to index restricted values.',
          )}</p>
        </div>
        <AreaPanel key={view.source?.token ?? 'none'} side="source" view={view} onChange={setArea}/>
        <div className="actions">
          <button className="back" onClick={() => navigate('files')}>{t('返回选择文件', 'Back to Files')}</button>
          <button className="next" onClick={() => navigate('fields')} disabled={!area}>
            {area ? t('选择禁发字段', 'Select Restricted Fields') : t('下一步', 'Next')}<ArrowRight size={18}/>
          </button>
        </div>
        </div>
        {page !== 'area' && area && <div hidden={page !== 'fields'}>
          <Fields view={view} area={area} back={() => navigate('area')}
            next={choices => { setFields(choices); navigate('stats') }}/>
        </div>}
        {page === 'stats' && area && <Statistics view={view} source={area} fields={fields} task={task}
          recheckBanner={recheckBanner}
          onReplacePublished={() => void inputs.change({ action: 'pick', side: 'published' })}
          replaceBusy={busy} replaceError={error}
          back={() => navigate('fields')}/>}
      </> : <>
      <div className="intro">
        <h1 tabIndex={-1}>{t('选择两份工作簿', 'Select Two Workbooks')}</h1>
        <p>{t(
          '对照原表，查找发布文件里残留的隐私信息，并核对汇总数据。',
          'Compare against the source workbook to detect residual private data and verify published summary figures.',
        )}</p>
      </div>
      {recheckBanner?.stale && <div className="recheck-note" data-compatibility={recheckBanner.source_matches ? 'stale' : 'incomparable'} role="status">
        <strong>{t(
          `上一版本（${recheckBanner.previous_name}）结果已标为旧版`,
          `Previous revision (${recheckBanner.previous_name}) marked as outdated`,
        )}</strong>
        <p>{recheckBanner.source_matches
          ? t(
            '更换文件后尚未重跑，旧结果不能代表当前文件。继续核验后会与上一版本对照。',
            'The updated file has not been scanned yet. Previous findings do not apply to the new file; run verification to compare.',
          )
          : t(
            '原表已发生变化或未选中，与上一版本结果不可比，请重新确认范围与规则。',
            'The source workbook changed or is unselected, so results cannot be compared with the previous run. Reconfirm scope and rules.',
          )}</p>
      </div>}
      <div className="pair" aria-busy={busy}>
        <FileArea side="source" inputs={inputs}/>
        <button className="swap" disabled={!view?.source && !view?.published} aria-disabled={busy}
          onClick={() => inputs.change({ action: 'swap' })} aria-label={t('交换两份文件', 'Swap workbooks')}><ArrowLeftRight size={20}/></button>
        <FileArea side="published" inputs={inputs}/>
      </div>
      {error && <p className="error" role="alert">{error}</p>}
      <div className="actions">
        <p><ShieldCheck size={19}/>{t('文件仅在本机读取，不上传、不修改。', 'Files are read locally only — never uploaded or modified.')}</p>
        <button className="next" onClick={() => navigate('area')}
          disabled={!view?.source || !view.published || busy || !!error}>{t('下一步', 'Next')}<ArrowRight size={18}/></button>
      </div>
      </>}
    </main>
    <footer><span role="status">{busy ? t('正在选择或读取工作簿…', 'Reading workbook…') :
      status === 'ready' ? t('请复核结果', 'Review results') : status === 'failed' || status === 'stopped' ? t('未完成核验', 'Verification incomplete') :
      status ? t('核验进行中', 'Verification in progress') : t('尚未核验', 'Ready to verify')}</span>
      {t('支持本地未加密的 .xlsx 文件', 'Supports local unencrypted .xlsx workbooks')}</footer>
  </>
}

createRoot(document.getElementById('root')!).render(<StrictMode><I18nProvider><App/></I18nProvider></StrictMode>)
