// Compiled only into the isolated Rust test executable.
window.addEventListener('load', async () => {
  const report = result => { document.title = 'SheetProofNativeProbe-' + result }
  const wait = ms => new Promise(resolve => setTimeout(resolve, ms))
  const until = async predicate => {
    for (let i = 0; i < 160; i++) {
      if (predicate()) return true
      await wait(50)
    }
    return false
  }
  const refused = promise => promise.then(() => false, () => true)
  try {
    for (let i = 0; i < 80 && !document.querySelector('h1'); i++) await wait(50)
    if (!document.body.innerText.includes('尚未核验') ||
        document.querySelector('h1')?.innerText !== '选择两份工作簿') return report(11)
    await document.fonts.ready
    if (![...document.fonts].some(f =>
      f.family.includes('Noto Sans SC') && f.status === 'loaded')) return report(12)
    const invoke = window.__TAURI_INTERNALS__.invoke
    if (!await refused(invoke('plugin:fs|read_text_file', { path: 'C:/synthetic.xlsx' }))) return report(13)
    if (!await refused(invoke('plugin:window|set_title', { label: 'main', value: 'untrusted' }))) return report(14)
    if (!await refused(invoke('read_path', { path: 'C:/synthetic.xlsx' }))) return report(15)
    const initial = await invoke('inputs')
    if (initial.source || initial.published) return report(23)
    const keys = { revision: initial.revision, source: null, published: null }
    const change = { action: 'drop', side: 'source', ticket: window.syntheticTicket }
    const update = (keys, change) => invoke('change_inputs', { keys, change })
    if (!await refused(update(keys, { ...change, path: 'C:/synthetic.xlsx' }))) return report(24)
    const src = document.querySelector('[data-side="source"]')
    const dst = document.querySelector('[data-side="published"]')
    if (!await until(() => src.querySelector('.choose:enabled'))) return report(28)
    const { x, y } = src.querySelector('h2').getBoundingClientRect()
    window.dispatchEvent(new CustomEvent('sheetproof-drop', { detail: {
      ticket: change.ticket, x: (x + 5) * devicePixelRatio, y: (y + 5) * devicePixelRatio,
    }}))
    if (!await until(() => src.querySelector('.filename'))) return report(29)
    const one = await invoke('inputs')
    if (one.source?.name !== 'm0-02-source.xlsx' || !one.source.sheets ||
        Object.keys(one.source).sort().join() !== 'name,sheets,token') return report(25)
    const current = { ...keys, revision: one.revision, source: one.source.token }
    const clear = { action: 'clear', side: 'source' }
    if (!await refused(update(keys, clear)) || !await refused(update(current, change))) return report(26)
    dst.querySelector('.choose').click()
    if (!await until(() => dst.innerText.includes('m3-05-exact.xlsx'))) return report(30)
    document.querySelector('.next').click()
    if (!await until(() => document.querySelector('.candidates button'))) return report(34)
    if (document.querySelector('.column-list')) return report(35)
    document.querySelector('.candidates button').click()
    if (!await until(() => document.querySelector('.column-list')?.innerText.includes('学号'))) return report(36)
    document.querySelector('.scope form:last-of-type button').click()
    if (!await until(() => document.querySelector('.confirmed')?.innerText.includes('A2:C5'))) return report(37)
    document.querySelector('.next').click()
    if (!await until(() => document.querySelector('.field-panel'))) return report(39)
    if (document.querySelector('.field input:checked')) return report(40)
    document.querySelector('.field input[aria-label*="学号"]').click()
    if (!await until(() => document.querySelector('.chosen select')?.value === 'identifier')) return report(41)
    document.querySelector('.field-summary button').click()
    if (!await until(() => document.querySelector('.quality')?.innerText.includes('不同值 2 · 重复 2'))) return report(42)
    if (document.body.textContent.includes('S001')) return report(43)
    document.querySelector('.chosen button').click()
    if (!await until(() => document.querySelector('.sample-values')?.innerText.includes('S001'))) return report(44)
    document.querySelector('.examples button').click()
    if (!await until(() => !document.querySelector('.examples'))) return report(45)
    if (document.body.textContent.includes('S001') || localStorage.length || sessionStorage.length) return report(46)
    document.querySelector('.field-panel + .actions .next').click()
    const stats = selector => document.querySelector('.statistics ' + selector)
    if (!await until(() => stats('.modes'))) return report(48)
    stats('.modes label:last-child input').click()
    if (!await until(() => stats('.actions button:nth-child(2):enabled'))) return report(49)
    stats('.actions button:nth-child(2)').click()
    if (!await until(() => stats('.plan-summary')?.innerText.includes('统计未请求'))) return report(50)
    stats('.modes label:first-of-type input').click()
    if (!await until(() => stats('.candidates button'))) return report(51)
    stats('.candidates button').click()
    if (!await until(() => stats('.column-list'))) return report(52)
    const fill = (input, value) => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(input, value)
      input.dispatchEvent(new Event('input', { bubbles: true }))
    }
    fill(stats('.scope form:last-of-type input'), 'A2:C3')
    await wait(50)
    stats('.scope form:last-of-type button').click()
    if (!await until(() => stats('.mapping'))) return report(53)
    const select = (name, value) => {
      const element = stats('[name=' + name + ']')
      element.value = value
      element.dispatchEvent(new Event('change', { bubbles: true }))
    }
    select('source_group', '1')
    select('published_group', '1')
    select('count', 'distinct')
    stats('[name=money]').click()
    if (!await until(() => stats('[name=amount]') && stats('[name=key]'))) return report(54)
    select('key', '2')
    select('count_out', '2')
    select('amount', '3')
    select('amount_out', '3')
    select('unit', 'yuan')
    select('unit_out', 'yuan')
    select('total', 'global_distinct')
    if (!await until(() => stats('[name=total_row]'))) return report(55)
    fill(stats('[name=total_row]'), '4')
    await wait(50)
    stats('.actions button:nth-child(2)').click()
    if (!await until(() => stats('.plan-summary')?.innerText.includes('各组人数相加 3 人，全局去重 2 人，金额合计 150.30 元'))) return report(56)
    const job = selector => document.querySelector('.job ' + selector)
    const start = stats('.actions .next')
    start.click()
    start.click()
    if (!await until(() => job('.actions .back:enabled')?.innerText === '取消核验')) return report(58)
    job('.actions .back').click()
    if (!await until(() => job('dialog[open]'))) return report(59)
    job('dialog .next').click()
    if (!await until(() => job('h1')?.innerText === '核验已取消')) return report(60)
    job('.actions .next').click()
    if (!await until(() => job('.results')?.innerText.includes('总计行一致 · 150.30 元'))) return report(61)
    if (!job('.results').innerText.includes('统计一致') || job('.results').innerText.includes('S001')) return report(63)
    const exp = selector => document.querySelector('.exports ' + selector)
    const exportBtn = text => [...document.querySelectorAll('.exports > button')].find(b => b.innerText === text)
    exportBtn('预览摘要').click()
    if (!await until(() => exp('dialog[open] pre'))) return report(64)
    if (!exp('dialog').innerText.includes('省略') ||
        !exp('dialog pre').innerText.includes('exit_code') ||
        exp('dialog pre').innerText.includes('学号') ||
        exp('dialog pre').innerText.includes('S001')) return report(65)
    exp('dialog .next').click()
    if (!await until(() => exp('[role="status"]')?.innerText === '已取消保存')) return report(66)
    if (exp('dialog[open]') || exp('pre')) return report(67)
    exportBtn('预览摘要').click()
    if (!await until(() => exp('dialog[open] pre'))) return report(68)
    exp('dialog .next').click()
    if (!await until(() => exp('[role="status"]')?.innerText === '摘要已保存')) return report(69)
    if (exp('dialog[open]') || exp('pre')) return report(70)
    exportBtn('预览规则').click()
    if (!await until(() => exp('dialog[open] pre'))) return report(71)
    if (!exp('dialog').innerText.includes('列名') ||
        !exp('dialog pre').innerText.includes('学号') ||
        exp('dialog pre').innerText.includes('S001')) return report(72)
    exp('dialog .next').click()
    if (!await until(() => exp('[role="alert"]')?.innerText.includes('重名'))) return report(73)
    const alertText = exp('[role="alert"]').innerText
    if (alertText.includes('existing') || alertText.includes('\\') || alertText.includes(':/') ||
        exp('[role="status"]') || exp('pre')) return report(74)
    exportBtn('预览规则').click()
    if (!await until(() => exp('dialog[open] pre'))) return report(75)
    exp('dialog .next').click()
    if (!await until(() => exp('[role="status"]')?.innerText === '规则已保存')) return report(76)
    if (exp('[role="alert"]') || exp('dialog[open]') || exp('pre')) return report(77)
    const recheckBtn = [...document.querySelectorAll('.job > .actions > button')].find(b => b.innerText === '换入新版复查')
    recheckBtn.click()
    if (!await until(() => document.querySelector('.stale-banner')?.innerText.includes('上一版本'))) return report(78)
    if (!document.querySelector('.stale-banner').innerText.includes('m0-02-published.xlsx') ||
        document.querySelector('.exports')) return report(79)
    document.querySelector('.stale-banner .next').click()
    if (!await until(() => job('.recheck-note[data-compatibility="comparable"]')?.innerText.includes('m3-05-exact.xlsx'))) return report(80)
    // 导出统计差异样本(m0-02-published)摘要，供三端比对
    exportBtn('预览摘要').click()
    if (!await until(() => exp('dialog[open] pre'))) return report(92)
    exp('dialog .next').click()
    if (!await until(() => exp('[role="status"]')?.innerText === '摘要已保存')) return report(93)
    job('.actions .back').click()
    if (!await until(() => !document.querySelector('.job'))) return report(81)
    stats('.modes label:last-child input').click()
    if (!await until(() => stats('.actions button:nth-child(2):enabled'))) return report(82)
    stats('.actions button:nth-child(2)').click()
    if (!await until(() => stats('.plan-summary')?.innerText.includes('统计未请求'))) return report(83)
    stats('.actions .next').click()
    if (!await until(() => job('.recheck-note[data-compatibility="incomparable"]')?.innerText.includes('统计口径已变化或已关闭'))) return report(84)
    if (localStorage.length || sessionStorage.length) return report(85)
    // T14 真实桌面三连：泄露版(m0-03-pivot-hidden) -> 损坏版(corrupted.xlsx) -> 干净版(m3-05-exact)
    const replacePublished = () => [...document.querySelectorAll('.job > .actions > button')].find(b => b.innerText === '换入新版复查').click()
    replacePublished()
    if (!await until(() => document.querySelector('.stale-banner')?.innerText.includes('m0-03-pivot-hidden.xlsx'))) return report(86)
    document.querySelector('.stale-banner .next').click()
    if (!await until(() => job('.results')?.innerText.includes('m0-03-pivot-hidden.xlsx') && job('.recheck-counts')?.innerText.includes('新增 2'))) return report(87)
    // 导出泄露版(跳过统计)规则与摘要，供三端比对
    exportBtn('预览规则').click()
    if (!await until(() => exp('dialog[open] pre'))) return report(94)
    exp('dialog .next').click()
    if (!await until(() => exp('[role="status"]')?.innerText === '规则已保存')) return report(95)
    exportBtn('预览摘要').click()
    if (!await until(() => exp('dialog[open] pre'))) return report(96)
    exp('dialog .next').click()
    if (!await until(() => exp('[role="status"]')?.innerText === '摘要已保存')) return report(97)
    replacePublished()
    if (!await until(() => document.querySelector('.stale-banner')?.innerText.includes('corrupted.xlsx'))) return report(88)
    document.querySelector('.stale-banner .next').click()
    if (!await until(() => job('.results')?.innerText.includes('corrupted.xlsx') &&
        job('.recheck-counts')?.innerText.includes('已解决 0') &&
        job('.recheck-counts')?.innerText.includes('无法比较 2'))) return report(89)
    replacePublished()
    if (!await until(() => document.querySelector('.stale-banner')?.innerText.includes('m3-05-exact.xlsx'))) return report(90)
    document.querySelector('.stale-banner .next').click()
    if (!await until(() => job('.results')?.innerText.includes('m3-05-exact.xlsx') &&
        job('.recheck-note')?.innerText.includes('m0-03-pivot-hidden.xlsx') &&
        job('.recheck-counts')?.innerText.includes('已解决 2') &&
        job('.recheck-counts')?.innerText.includes('仍存在 0') &&
        job('.recheck-counts')?.innerText.includes('无法比较 0'))) return report(91)
    job('.actions .back').click()
    if (!await until(() => !document.querySelector('.job'))) return report(62)
    stats('.actions .back').click()
    if (!await until(() => !document.querySelector('.statistics'))) return report(57)
    document.querySelector('.field-panel + .actions .back').click()
    if (!await until(() => !document.querySelector('.field-panel'))) return report(47)
    document.querySelector('.back').click()
    if (!await until(() => document.querySelector('.swap'))) return report(38)
    document.querySelector('.swap').click()
    const source = document.querySelector('[data-side="source"]')
    const published = document.querySelector('[data-side="published"]')
    if (!await until(() => source.innerText.includes('m3-05-exact.xlsx') &&
                           published.innerText.includes('m0-02-source.xlsx'))) return report(31)
    source.querySelector('.clear').click()
    if (!await until(() => !source.querySelector('.filename'))) return report(32)
    published.querySelector('.clear').click()
    if (!await until(() => !published.querySelector('.filename'))) return report(33)
    const empty = await invoke('inputs')
    if (empty.source || empty.published || !await refused(update(current, clear))) return report(27)
    let csp = false
    document.addEventListener('securitypolicyviolation', event => {
      if (event.effectiveDirective === 'connect-src') csp = true
    })
    if (!await refused(fetch('https://example.invalid/resource'))) return report(16)
    await wait(100)
    if (!csp) return report(17)
    const entry = location.href
    location.href = 'https://example.invalid/blocked'
    await wait(500)
    report(location.href === entry ? 'ok' : 18)
  } catch {
    report(22)
  }
})
