import { useCallback, useEffect, useMemo, useRef, useState, type CSSProperties } from 'react'
import { createRoot } from 'react-dom/client'
import {
  LayoutDashboard,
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
  Database,
  LoaderCircle,
  TriangleAlert,
  ChevronRight,
} from 'lucide-react'
import { Context, index, request, pages, type Desk, type Page, type Data, type Panel } from './store'
import { Logo } from './common'
import { Overview, Attention, AllSessions, Board, Library, Settings } from './pages'
import { PanelView } from './panels'
import { Manager } from './manager'
import { Artifacts } from './artifacts'
import { Resume } from './resume'
import { UpkeepPage } from './upkeep'
import { modifier } from './platform'
import './style.css'

const nav = {
  overview: LayoutDashboard,
  assistant: Sparkles,
  resume: BookMarked,
  upkeep: Wrench,
  attention: Inbox,
  sessions: MessagesSquare,
  tasks: SquareKanban,
  memory: BookOpen,
  artifacts: Files,
}
const navPages = Object.keys(nav) as Array<keyof typeof nav>
const views = {
  upkeep: UpkeepPage,
  artifacts: Artifacts,
  resume: Resume,
  overview: Overview,
  attention: Attention,
  sessions: AllSessions,
  tasks: Board,
  memory: Library,
  settings: Settings,
}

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
    [msg, setMsg] = useState('')
  const [small, setSmall] = useState(false)
  const area = useRef<HTMLDivElement>(null)
  const notice = useRef(0)
  const lastPoll = useRef(0)
  const polling = useRef(false)
  const toast = useCallback((text: string) => {
    window.clearTimeout(notice.current)
    setMsg(text)
    notice.current = window.setTimeout(() => setMsg(''), 3200)
  }, [])
  const refresh = useCallback(async (rescan = false) => {
    polling.current = true
    lastPoll.current = Date.now()
    const n = ++round.current
    setLoading(true)
    try {
      const d = await request<Data>('state', { rev: current.current?.rev, rescan })
      if (n !== round.current) return
      d.hub.memory_docs ??= current.current?.hub.memory_docs || []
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
  const save: Desk['save'] = async (op, p, msg, after) => {
    if (busy) return false
    setBusy(true)
    try {
      const r = await request(op, p)
      await sync()
      toast(String(r.message || msg || '已保存'))
      after?.()
      return true
    } catch (e) {
      toast((e as Error).message)
      return false
    } finally {
      setBusy(false)
    }
  }
  const [artifactFilter, setArtifactFilter] = useState<Desk['artifactFilter']>()
  const go: Desk['go'] = (dest, id = '', filter) => {
    setArtifactFilter(filter)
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
  }, [busy, panel])
  const model = useMemo(() => (data ? index(data) : null), [data])
  const previousAlerts = useRef<Set<string>>(undefined)
  useEffect(() => {
    if (!model) return
    const title = model.h.server.demo ? '演示工作台' : 'Agent 工作台'
    const pending = model.alerts.map((a) => a.key + '@' + a.date)
    document.title = 'Trellis · ' + (pending.length ? pending.length + ' 项待处理 · ' : '') + title
    const last = previousAlerts.current
    if (last && pending.some((a) => !last.has(a)) && !document.hasFocus()) {
      const native = window as Window & { ipc?: { postMessage: (value: string) => void } }
      native.ipc?.postMessage('attention')
    }
    previousAlerts.current = new Set(pending)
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
  const { h, sessions, agents, alerts } = model
  const PageView = page === 'assistant' ? null : views[page]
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
        save,
        sync,
        synced,
        failure,
        toast,
        artifactFilter,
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
            style={{ '--nav-rows': navPages.length + agents.length } as CSSProperties}
          >
            <nav>
              {navPages.map((k) => {
                const Icon = nav[k]
                return (
                  <button
                    className={page === k && !scope ? 'selected' : ''}
                    key={k}
                    onClick={() => go(k)}
                    title={pages[k]}
                  >
                    <Icon size={18} />
                    <span>{pages[k]}</span>
                    {k === 'attention' && alerts.length > 0 && (
                      <small className="badge">{alerts.length}</small>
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
              {agents.map((a) => (
                <button
                  title={a.name}
                  key={a.id}
                  className={scope === a.id ? 'selected' : ''}
                  onClick={() => go('sessions', a.id)}
                >
                  <Logo id={a.id} size={21} />
                  <span className="ellipsis">{a.name}</span>
                  <small>{sessions.filter((s) => s.agent === a.id).length}</small>
                </button>
              ))}
            </nav>
          </div>
          <nav className="bottom">
            <button
              title="接入设置"
              className={page === 'settings' ? 'selected' : ''}
              onClick={() => go('settings')}
            >
              <Settings2 size={18} />
              <span>接入设置</span>
            </button>
          </nav>
          <button className="hubStatus" onClick={() => go('settings')} title={h.server.endpoint}>
            <span className="dbIcon">
              <Database size={17} />
              <i className={failure ? 'bad' : ''} />
            </span>
            <div>
              <strong>{failure ? 'Hub 连接中断' : '本地 Hub'}</strong>
              <span>{h.server.demo ? '演示数据库' : failure ? '等待恢复' : '已连接'}</span>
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
              {failure && (
                <button className="warning" onClick={sync}>
                  <TriangleAlert size={16} />
                  {failure} · 已保留上次数据，点击重试
                </button>
              )}
              <div className="manageMount" hidden={page !== 'assistant'}>
                <Manager />
              </div>
              {PageView && <PageView key={page + scope + JSON.stringify(artifactFilter)} />}
            </main>
          </div>
        </div>
      </div>
      {panel && <PanelView key={stack.length + panel.type} p={panel} canBack={stack.length > 1} />}
      {msg && (
        <div className="toast" role="status">
          {msg}
        </div>
      )}
    </Context.Provider>
  )
}
createRoot(document.getElementById('root')!).render(<App />)
