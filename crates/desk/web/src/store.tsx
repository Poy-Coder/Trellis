import { createContext, useContext } from 'react'
import { buildCapabilities, type Inventory, type Order } from './capabilityModel'
import { buildPlan, type Timer } from './attention'
import { watchRun } from './followThrough'
import { roundLabel } from './workSignals'
import { attachWork, type WorkSignal, type Round } from './workSignals'
import { questionStamp, waitingOnUser } from './waiting'
import { findMirrors } from './mirrors'
import { requestTime } from './evidence'
import { buildProjects, projectSignals, type Tracking } from './projectModel'
import {
  combineMirrors,
  newActions,
  reconcile,
  type Activity,
  type Observation,
} from './autoReview'
import {
  type Upkeep,
  type UpkeepRef,
  collectUpkeep,
  reviewDue,
  localDay,
  stable,
} from './upkeepModel'
import {
  memoryWork,
  reviewedWork,
  sessionWork,
  type Continuation,
  type ReviewItem,
  type MemoryClosure,
} from './continuation'
export type Agent = { id: string; name: string; kind: string; last_seen?: string }
export type Session = {
  desk_thread?: string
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
  question_id?: string
  shared_sdk?: boolean
}
export type Task = {
  work?: Round
  desk_ref?: string
  retired?: { event: Observation; reason: string }
  proof?: Observation
  corroboration?: Observation[]
  otherOrigins?: import('./continuation').ReviewItem[]
  conflict?: [Observation, Observation]
  constraints?: string[]
  policySources?: { agent?: string; session?: string; task?: string; at: string }[]
  hold?: string
  afterTest?: { id: string; at: number; requested: number }
  receiptAt?: string
  fileUpdate?: Observation
  receipt?: string
  pause?: PauseRecord
  missing?: boolean
  found?: Extracted
  continuation?: Continuation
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
  desk_ref?: string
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
  flags?: {line:number;reason:string}[]
  task?: string
  task_ids?: string[]
  excerpt?: string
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
const timedJob = (j: Job) => [j.updated_at, j.status, j.last?.at, j.last?.ok].join('|')
const failedRun = (j: Job) =>
  j.status !== 'blocked' && j.last?.ok === false && !!j.last.at && !!j.last.session
export const jobStamp = (j: Job) =>
  failedRun(j)
    ? 'run:' + stable(JSON.stringify([j.status, j.last?.at, j.last?.session]))
    : timedJob(j)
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
  rule_docs?: Doc[]
  checks_partial?: boolean
  work_signals?: Record<string, WorkSignal[]>
  windows?: { offer: boolean; recording: boolean; previous?: { pid: number; utc: string } | null }
  capabilities?: Inventory | null
  activity?: Activity | null
  review?: {
    as_of: string
    checked_through?: string
    items: ReviewItem[]
    receipts?: Record<string, string>
    rechecks?: Record<string, string>
    receipt_dates?: Record<string, string>
    receipt_times?: Record<string, string>
  } | null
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
    capability_orders?: Order[]
    work_orders?: import('./orderDelivery').WorkOrder[]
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
    tracking?: Tracking
    reminders?: Timer[]
    focus?: Timer[]
    upkeep?: Upkeep[]
    kept_files?: string[]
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
  versions?: boolean
  upkeep?: string
  memory?: string
  task?: string
  agent?: string
  session?: string
  query?: string
  source?: string
}
export type Panel = {
  capability?: string
  decision?: boolean
  confirmStatus?: string
  ref?: UpkeepRef
  task?: string
  type:
    | 'capability'
    | 'order'
    | 'track'
    | 'thread'
    | 'checkpoint'
    | 'reply'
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
  | 'capabilities'
  | 'projects'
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
  capabilities: '技能与插件',
  projects: '项目跟进',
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
const timedStamp = (s: Session) => s.updated_at + '|' + s.state
export const stamp = (s: Session) =>
  s.state === 'waiting' ? 'question:' + questionStamp(s) : timedStamp(s)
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
  incident?: string
  followUp?: string
  reasonKey?: string
  historical?: boolean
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
  let found: Task[] = []
  const hidden: Task[] = []
  for (const x of data.extracted) {
    const s = bySession.get(sessionKey({ agent: x.agent, id: x.session }))
    if (!s) continue
    const existing = h.tasks.find(
      (t) =>
        t.title.trim() === x.title &&
        !(
          t.status === 'done' &&
          (/:r[0-9a-f]{16}$/i.test(x.key) || Date.parse(x.updated_at) > Date.parse(t.updated_at))
        ) &&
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
    const review = data.review
    let receipt: string | undefined, recheck: string | undefined, receiptAt: string | undefined
    if (
      review &&
      !localState &&
      !l.pauses?.[id] &&
      !x.blocked &&
      Number.isFinite(Date.parse(x.updated_at)) &&
      localDay(new Date(x.updated_at)) <= review.as_of
    ) {
      const ref = [x.agent, x.session, x.key, x.title]
      // For an explicit checklist step also lock the decision to the exact
      // source status and edit time. Any later revision wins automatically.
      if (!x.status || x.status === 'unsure') {
        const signature = stable(JSON.stringify(ref))
        const cutoff = review.receipt_dates?.[signature] || review.as_of
        // A legacy day alone cannot order two identical requests on the same day.
        const at = review.receipt_times?.[signature]
        const inScope = at
          ? Date.parse(x.updated_at) <= Date.parse(at)
          : localDay(new Date(x.updated_at)) < cutoff
        if (inScope && localDay(new Date(x.updated_at)) <= cutoff) {
          receipt = review.receipts?.[signature]
          receiptAt = receipt ? at : undefined
        }
      } else if (x.status === 'todo' || x.status === 'doing') {
        const signature = stable(JSON.stringify([...ref, x.status, x.updated_at]))
        receipt = review.receipts?.[signature]
        recheck = review.rechecks?.[signature]
      }
    }
    const reviewed = receipt ? 'done' : recheck ? 'unsure' : ''
    const status = (localState !== 'hidden' && localState) || reviewed || x.status || 'unsure'
    const task: Task = {
      receipt,
      receiptAt,
      next_action: recheck,
      id,
      title: x.title,
      driver_agent: x.agent,
      session_ref: x.session,
      project_id: '',
      branch_id: '',
      summary: '',
      priority: l.meta?.[id]?.priority || 'medium',
      progress: status === 'done' ? 100 : 0,
      status,
      updated_at: x.updated_at,
      blocked: x.blocked && !localState,
      labels: l.meta?.[id]?.labels || [],
      found: reviewed ? { ...x, source: recheck || '历史复盘', status } : x,
      localState,
    }
    ;(localState === 'hidden' ? hidden : found).push(task)
  }
  // Resolve clear next actions even when the client has no open checklist.
  // Leave all manual decisions and all reported task states intact.
  const occupied = new Set<string>()
  const known = [...h.tasks, ...found, ...hidden]
  const knownIds = new Set<string>()
  const perSession = new Map<string, Task[]>()
  const perAgent = new Map<string, Task[]>()
  function track(t: Task) {
    const agent = t.driver_agent || ''
    const id = JSON.stringify([agent, t.session_ref])
    knownIds.add(t.id)
    if (!perSession.has(id)) perSession.set(id, [])
    perSession.get(id)!.push(t)
    if (!perAgent.has(agent)) perAgent.set(agent, [])
    perAgent.get(agent)!.push(t)
  }
  for (const t of known) {
    track(t)
    if (t.session_ref) occupied.add(sessionKey({ agent: t.driver_agent || '', id: t.session_ref }))
  }
  for (const link of l.links) occupied.add(sessionKey({ agent: link.agent, id: link.session }))
  function include(x: Continuation) {
    const id = 'auto:' + JSON.stringify([x.agent, x.memory || x.review ? '' : x.session, x.key])
    if (
      knownIds.has(id) ||
      (x.session
        ? perSession.get(JSON.stringify([x.agent, x.session]))
        : perAgent.get(x.agent)
      )?.some(
        (t) =>
          t.driver_agent === x.agent &&
          !(x.topic_order && t.found?.topic_order && requestTime(x) !== requestTime(t.found)) &&
          (!x.session || t.session_ref === x.session) &&
          (!t.continuation?.memory ||
            (t.continuation.memory.workspace === x.memory?.workspace &&
              t.continuation.memory.path === x.memory?.path)) &&
          (t.title === x.title ||
            t.title === x.next ||
            (x.next.length > 7 && t.title.includes(x.next))),
      )
    )
      return
    const localState = l.flags[id]
    const status = (localState !== 'hidden' && localState) || x.status
    const task: Task = {
      id,
      title: x.title,
      summary: x.source,
      next_action: x.next,
      driver_agent: x.agent,
      session_ref: x.session || undefined,
      project_id: '',
      branch_id: '',
      priority: l.meta?.[id]?.priority || 'medium',
      progress: status === 'done' ? 100 : 0,
      status,
      updated_at: x.updated_at,
      blocked: false,
      labels: l.meta?.[id]?.labels || [],
      found: x,
      continuation: x,
      localState,
    }
    ;(localState === 'hidden' ? hidden : found).push(task)
    track(task)
    known.push(task)
    return task
  }
  for (const s of sessions) {
    const x = sessionWork(s)
    if (!x) continue
    if (!occupied.has(sessionKey(s))) include(x)
    else {
      const linked = perSession.get(JSON.stringify([s.agent, s.id])) || []
      const t = linked[0]
      if (linked.length === 1 && t.found && !t.localState && t.status === 'unsure') {
        t.status = 'todo'
        t.next_action = x.next
        t.continuation = x
      }
    }
  }
  const memoryHistory: MemoryClosure[] = []
  const hints = docs.flatMap((doc) => memoryWork(doc, memoryHistory))
  const covered = new Set<string>()
  const closedMemory = new Set(
    memoryHistory.map(({ step }) => JSON.stringify([step.agent, step.key])),
  )
  for (const item of data.review?.items || []) {
    const id = 'auto:' + JSON.stringify([item.agent, '', item.key])
    if (closedMemory.has(JSON.stringify([item.agent, item.key])) && !l.flags[id] && !l.pauses?.[id])
      continue
    const x = reviewedWork(item, docs, hints)
    if (!x) continue
    const t = include(x)
    if (!t) continue
    for (const key of item.covers) {
      const id = 'auto:' + JSON.stringify([item.agent, '', key])
      // A separate manual decision makes the subtask independently actionable.
      if (!l.flags[id] && !l.pauses?.[id] && !l.meta?.[id] && !l.links.some((r) => r.task === id))
        covered.add(id)
    }
  }
  for (const x of newActions(data, docs, hints, known)) include(x)
  for (const x of hints) {
    if (!covered.has('auto:' + JSON.stringify([x.agent, '', x.key]))) include(x)
  }
  found = combineMirrors(data, found)
  reconcile(data, found)
  const retiredWork = found.filter((t) => t.retired)
  found = found.filter((t) => !t.retired)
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
  const sessionJobs = (s: Session) =>
    jobs.filter((j) => j.agent === s.agent && j.sessions.includes(s.id))
  const markOf = (s: Session) => l.marks.find((m) => m.agent === s.agent && m.session === s.id)
  const pinned = (s: Session) => !!markOf(s)?.pinned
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
    for (const proof of [
      ...(t.otherOrigins || []),
      ...(t.corroboration || []),
      ...(t.conflict || (t.proof ? [t.proof] : [])),
    ]) {
      if (!proof.agent || !proof.session) continue
      const source = bySession.get(sessionKey({ agent: proof.agent, id: proof.session }))
      if (source) refs.add(source)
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
            !t.continuation &&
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
  const { duplicates, counterparts, incidents } = findMirrors(data, sessions, [
    ...recent,
    ...hidden,
  ])
  const overview = recent.filter((t) => !duplicates.has(t.id))
  type Endpoint = Session | Job
  const ref = (x: Endpoint) => ('mode' in x ? jobRef(x) : refOf(x))
  const version = (x: Endpoint) => ('mode' in x ? jobStamp(x) : stamp(x))
  const saved = (x: Endpoint) => {
    const r = ref(x)
    return l.marks.find((m) => m.agent === r.agent && m.session === r.session)?.seen
  }
  const runToken = (x: Endpoint) => stable(JSON.stringify([ref(x), version(x)]))
  // One explicit read covers both exact endpoints even if one client is
  // temporarily unavailable. Restoring from either side clears the owner.
  const coveredRuns = new Map<string, ReturnType<typeof ref>>()
  for (const m of l.marks) {
    const token = m.seen?.match(/#(hint:[a-f0-9]{16})$/)?.[1]
    if (token) coveredRuns.set(token, { agent: m.agent, session: m.session })
  }
  const readOwner = (x: Endpoint) => {
    const value = saved(x)
    if (value) {
      if (value === version(x) || value.startsWith(version(x) + '#')) return ref(x)
      if ('mode' in x) {
        const [, status, at, ok, ...extra] = value.split('|')
        if (
          failedRun(x) &&
          !extra.length &&
          status === x.status &&
          at === x.last?.at &&
          ok === 'false'
        )
          return ref(x)
      } else if (value === timedStamp(x)) return ref(x)
    }
    return coveredRuns.size ? coveredRuns.get(runToken(x)) : undefined
  }
  const seen = (s: Session) => !!readOwner(s)
  const jobSeen = (j: Job) => !!readOwner(j)
  const toggleSeen = (x: Endpoint) => {
    const owner = readOwner(x)
    if (owner) return { ...owner, stamp: '' }
    const peer = incidents.get(x)?.peer
    return { ...ref(x), stamp: version(x) + (peer ? '#' + runToken(peer) : '') }
  }
  const taskAgent = (t: Task) => t.driver_agent || l.links.find((m) => m.task === t.id)?.agent
  const inAgent = (t: Task, id: string) =>
    !id ||
    t.driver_agent === id ||
    !!t.otherOrigins?.some((s) => s.agent === id) ||
    l.links.some((m) => m.task === t.id && m.agent === id)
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
      t.receipt,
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
        key: 'j' + JSON.stringify([j.agent, j.id]),
        incident: incidents.get(j)?.key,
        reasonKey: failedRun(j) ? jobStamp(j) : undefined,
        kind: jobStatus(j),
        rank: 0,
        what: j.name,
        why: jobMode(j) + ' · ' + (j.last?.at ? '最近执行 ' + time(j.last.at) : '尚无执行记录'),
        agent: j.agent,
        date: j.updated_at,
        panel: { type: 'job', id: j.id, agent: j.agent },
      })
    }
  }
  for (const t of recent) {
    const overdue =
      t.status !== 'done' &&
      t.due &&
      /^\d{4}-\d\d-\d\d$/.test(t.due) &&
      +new Date(t.due + 'T23:59:59') < Date.now()
    const asksUser = !t.pause && waitingOnUser(t) && ['todo', 'doing'].includes(t.status)
    if (
      t.status !== 'done' &&
      (t.conflict || t.blocked || t.status === 'review' || overdue || asksUser)
    ) {
      alerts.push({
        key: 't' + t.id,
        kind: t.conflict
          ? '回执冲突'
          : t.blocked
            ? '已阻塞'
            : t.status === 'review'
              ? '待验收'
              : overdue
                ? '已逾期'
                : '需要你确认',
        rank: t.blocked ? 0 : 2,
        historical: t.conflict?.every((e) => e.historical === true),
        reasonKey: t.conflict
          ? stable(JSON.stringify(t.conflict.map((e) => [e.agent, e.session, e.at, e.text])))
          : undefined,
        what: t.title,
        why: t.blocked_reason || t.next_action || t.summary || t.due || '',
        agent: taskAgent(t),
        date: t.updated_at,
        panel: { type: 'task', id: t.id },
      })
    }
  }
  const work = attachWork(data, sessions, [...recent, ...hidden])
  for (const s of sessions) {
    const r = s.agent === 'codex' ? work.latest.get(s.id) : undefined
    const watch = watchRun(s, r)
    if (
      watch?.attention &&
      r &&
      !seen(s) &&
      !work.muted.has(r) &&
      !sessionTasks(s).some((t) => t.work === r && t.blocked)
    ) {
      alerts.push({
        key: 'watch' + sessionKey(s),
        kind: watch.kind,
        reasonKey: watch.kind + ':' + r.turn + ':' + watch.at,
        what: roundLabel(r),
        why: watch.why,
        date: new Date(watch.at).toISOString(),
        agent: s.agent,
        panel: sessionPanel(s),
        rank: 1,
      })
    }
    const finished = pinned(s) && s.state === 'done'
    if ((s.state === 'waiting' || s.state === 'failed' || finished) && !seen(s))
      alerts.push({
        key: 's' + sessionKey(s),
        incident: incidents.get(s)?.key,
        kind: stateNames[s.state],
        reasonKey: s.state === 'waiting' || s.state === 'failed' ? stamp(s) : undefined,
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
  for (const o of h.work_orders || []) {
    if (o.status !== 'review' && o.status !== 'blocked') continue
    const file = o.target.goal.kind === 'artifacts'
    alerts.push({
      key: 'order:' + o.id,
      reasonKey: 'order:' + o.id + ':' + o.revision,
      kind: o.status === 'blocked' ? '工单受阻' : '工单待验收',
      what: o.target.name,
      why:
        o.status === 'blocked'
          ? '核对原端的受阻原因，再决定是否退回补充'
          : file
            ? '对照逐项回报和本机复查结果'
            : '核对原端回报与待确认的差异',
      agent: o.target.agent,
      date: o.updated_at,
      rank: 1,
      panel: { type: 'order', id: o.id },
    })
  }
  const upkeep = collectUpkeep(
    l.upkeep || [],
    docs,
    jobs,
    recent,
    sessions,
    h.projects,
    taskSessions,
    data.activity,
  )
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
  const inputs = { data, recent, upkeep, sessions, taskAgent, taskSessions, sessionTasks }
  const projects = buildProjects(inputs, alerts)
  const capabilities = buildCapabilities(inputs, projects, alerts)
  const plan = buildPlan({ ...inputs, alerts })
  return {
    work,
    capabilities,
    projects: { ...projects, ...projectSignals(projects, plan.waiting) },
    plan,
    upkeep,
    data,
    found,
    memoryHistory,
    retiredWork,
    hidden,
    jobs,
    jobSeen,
    toggleSeen,
    counterparts,
    overview,
    sessionJobs,
    h,
    agents,
    sessions,
    docs,
    recent,
    paused,
    alerts: plan.waiting.flatMap((group) => group.alerts),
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
  initialSessionState?: 'active'
  go: (page: Page, agent?: string, filter?: ArtifactFilter | 'active') => void
  open: (p: Panel) => void
  close: () => void
  back: () => void
  toast: (msg: string) => void
  busy: boolean
  mark: (task: Task, state: string, after?: () => void) => Promise<boolean>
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
    return true
  } catch {
    toast('复制失败，请选中文字手动复制')
    return false
  }
}
