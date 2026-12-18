import { createContext, useContext } from 'react'
import { type Upkeep, type UpkeepRef, collectUpkeep, reviewDue, localDay } from './upkeepModel'
export type Agent = { id: string; name: string; kind: string; last_seen?: string }
export type Session = {
  agent: string
  id: string
  /** Keep the client's actual title intact for deep links and history search. */
  title: string
  topic?: string
  topicTask?: string
  multipleTopics?: boolean
  updated_at: string
  state: string
  workspace: string
  detail: string
  messages?: number
}
export type Task = {
  pause?: PauseRecord
  missing?: boolean
  found?: Extracted
  localState?: string
  id: string
  title: string
  summary: string
  next_action?: string
  project_id: string
  branch_id: string
  driver_agent?: string
  session_ref?: string
  updated_at: string
  status: string
  progress: number
  priority: string
  blocked: boolean
  blocked_reason?: string
  waiting_on?: string
  due?: string
  labels: string[]
}
export type Extracted = {
  agent: string
  session: string
  key: string
  title: string
  status: string
  blocked: boolean
  source: string
  updated_at: string
  topic_order?: number
}
export type Doc = {
  task?: string
  id: string
  source_id: string
  title: string
  content: string
  session?: string
  captured_at: string
  kind?: string
  layer?: string
  topic?: string
  rel_path?: string
  workspace?: string
  snapshot_label?: string
}
export type Job = {
  id: string
  name: string
  agent: string
  status: string
  mode: string
  updated_at: string
  workspace?: string
  count?: number
  sessions: string[]
  last?: { at?: string; ok: boolean; session?: string }
}
export function jobStatus(j: Job) {
  if (j.status === 'blocked') return '已阻塞'
  if (j.last?.ok === false) return '上次执行失败'
  if (j.status === 'done') return '已完成'
  if (j.status === 'paused') return '已暂停'
  if (j.status === 'running' && j.mode === 'recurring') return '计划已启用'
  return j.status === 'running' ? '已启用' : j.status
}
export const jobMode = (j: Job) =>
  j.mode === 'recurring' ? '周期任务' : j.mode === 'scheduled' ? '定时任务' : '单次任务'
export const jobStamp = (j: Job) => [j.updated_at, j.status, j.last?.at, j.last?.ok].join('|')
export const jobRef = (j: Job) => ({ agent: j.agent + ':job', session: j.id })
export type Item = {
  id: string
  agent_id: string
  title: string
  summary: string
  detail?: string
  task_id?: string
  kind: string
  created_at: string
  evidence: string[]
}
export type Data = {
  mappings?: { id: string; agent: string; profile: Profile; count?: number; error?: string }[]
  extracted: Extracted[]
  jobs: Job[]
  rev: string
  feeds: Agent[]
  feed_docs: Doc[]
  sessions: Session[]
  directory: string
  errors: { id: string; error: string }[]
  hub: {
    server: { demo: boolean; endpoint: string }
    agents: Agent[]
    tasks: Task[]
    memory_docs: Doc[]
    inbox: Item[]
    projects: { id: string; name: string }[]
    branches: { id: string; name: string; project_id: string }[]
    task_events: { at: string; subject: string; actor: string; detail: string; kind: string }[]
    task_dependencies: { task_id: string; depends_on_task_id: string }[]
  }
  local: {
    upkeep?: Upkeep[]
    pauses?: Record<string, PauseRecord>
    flags: Record<string, string>
    meta?: Record<string, { priority: string; labels: string[] }>
    marks: { agent: string; session: string; pinned: boolean; seen: string }[]
    links: { agent: string; session: string; task: string }[]
    notes: Doc[]
  }
}
export type Profile = {
  name: string
  path: string
  list: string
  fields: Record<string, string>
  mode: string
  kind: string
}
export type PauseRecord = {
  at: string
  resume: string
  note: string
  title: string
  agent: string
  session: string
}
export type ArtifactFilter = {
  task?: string
  agent?: string
  session?: string
  query?: string
  source?: string
}
export type Panel = {
  ref?: UpkeepRef
  task?: string
  type:
    | 'session'
    | 'job'
    | 'task'
    | 'memory'
    | 'inbox'
    | 'new'
    | 'edit'
    | 'note'
    | 'search'
    | 'connect'
    | 'project'
    | 'link'
    | 'locate'
    | 'handoff'
    | 'discover'
    | 'pause'
    | 'upkeep'
    | 'upkeepEdit'
  id?: string
  agent?: string
  sid?: string
}
export const stateNames: Record<string, string> = {
  active: '执行中',
  idle: '空闲',
  failed: '执行失败',
  waiting: '待回复',
  done: '本轮结束',
  unknown: '未上报',
}
export const tasks: Record<string, string> = {
  todo: '待办',
  doing: '进行中',
  review: '待验收',
  done: '已完成',
}
export const lanes: Record<string, string> = { ...tasks, unsure: '待确认' }
export const prio: Record<string, string> = { urgent: '紧急', high: '高', medium: '中', low: '低' }
export const inboxNames: Record<string, string> = {
  memory: '记忆建议',
  proposal: '任务建议',
  progress: '进度反馈',
}
export type Page =
  | 'upkeep'
  | 'overview'
  | 'sessions'
  | 'tasks'
  | 'memory'
  | 'attention'
  | 'settings'
  | 'assistant'
  | 'artifacts'
  | 'resume'
export const pages: Record<Page, string> = {
  upkeep: '长期维护',
  artifacts: '产物与清理',
  resume: '继续工作',
  assistant: '管理助手',
  overview: '工作总览',
  sessions: '全部会话',
  tasks: '任务看板',
  memory: '记忆库',
  attention: '待处理',
  settings: '接入设置',
}
export const nameOf = (a: Agent[], id?: string) =>
  a.find((i) => i.id === id)?.name || id || '未分配'
export const sessionKey = (s: Pick<Session, 'agent' | 'id'>) => JSON.stringify([s.agent, s.id])
export const sessionPanel = (s: Session): Panel => ({ type: 'session', agent: s.agent, sid: s.id })
export const refOf = (s: Session) => ({ agent: s.agent, session: s.id })
export const stamp = (s: Session) => s.updated_at + '|' + s.state
// Pinning a finished session should only watch for subsequent completions.
export const follow = (s: Session, value: boolean) => ({
  ...refOf(s),
  value,
  baseline: value && s.state === 'done' ? stamp(s) : '',
})
export function time(v?: string, day = false) {
  if (!v) return '暂无记录'
  const t = new Date(v)
  return isNaN(+t)
    ? v
    : t.toLocaleString(
        'zh-CN',
        day
          ? { month: 'long', day: 'numeric', weekday: 'long' }
          : {
              month: '2-digit',
              day: '2-digit',
              year: 'numeric',
              hour: '2-digit',
              minute: '2-digit',
              hour12: false,
            },
      )
}
export function age(v?: string) {
  if (!v) return '暂无记录'
  const t = new Date(v),
    now = new Date(),
    m = Math.floor((+now - +t) / 60000)
  if (m < 1) return '刚刚'
  if (m < 60) return m + ' 分钟前'
  if (m < 1440) return Math.floor(m / 60) + ' 小时前'
  if (m < 7 * 1440) return Math.floor(m / 1440) + ' 天前'
  return (
    (t.getFullYear() === now.getFullYear() ? '' : t.getFullYear() + '/') +
    (t.getMonth() + 1) +
    ' 月 ' +
    t.getDate() +
    ' 日'
  )
}
export const folder = (v?: string) => v?.split(/[\\/]/).filter(Boolean).pop() || ''
export const matches = (q: string, ...values: unknown[]) =>
  !q.trim() ||
  values.some((v) => typeof v === 'string' && v.toLowerCase().includes(q.trim().toLowerCase()))
export const single = (t: string) =>
  t
    .replace(/[#*\x60>\r\n]+/g, ' ')
    .replace(/\s+/g, ' ')
    .trim()
export const order = (a: string, b: string) => Date.parse(b) - Date.parse(a)
export const originalTitle = (s: Session) => s.title.trim() || s.id
export const itemTitle = (s: Session) => s.topic || originalTitle(s)
export type Alert = {
  key: string
  kind: string
  what: string
  why: string
  agent?: string
  date: string
  panel: Panel
  rank: number
}

export function index(data: Data) {
  const { hub: h, local: l } = data
  const agents = [...h.agents, ...data.feeds]
  // Display titles are derived afresh on each sync. Never rewrite the original
  // object (it may be reused on refresh) or use a title for session identity.
  const sessions: Session[] = data.sessions
    .map((s) => ({ ...s, topic: undefined, topicTask: undefined, multipleTopics: false }))
    .sort((a, b) => order(a.updated_at, b.updated_at))
  const bySession = new Map(sessions.map((s) => [sessionKey(s), s]))
  const topics = new Map<Session, Map<string, number>>()
  const docs = [...l.notes, ...data.feed_docs, ...h.memory_docs].sort((a, b) =>
    order(a.captured_at, b.captured_at),
  )
  const found: Task[] = []
  const hidden: Task[] = []
  for (const x of data.extracted) {
    const s = bySession.get(sessionKey({ agent: x.agent, id: x.session }))
    if (!s) continue
    const existing = h.tasks.find(
      (t) =>
        t.title.trim() === x.title &&
        ((t.driver_agent === x.agent && t.session_ref === x.session) ||
          l.links.some((m) => m.task === t.id && m.agent === x.agent && m.session === x.session)),
    )
    const id = 'auto:' + JSON.stringify([x.agent, x.session, x.key])
    const localState = l.flags[id]
    if (x.topic_order && localState !== 'hidden') {
      const orders = topics.get(s) || new Map<string, number>()
      const taskId = existing?.id ?? id
      orders.set(taskId, Math.max(orders.get(taskId) || 0, x.topic_order))
      topics.set(s, orders)
    }
    if (existing) continue
    const status = (localState !== 'hidden' && localState) || x.status || 'unsure'
    const task: Task = {
      id,
      title: x.title,
      driver_agent: x.agent,
      session_ref: x.session,
      project_id: '',
      branch_id: '',
      summary: s.title,
      priority: l.meta?.[id]?.priority || 'medium',
      progress: status === 'done' ? 100 : 0,
      status,
      updated_at: x.updated_at,
      blocked: x.blocked && !localState,
      labels: l.meta?.[id]?.labels || [],
      found: x,
      localState,
    }
    ;(localState === 'hidden' ? hidden : found).push(task)
  }
  const recent = [...h.tasks, ...found]
    .map((t) => ({ ...t, pause: l.pauses?.[t.id] }) as Task)
    .sort((a, b) => order(a.updated_at, b.updated_at))
  const paused = Object.entries(l.pauses || {})
    .map(
      ([id, p]) =>
        recent.find((t) => t.id === id) ||
        ({
          id,
          missing: true,
          pause: p,
          title: p.title,
          driver_agent: p.agent,
          session_ref: p.session,
          summary: '原任务暂不可用',
          updated_at: p.at,
          priority: 'medium',
          progress: 0,
          status: 'unknown',
          blocked: false,
          project_id: '',
          branch_id: '',
          labels: [],
        } as Task),
    )
    .sort(
      (a, b) =>
        (a.pause!.resume || '9999').localeCompare(b.pause!.resume || '9999') ||
        order(a.pause!.at, b.pause!.at),
    )
  const jobs = data.jobs.slice().sort((a, b) => order(a.updated_at, b.updated_at))
  const jobSeen = (j: Job) =>
    l.marks.some((m) => m.agent === jobRef(j).agent && m.session === j.id && m.seen === jobStamp(j))
  const sessionJobs = (s: Session) =>
    jobs.filter((j) => j.agent === s.agent && j.sessions.includes(s.id))
  const markOf = (s: Session) => l.marks.find((m) => m.agent === s.agent && m.session === s.id)
  const pinned = (s: Session) => !!markOf(s)?.pinned
  const seen = (s: Session) => markOf(s)?.seen === stamp(s)
  const explicit = (s: Session, t: Task) => s.agent === t.driver_agent && s.id === t.session_ref
  const manual = new Map<string, Set<Session>>()
  for (const link of l.links) {
    const s = bySession.get(sessionKey({ agent: link.agent, id: link.session }))
    if (!s) continue
    const refs = manual.get(link.task) || new Set<Session>()
    refs.add(s)
    manual.set(link.task, refs)
  }
  const taskSessions = (t: Task) => {
    const refs = new Set(manual.get(t.id))
    if (t.driver_agent && t.session_ref) {
      const s = bySession.get(sessionKey({ agent: t.driver_agent, id: t.session_ref }))
      if (s) refs.add(s)
    }
    return [...refs].sort((a, b) => order(a.updated_at, b.updated_at))
  }
  const linked = (s: Session, t: Task) =>
    explicit(s, t) || taskSessions(t).some((ref) => ref.agent === s.agent && ref.id === s.id)
  const grouped = new Map<string, Task[]>()
  for (const t of recent) {
    for (const s of taskSessions(t)) {
      const key = sessionKey(s)
      const rows = grouped.get(key) || []
      rows.push(t)
      grouped.set(key, rows)
    }
  }
  const sessionTasks = (s: Session) => grouped.get(sessionKey(s)) || []
  for (const s of sessions) {
    const rows = sessionTasks(s)
    const orders = topics.get(s)
    // A local status change or an old blocked checklist must not become the
    // subject of a newer request. Ranks only have meaning within one thread.
    const rank = (t: Task) => orders?.get(t.id) || 0
    rows.sort((a, b) => rank(b) - rank(a) || Number(!!a.found) - Number(!!b.found))
    let latest = rows.find((t) => rank(t) > 0)
    if (!latest) {
      // Feeds that supply no user-turn order can still report distinct tasks
      // with real timestamps. Ignore manually linked work from other sessions.
      const timed = rows
        .filter(
          (t) =>
            explicit(s, t) &&
            !t.found?.key.startsWith('session-title') &&
            Number.isFinite(Date.parse(t.updated_at)),
        )
        .sort((a, b) => order(a.updated_at, b.updated_at))
      if (timed.length > 1 && order(timed[0].updated_at, timed[1].updated_at) < 0) {
        latest = timed[0]
        rows.splice(rows.indexOf(latest), 1)
        rows.unshift(latest)
      }
    }
    if (latest) {
      s.topic = latest.title.trim()
      s.topicTask = latest.id
      s.multipleTopics = orders ? new Set(orders.values()).size > 1 : true
    }
  }
  const taskAgent = (t: Task) => t.driver_agent || l.links.find((m) => m.task === t.id)?.agent
  const inAgent = (t: Task, id: string) =>
    !id || t.driver_agent === id || l.links.some((m) => m.task === t.id && m.agent === id)
  const agentName = (id?: string) => nameOf(agents, id)
  const projectName = (id: string) => h.projects.find((p) => p.id === id)?.name
  const sessionMatch = (s: Session, q: string) =>
    matches(
      q,
      s.title,
      s.workspace,
      s.detail,
      s.id,
      s.agent,
      agentName(s.agent),
      ...sessionTasks(s).map((t) => t.title),
      ...sessionJobs(s).map((j) => j.name),
    )
  const taskMatch = (t: Task, q: string) => {
    const agent = taskAgent(t)
    return matches(
      q,
      t.title,
      t.summary,
      t.next_action,
      t.id,
      t.blocked_reason,
      t.found?.source,
      agent,
      agentName(agent),
      projectName(t.project_id),
      ...t.labels,
    )
  }
  const docMatch = (d: Doc, q: string) =>
    matches(q, d.title, d.rel_path, d.workspace, d.content, d.source_id, agentName(d.source_id))
  const alerts: Alert[] = []
  for (const j of jobs) {
    if ((j.status === 'blocked' || j.last?.ok === false) && !jobSeen(j)) {
      alerts.push({
        key: 'j' + j.id,
        kind: jobStatus(j),
        rank: 0,
        what: j.name,
        why: jobMode(j) + ' · ' + (j.last?.at ? '最近执行 ' + time(j.last.at) : '尚无执行记录'),
        agent: j.agent,
        date: j.updated_at,
        panel: { type: 'job', id: j.id },
      })
    }
  }
  for (const t of recent) {
    const overdue =
      t.status !== 'done' &&
      t.due &&
      /^\d{4}-\d\d-\d\d$/.test(t.due) &&
      +new Date(t.due + 'T23:59:59') < Date.now()
    if (t.blocked || t.status === 'review' || overdue) {
      alerts.push({
        key: 't' + t.id,
        kind: t.blocked ? '已阻塞' : t.status === 'review' ? '待验收' : '已逾期',
        rank: t.blocked ? 0 : 2,
        what: t.title,
        why: t.blocked_reason || t.next_action || t.summary || t.due || '',
        agent: taskAgent(t),
        date: t.updated_at,
        panel: { type: 'task', id: t.id },
      })
    }
  }
  for (const s of sessions) {
    const finished = pinned(s) && s.state === 'done'
    if ((s.state === 'waiting' || s.state === 'failed' || finished) && !seen(s))
      alerts.push({
        key: 's' + sessionKey(s),
        kind: stateNames[s.state],
        what: itemTitle(s),
        why: s.detail,
        agent: s.agent,
        date: s.updated_at,
        panel: sessionPanel(s),
        rank: finished ? 4 : 1,
      })
  }
  for (const m of h.inbox)
    alerts.push({
      key: 'i' + m.id,
      kind: inboxNames[m.kind],
      what: m.title,
      why: m.summary,
      agent: m.agent_id,
      date: m.created_at,
      panel: { type: 'inbox', id: m.id },
      rank: 3,
    })
  for (const t of paused) {
    const r = t.pause!
    if (r.resume && +new Date(r.resume + 'T00:00:00') <= Date.now() && t.status !== 'done') {
      alerts.push({
        key: 'resume' + t.id,
        kind: '到期接续',
        rank: 1,
        what: t.title,
        why: r.note || '已到计划继续的日期',
        agent: r.agent,
        date: r.resume + 'T00:00:00',
        panel: { type: 'pause', id: t.id },
      })
    }
  }
  const upkeep = collectUpkeep(l.upkeep || [], docs, jobs, recent)
  for (const u of upkeep) {
    const due = reviewDue(u)
    if (due && due <= localDay())
      alerts.push({
        key: 'upkeep:' + u.id,
        kind: '维护复核',
        what: u.title,
        why: [u.owner, '每 ' + u.days + ' 天复核', u.last ? '上次 ' + u.last : '等待首次人工复核']
          .filter(Boolean)
          .join(' · '),
        date: due + 'T00:00:00',
        rank: 1,
        agent: u.agent,
        panel: { type: 'upkeep', id: u.id },
      })
  }
  alerts.sort((a, b) => a.rank - b.rank || order(a.date, b.date))
  return {
    upkeep,
    data,
    found,
    hidden,
    jobs,
    jobSeen,
    sessionJobs,
    h,
    agents,
    sessions,
    docs,
    recent,
    paused,
    alerts,
    markOf,
    pinned,
    seen,
    explicit,
    linked,
    taskSessions,
    sessionTasks,
    taskAgent,
    inAgent,
    agentName,
    projectName,
    sessionMatch,
    taskMatch,
    docMatch,
  }
}
const key = document.querySelector<HTMLMetaElement>('meta[name=desk]')!.content
export async function request<T = Record<string, unknown>>(
  op: string,
  p: unknown = {},
): Promise<T> {
  const res = await fetch('/desk/' + op, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', 'X-Trellis': key },
    body: JSON.stringify(p),
    signal: AbortSignal.timeout(op === 'manager-ask' ? 105000 : 30000),
  })
  const result = await res.json().catch(() => {
    throw Error('桌面服务没有响应，请重新启动 Trellis')
  })
  if (!res.ok) throw Error(result.error || '请求未成功')
  return result
}
export type Desk = ReturnType<typeof index> & {
  scope: string
  page: Page
  artifactFilter?: ArtifactFilter
  go: (page: Page, agent?: string, filter?: ArtifactFilter) => void
  open: (p: Panel) => void
  close: () => void
  back: () => void
  toast: (msg: string) => void
  busy: boolean
  save: (op: string, p: unknown, msg?: string, after?: () => void) => Promise<boolean>
  sync: () => Promise<void>
  synced: string
  failure: string
}
export const Context = createContext<Desk>(null!)
export const useDesk = () => useContext(Context)
export async function copy(text: string, toast: (s: string) => void) {
  try {
    await navigator.clipboard.writeText(text)
    toast('已复制到剪贴板')
  } catch {
    toast('复制失败，请选中文字手动复制')
  }
}
