import { useEffect, useRef, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { keys, type Inputs } from './useInputs'
import { useI18n } from './i18n'

const stagesZh = {
  preflight: '复核文件和规则', source: '读取原表并建立禁发值索引',
  privacy: '检查发布文件中的隐私残留', statistics: '核对统计结果', recheck: '确认输入文件未发生变化',
}
const stagesEn = {
  preflight: 'Verifying files and rules',
  source: 'Reading source workbook and indexing restricted values',
  privacy: 'Scanning published workbook for privacy leaks',
  statistics: 'Reconciling published statistics',
  recheck: 'Confirming input files remained unchanged',
}

type Status =
  | { state: 'running', stage: keyof typeof stagesZh, expanded_bytes: number, cancelling: boolean }
  | { state: 'stopped', code: string, retry: string }
  | { state: 'ready', execution: 'complete' | 'partial' }
type Job = { state: 'starting' | 'failed' } | (Status & { id: string })

export function useJob(view?: Inputs) {
  const [job, setJob] = useState<Job>()
  const [problem, setProblem] = useState(false)
  const epoch = useRef(0)
  const active = useRef(false)
  const cancellation = useRef('')
  useEffect(() => () => { epoch.current++ }, [])
  useEffect(() => {
    if (!active.current) {
      epoch.current++
      setJob(undefined)
      setProblem(false)
    }
  }, [view?.revision])

  async function start(ticket: string) {
    if (!view || !ticket || active.current) return
    active.current = true
    const generation = ++epoch.current
    setJob({ state: 'starting' })
    setProblem(false)
    cancellation.current = ''
    const tokens = keys(view)
    try {
      const id = await invoke<string>('start_check', { keys: tokens, ticket })
      while (generation === epoch.current) {
        const status = await invoke<Status>('check_status', { keys: tokens, id })
        if (generation !== epoch.current) return
        if (status.state === 'ready' || status.state === 'stopped') {
          setJob({ ...status, id })
          return
        }
        if (status.state !== 'running') throw new Error()
        setJob({ ...status, id, cancelling: status.cancelling || cancellation.current === id })
        // 串行轮询，每秒最多五次。读取总量不确定，不推算百分比。
        await new Promise(resolve => setTimeout(resolve, 200))
      }
    } catch {
      if (generation === epoch.current) setJob({ state: 'failed' })
    } finally {
      if (generation === epoch.current) active.current = false
    }
  }

  async function cancel() {
    if (!view || job?.state !== 'running' || job.cancelling || cancellation.current) return
    const id = job.id
    const generation = epoch.current
    cancellation.current = id
    setJob({ ...job, cancelling: true })
    setProblem(false)
    try {
      await invoke('cancel_check', { keys: keys(view), id })
    } catch {
      if (generation === epoch.current) {
        cancellation.current = ''
        setProblem(true)
      }
    }
  }

  function reset() {
    if (active.current) return
    epoch.current++
    setJob(undefined)
  }
  return { job, start, cancel, reset, problem }
}

export function JobPanel({ task, back }: {task: ReturnType<typeof useJob>, back: () => void}) {
  const { t, isEn } = useI18n()
  const stages = isEn ? stagesEn : stagesZh
  const { job, start, cancel, problem } = task
  const confirm = useRef<HTMLDialogElement>(null)
  const heading = useRef<HTMLHeadingElement>(null)
  useEffect(() => {
    if (job?.state !== 'running') {
      confirm.current?.close()
      heading.current?.focus()
    }
  }, [job?.state])
  if (!job) return null
  const running = job.state === 'starting' || job.state === 'running'
  const title = job.state === 'starting' ? t('正在启动核验', 'Starting Verification') :
    job.state === 'running' ? (job.cancelling ? t('正在取消核验', 'Cancelling Verification') : t('正在核验工作簿', 'Verifying Workbooks')) :
    job.state === 'stopped' && job.code === 'cancelled' ? t('核验已取消', 'Verification Cancelled') : t('核验未完成', 'Verification Incomplete')
  return <section className="job">
    <div className="intro">
      <h1 tabIndex={-1} ref={heading} aria-live="polite">{title}</h1>
      {job.state === 'running' && <p role="status">{job.cancelling ? t('等待工作线程退出', 'Waiting for worker thread to stop') : stages[job.stage]}</p>}
    </div>
    <div className="plan-summary">
      {job.state === 'starting' && <p>{t('正在确认本次核验的文件与规则。', 'Validating workbooks and verification rules.')}</p>}
      {job.state === 'running' && <>
        <p>{isEn
          ? `Expanded ${job.expanded_bytes.toLocaleString('en-US')} bytes (including repeated reads)`
          : `累计解压 ${job.expanded_bytes.toLocaleString('zh-CN')} 字节（含重复读取）`}</p>
        <p>{t(
          '两个文件均以只读方式打开。核验结束前，请勿移动或替换文件。',
          'Both files are opened read-only. Do not move or overwrite them until verification finishes.',
        )}</p>
        {problem && <p role="alert">{t('尚未收到取消确认，正在读取任务状态。', 'Cancellation acknowledgement pending; polling worker status.')}</p>}
      </>}
      {job.state === 'failed' && <p role="alert">{t(
        '无法确认任务状态。请重新打开应用后核验，暂勿发送文件。',
        'Unable to confirm worker status. Restart the app and re-verify before sharing.',
      )}</p>}
      {job.state === 'stopped' && <p>{job.code === 'cancelled'
        ? t('工作线程已退出，本次没有核验结论。', 'Worker stopped. No verification result was produced.')
        : job.code === 'input_changed'
          ? t('文件已发生变化，请重新选择文件。', 'Input files changed on disk. Re-select the workbooks.')
          : t('核验已中止，请检查文件和规则后重试。', 'Verification stopped. Review the files and rules, then retry.')}</p>}
    </div>
    <div className="actions">
      {!running && <button className="back" onClick={back}>{t('返回统计口径', 'Back to Statistics Rules')}</button>}
      {job.state === 'running' && <button className="back" disabled={job.cancelling}
        onClick={() => confirm.current?.showModal()}>{t('取消核验', 'Cancel')}</button>}
      {job.state === 'stopped' && job.code !== 'input_changed' &&
        <button className="next" onClick={() => start(job.retry)}>{t('重新核验', 'Retry')}</button>}
    </div>
    <dialog ref={confirm} aria-labelledby="cancel-title">
      <h2 id="cancel-title">{t('取消本次核验？', 'Cancel this verification?')}</h2>
      <p>{t('取消会丢弃本次结果，保留当前文件和规则供重试。', 'Cancelling discards in-progress work while keeping your selected files and rules for retry.')}</p>
      <div className="actions">
        <button className="back" onClick={() => confirm.current?.close()}>{t('继续核验', 'Keep Running')}</button>
        <button className="next" onClick={() => { confirm.current?.close(); void cancel() }}>{t('确认取消', 'Confirm Cancel')}</button>
      </div>
    </dialog>
  </section>
}
