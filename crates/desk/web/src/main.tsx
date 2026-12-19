import { restoreSnapshot } from './snapshot'
import { withEvidence } from './autoReview'
import { pendingRescans } from './capabilityModel'
import { useCallback, useEffect, useMemo, useRef, useState, type CSSProperties } from 'react'
import { createRoot } from 'react-dom/client'
import {
  LayoutDashboard,
  Blocks,
  GitBranch,
  Files,
  BookMarked,
  Wrench,
  Sparkles,
  MessagesSquare,
  SquareKanban,
  BookOpen,
  Inbox,
  PanelLeft,
  Search,
  Plus,
  RefreshCw,
  Settings2,
  LoaderCircle,
  TriangleAlert,
  ChevronRight,
} from 'lucide-react'
import {
  Context,
  index,
  request,
  pages,
  lanes,
  type Desk,
  type Page,
  type Data,
  type Panel,
} from './store'
import { Logo } from './common'
import { Overview, Attention, AllSessions, Board, Library, Settings } from './pages'
import { PanelView } from './panels'
import { Manager } from './manager'
import { Artifacts } from './artifacts'
import { Resume } from './resume'
import { UpkeepPage } from './upkeep'
import { modifier } from './platform'
import { notifications } from './attention'
import type { Tracking } from './projectModel'
import { FocusBar } from './focus'
import { ProjectsPage } from './projects'
import { CapabilitiesPage } from './capabilities'
import './style.css'
import './focus.css'

// Sidebar order, icon and view stay together. Keep Manager mounted so
// navigation doesn't discard a draft or interrupt a pending local query.
const views = {
  overview: [LayoutDashboard, Overview],
  attention: [Inbox, Attention],
  resume: [BookMarked, Resume],
  projects: [GitBranch, ProjectsPage],
  tasks: [SquareKanban, Board],
  sessions: [MessagesSquare, AllSessions],
  artifacts: [Files, Artifacts],
  memory: [BookOpen, Library],
  upkeep: [Wrench, UpkeepPage],
  capabilities: [Blocks, CapabilitiesPage],
  assistant: [Sparkles, Manager],
  settings: [Settings2, Settings],
} as const
const navPages = (Object.keys(views) as Page[]).filter((k) => k !== 'settings')

type MarkChange = { id: string; state: string; expected: string }

function App() {
  const [data, setData] = useState<Data>()
  const current = useRef<Data>(undefined),
    round = useRef(0)
  const [failure, setFailure] = useState(''),
    [synced, setSynced] = useState('')
  const [loading, setLoading] = useState(false),
    [busy, setBusy] = useState(false)
  const [page, setPage] = useState<Page>('overview'),
    [scope, setScope] = useState('')
  const [stack, setStack] = useState<Panel[]>([]),
    [msg, setMsg] = useState<{ text: string; undo?: MarkChange }>()
  const [small, setSmall] = useState(false)
  const area = useRef<HTMLDivElement>(null)
  const notice = useRef(0)
  const lastPoll = useRef(0)
  const polling = useRef(false)
  const scanning = useRef(false)
  const retiring = useRef(false)
  const [scanFailure, setScanFailure] = useState('')
  const toast = useCallback((text: string, undo?: MarkChange) => {
    window.clearTimeout(notice.current)
    setMsg({ text, undo })
    notice.current = window.setTimeout(() => setMsg(undefined), undo ? 8000 : 3200)
  }, [])
  const refresh = useCallback(async (rescan = false) => {
    polling.current = true
    lastPoll.current = Date.now()
    const n = ++round.current
    setLoading(true)
    try {
      const prior = current.current
      const d = await request<Data>('state', {
        rev: prior?.rev,
        sections: prior?.sections || {},
        rescan,
        capRev: prior?.capabilities?.revision,
      })
      if (n !== round.current) return
      restoreSnapshot(d, prior)
      if (d.activity) {
        d.activity = await withEvidence(d.activity, current.current?.activity, () =>
          request('review-evidence', {}),
        )
        if (n !== round.current) return
      }
      const latest = current.current?.local.tracking
      if (latest && latest.revision > (d.local.tracking?.revision ?? -1)) d.local.tracking = latest
      current.current = d
      setData(d)
      setSynced(new Date().toLocaleTimeString('zh-CN', { hour12: false }))
      setFailure('')
    } catch (e) {
      if (n === round.current) setFailure((e as Error).message)
    } finally {
      if (n === round.current) {
        polling.current = false
        setLoading(false)
      }
    }
  }, [])
  const sync = useCallback(() => refresh(), [refresh])
  const verified = useRef(new Set<string>()),
    verifying = useRef(false)
  useEffect(() => {
    if (!data || verifying.current) return
    const batch = pendingRescans(data, verified.current)
    if (!batch.length) return
    batch.forEach((key) => verified.current.add(key))
    verifying.current = true
    void request('capability-scan', {})
      .catch(() => {
        toast('本次回报尚未核实，请稍后重新盘点')
      })
      .finally(() => {
        verifying.current = false
        void sync()
      })
  }, [data, sync])
  // The local flag is the entire effect of classify. Apply it after the
  // database confirms the write, without waiting for a full client scan.
  function showMark({ id, state }: MarkChange) {
    const d = current.current
    if (!d) return
    const flags = { ...d.local.flags }
    if (state) flags[id] = state
    else delete flags[id]
    current.current = { ...d, local: { ...d.local, flags } }
    setData(current.current)
    // Supersede any in-flight read that might still contain the old mark.
    if (polling.current) void sync()
  }
  async function save(op: string, p: unknown, msg?: string, after?: () => void, undo?: MarkChange) {
    if (busy) return false
    setBusy(true)
    try {
      const r = await request(op, p)
      if (op === 'classify') showMark(p as MarkChange)
      else if (op === 'project-sync') {
        applyTracking(r as Tracking)
      } else if (op === 'attention' && current.current) {
        // Timer actions don't require another scan of every client's files.
        const { reminders, focus } = r as Pick<Data['local'], 'reminders' | 'focus'>
        const d = current.current
        current.current = { ...d, local: { ...d.local, reminders, focus } }
        setData(current.current)
        if (polling.current) void sync()
      } else await sync()
      toast(String(r.message || msg || '已保存'), undo)
      after?.()
      return true
    } catch (e) {
      toast((e as Error).message)
      if (op === 'classify' || op === 'project-sync') void sync()
      return false
    } finally {
      setBusy(false)
    }
  }
  const mark: Desk['mark'] = async (t, state, after) => {
    const before = t.localState || ''
    if (!t.found || t.missing || before === state) return false
    const label = state === 'hidden' ? '已隐藏' : state ? '已标为' + lanes[state] : '已恢复自动判断'
    return save('classify', { id: t.id, state, expected: before }, label + ' · ' + t.title, after, {
      id: t.id,
      state: before,
      expected: state,
    })
  }
  const [pageFilter, setPageFilter] = useState<Parameters<Desk['go']>[2]>()
  const go: Desk['go'] = (dest, id = '', filter) => {
    setPageFilter(filter)
    setPage(dest)
    setScope(id)
    setStack([])
    area.current?.scrollTo(0, 0)
  }
  const open = (p: Panel) => setStack((v) => [...v, p]),
    close = () => setStack([]),
    back = () => setStack((v) => v.slice(0, -1))
  const panel = stack.at(-1)
  useEffect(() => {
    sync()
    const tick = () => {
      if (!polling.current && Date.now() - lastPoll.current >= 12000) sync()
    }
    const t = setInterval(tick, 15000)
    window.addEventListener('trellis:background-poll', tick)
    const resume = () => {
      if (document.visibilityState === 'visible') sync()
    }
    document.addEventListener('visibilitychange', resume)
    return () => {
      clearInterval(t)
      window.removeEventListener('trellis:background-poll', tick)
      document.removeEventListener('visibilitychange', resume)
    }
  }, [sync])
  useEffect(() => {
    function key(e: KeyboardEvent) {
      if (e.isComposing || busy) return
      if (e.key === 'Escape') back()
      if (e.ctrlKey || e.metaKey) {
        if (
          msg?.undo &&
          e.key.toLowerCase() === 'z' &&
          !e.shiftKey &&
          !e.altKey &&
          !e.repeat &&
          !e.defaultPrevented &&
          e.target instanceof HTMLElement &&
          !e.target.isContentEditable &&
          !e.target.closest('input,textarea,[role="textbox"]')
        ) {
          e.preventDefault()
          void save('classify', msg.undo, '已撤销状态修改')
        }
        if (e.key.toLowerCase() === 'k') {
          e.preventDefault()
          if (!panel) open({ type: 'search' })
        }
        if (e.key.toLowerCase() === 'n') {
          e.preventDefault()
          if (!panel) open({ type: 'new' })
        }
      }
    }
    document.addEventListener('keydown', key)
    return () => document.removeEventListener('keydown', key)
  }, [busy, panel, msg])
  const [clockTick, setClockTick] = useState(0)
  const model = useMemo(() => (data ? index(data) : null), [data, clockTick])
  function applyTracking(tracking: Tracking) {
    const d = current.current
    if (!d || tracking.revision <= (d.local.tracking?.revision ?? -1)) return
    current.current = { ...d, local: { ...d.local, tracking } }
    setData(current.current)
    setScanFailure('')
  }
  useEffect(() => {
    const update = model?.projects.scan
    if (model && !update) setScanFailure('')
    if (!update || busy || scanning.current || !model?.data.local.tracking) return
    scanning.current = true
    void request<Tracking>('project-sync', update)
      .then(applyTracking)
      .catch(() => setScanFailure('项目跟进暂未同步，下次刷新会重试'))
      .finally(() => {
        scanning.current = false
      })
  }, [model, busy])
  useEffect(() => {
    if (!model?.plan.retired.length || retiring.current || busy) return
    // Retire only the exact timers whose source changed. The database checks
    // the original signature and timestamp before touching any newer entry.
    // A later sync retries if the desktop service is temporarily unavailable.
    retiring.current = true
    const timingUnchanged = (d?: Data) =>
      d?.local.reminders === model.data.local.reminders && d?.local.focus === model.data.local.focus
    void (async () => {
      let latest: Pick<Data['local'], 'reminders' | 'focus'> | undefined
      for (const entry of model.plan.retired) {
        if (!timingUnchanged(current.current)) return
        latest = await request('attention', entry)
      }
      const d = current.current
      if (!latest || !d || !timingUnchanged(d)) return
      const { reminders, focus } = latest
      current.current = { ...d, local: { ...d.local, reminders, focus } }
      setData(current.current)
    })()
      .catch(() => {})
      .finally(() => {
        retiring.current = false
      })
  }, [model, busy])
  useEffect(() => {
    if (!model) return
    // Keep a local deadline even when a long scan or an offline Hub prevents
    // the next polling cycle from returning a fresh snapshot.
    const tomorrow = new Date()
    tomorrow.setHours(24, 0, 0, 0)
    const next = Math.min(
      +tomorrow,
      model.plan.current?.timer.until ?? Infinity,
      model.plan.later[0]?.later?.until ?? Infinity,
    )
    const timer = window.setTimeout(
      () => setClockTick((t) => t + 1),
      Math.max(1, next - Date.now() + 1),
    )
    return () => window.clearTimeout(timer)
  }, [model])
  const previousAlerts = useRef<Set<string>>(undefined)
  useEffect(() => {
    if (!model) return
    const title = model.h.server.demo ? '演示工作台' : 'Agent 工作台'
    const count = model.plan.waiting.length
    const label = model.plan.current ? '专注中 · ' : count ? count + ' 项待处理 · ' : ''
    document.title = 'Trellis · ' + label + title
    const { notify, baseline } = notifications(previousAlerts.current, model.plan)
    if (notify && !document.hasFocus()) {
      const native = window as Window & { ipc?: { postMessage: (value: string) => void } }
      native.ipc?.postMessage('attention')
    }
    previousAlerts.current = baseline
  }, [model])
  if (!model)
    return (
      <div className="splash">
        <img src="/trellis.png" width={56} />
        <h2>Trellis</h2>
        {failure ? (
          <>
            <p>{failure}</p>
            <button className="btn" onClick={sync}>
              重新连接
            </button>
          </>
        ) : (
          <LoaderCircle className="spin" />
        )}
      </div>
    )
  const { h, sources, plan } = model
  const PageView = views[page][1]
  return (
    <Context.Provider
      value={{
        ...model,
        scope,
        page,
        go,
        open,
        back,
        close,
        busy,
        mark,
        save,
        sync,
        synced,
        failure: failure || scanFailure,
        toast,
        artifactFilter: typeof pageFilter === 'object' ? pageFilter : undefined,
        initialSessionState: pageFilter === 'active' ? pageFilter : undefined,
      }}
    >
      <div className={'app ' + (small ? 'small' : '')} inert={!!panel}>
        <aside className="sidebar">
          <button className="brand" onClick={() => go('overview')}>
            <img src="/trellis.png" width={34} height={34} />
            <strong>Trellis</strong>
            {h.server.demo && <small>演示</small>}
          </button>
          <div
            className="navScroll"
            style={{ '--nav-rows': navPages.length + sources.length } as CSSProperties}
          >
            <nav>
              {navPages.map((k) => {
                const [Icon] = views[k]
                return (
                  <button
                    className={
                      (k === 'artifacts' ? 'categoryStart ' : '') +
                      (page === k && !scope ? 'selected' : '')
                    }
                    aria-current={page === k && !scope ? 'page' : undefined}
                    key={k}
                    onClick={() => go(k)}
                    title={pages[k]}
                  >
                    <Icon size={18} />
                    <span>{pages[k]}</span>
                    {k === 'attention' && !plan.current && plan.waiting.length > 0 && (
                      <small className="badge">{plan.waiting.length}</small>
                    )}
                  </button>
                )
              })}
            </nav>
            <div className="sep" />
            <div className="sideLabel">
              我的 Agent
              <button className="ico" title="接入 Agent" onClick={() => open({ type: 'connect' })}>
                <Plus size={16} />
              </button>
            </div>
            <nav className="sources">
              {sources.map(({ agent: a, items, visible, running, issues }) => (
                <button
                  title={a.name}
                  key={a.id}
                  className={scope === a.id ? 'selected' : visible ? '' : 'dormant'}
                  aria-current={scope === a.id ? 'page' : undefined}
                  onClick={() => go('sessions', a.id)}
                >
                  <Logo id={a.id} size={21} />
                  <span className="ellipsis">{a.name}</span>
                  {issues.length ? (
                    <TriangleAlert className="sourceWarning" size={14} aria-label="索引异常" />
                  ) : (
                    items.length > 0 && (
                      <small className={running ? 'live' : ''}>{items.length}</small>
                    )
                  )}
                </button>
              ))}
            </nav>
          </div>
          <button
            className={'hubStatus' + (page === 'settings' ? ' selected' : '')}
            onClick={() => go('settings')}
            title={pages.settings}
            aria-current={page === 'settings' ? 'page' : undefined}
          >
            <span className="dbIcon">
              <Settings2 size={18} />
              <i className={failure ? 'bad' : ''} />
            </span>
            <div>
              <strong>{pages.settings}</strong>
              <span title={h.server.endpoint}>{failure ? 'Hub 连接中断' : '本地 Hub'}</span>
            </div>
            <ChevronRight size={15} />
          </button>
        </aside>
        <div className="workspace">
          <header className="bar">
            <button className="ico collapse" title="切换侧栏" onClick={() => setSmall(!small)}>
              <PanelLeft size={18} />
            </button>
            <div className="vline" />
            <button className="searchBox" onClick={() => open({ type: 'search' })}>
              <Search size={16} />
              <span>搜索会话、任务或记忆</span>
              <kbd>{modifier} K</kbd>
            </button>
            <div className="spacer" />
            <FocusBar />
            <button
              className="sync"
              onClick={() => refresh(true)}
              disabled={loading}
              title="每 15 秒同步，点击立即刷新"
            >
              <RefreshCw className={loading ? 'spin' : ''} size={15} />
              <span>{failure ? '同步失败' : synced + ' 已同步'}</span>
            </button>
            <button
              className="btn primary add"
              title={'新建任务  ' + modifier + ' N'}
              onClick={() => open({ type: 'new' })}
            >
              <Plus size={17} />
              新建任务
            </button>
          </header>
          <div className="scroll" ref={area}>
            <main className={page === 'assistant' ? 'manageMode' : ''}>
              {scanFailure && !failure && (
                <button className="warning" onClick={sync}>
                  <TriangleAlert size={16} />
                  {scanFailure}
                </button>
              )}
              {failure && (
                <button className="warning" onClick={sync}>
                  <TriangleAlert size={16} />
                  {failure} · 已保留上次数据，点击重试
                </button>
              )}
              <div className="manageMount" hidden={page !== 'assistant'}>
                <Manager />
              </div>
              {page !== 'assistant' && <PageView key={page + scope + JSON.stringify(pageFilter)} />}
            </main>
          </div>
        </div>
      </div>
      {panel && <PanelView key={stack.length + panel.type} p={panel} canBack={stack.length > 1} />}
      {msg && (
        <div className={'toast' + (msg.undo ? ' canUndo' : '')} role="status">
          <span>{msg.text}</span>
          {msg.undo && (
            <button
              title={'撤销上次标记 · ' + modifier + '+Z'}
              disabled={busy}
              onClick={() => save('classify', msg.undo, '已撤销状态修改')}
            >
              撤销
            </button>
          )}
        </div>
      )}
    </Context.Provider>
  )
}
createRoot(document.getElementById('root')!).render(<App />)
