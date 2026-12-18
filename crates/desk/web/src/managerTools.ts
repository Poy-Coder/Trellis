import type { Brief, Source } from './brief'
import {
  type Alert,
  type Desk,
  type Doc,
  type Panel,
  type Session,
  type Task,
  jobMode,
  jobStatus,
  lanes,
  matches,
  prio,
  sessionKey,
  sessionPanel,
  single,
  stateNames,
  time,
} from './store'

export type ToolName =
  | 'list_tasks'
  | 'list_sessions'
  | 'search_memory'
  | 'analyze_progress'
  | 'build_report'
  | 'locate_session'
  | 'propose_task_change'
export type ToolCall = { name: ToolName; args: Record<string, unknown> }

const day = 86_400_000
const open = (t: Task) => ['todo', 'doing', 'review'].includes(t.status)
const count = <T>(list: T[], test: (item: T) => boolean) => list.filter(test).length

function text(value: unknown): string {
  if (value == null) return ''
  if (typeof value !== 'string') throw Error('查询词和 Agent 参数应为文本。')
  return value.trim()
}
function option(value: unknown, choices: string[], fallback = 'all') {
  const arg = text(value) || fallback
  if (!choices.includes(arg)) throw Error('不支持该筛选条件，请检查查询参数。')
  return arg
}
function number(value: unknown, max: number, fallback: number) {
  if (value == null) return fallback
  if (typeof value !== 'number' || !Number.isInteger(value)) throw Error('条数和天数应为整数。')
  return Math.max(1, Math.min(max, value))
}

function owner(d: Desk, scope: string, requested: string) {
  const invalid = () => Error('无法在当前范围内唯一识别该 Agent，请检查名称或调整助手范围。')
  if (scope && d.scope && scope !== d.scope) throw invalid()
  const boundary = scope || d.scope || ''
  const visible = d.agents.filter((a) => !boundary || a.id === boundary)
  if (boundary && !visible.length) throw invalid()
  if (!requested) return boundary
  const name = requested.toLowerCase()
  const ids = visible.filter((a) => a.id.toLowerCase() === name)
  const candidates = ids.length ? ids : visible.filter((a) => a.name.trim().toLowerCase() === name)
  if (candidates.length !== 1) throw invalid()
  return candidates[0].id
}

// The local panel references retain their opaque keys. Never serialize them
// for a model, and remove paths or identifiers pasted into ordinary prose.
function formatter(d: Desk) {
  const ids = new Set(d.recent.map((t) => t.id))
  for (const t of d.recent) if (t.found) ids.add(t.found.key)
  for (const s of d.sessions) ids.add(s.id)
  const clip = (s: string, size: number) =>
    s.length > size ? s.slice(0, size - 1).replace(/[\uD800-\uDBFF]$/, '') + '…' : s
  function clean(raw: string, size = 180, term = '') {
    if (!raw || ids.has(raw)) return ''
    const value = single(
      raw
        .replace(/auto:\[[^\r\n]*?\]/gi, '〔标识〕')
        .replace(
          /(?:\b(?:https?|file):\/\/|[a-z]:[\\/]|\\|\/(?![\d\s]))[^\r\n，。；！？、|]*/gi,
          '〔路径〕',
        )
        .replace(/\b[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}\b/gi, '〔标识〕')
        .replace(/[\w@.-]+/g, (token) => (ids.has(token) ? '〔标识〕' : token))
        .replace(/\[(\d+)\]/g, '（$1）'),
    )
    const pos = term ? value.toLowerCase().indexOf(term.toLowerCase()) : -1
    const start = Math.max(0, pos - 35)
    return clip(start ? '…' + value.slice(start) : value, size)
  }
  return { clean, clip }
}

/** Pure queries on one Desk snapshot. Navigation and mutations require a
 * separate user action and are never invoked by the query itself. */
export function runTool(d: Desk, scope: string, call: ToolCall): Brief {
  if (call.name === 'propose_task_change') throw Error('任务调整需要单独确认。')
  const { name, args } = call
  if (!args || typeof args !== 'object' || Array.isArray(args)) throw Error('查询参数无效。')
  const agent = owner(d, scope, text(args.agent))
  const within = (id?: string) => !agent || id === agent
  const query = text(args.query)
  if (name === 'locate_session' && !query) throw Error('请指定任务名、会话名或会话编号。')
  const limit = number(args.limit, 12, 12)
  const period = option(
    args.period,
    ['all', 'today', 'week'],
    name === 'build_report' ? 'today' : 'all',
  )
  const now = new Date()
  const start = new Date(now)
  start.setHours(0, 0, 0, 0)
  if (period === 'week') start.setDate(start.getDate() - ((start.getDay() + 6) % 7))
  const inRange = (stamp: string) =>
    period === 'all' || (Date.parse(stamp) >= +start && Date.parse(stamp) <= +now)

  const { clean, clip } = formatter(d)
  const range = period === 'today' ? ' · 今日更新' : period === 'week' ? ' · 本周更新' : ''
  const caption = (agent ? clean(d.agentName(agent), 48) || '所选 Agent' : '全部 Agent') + range
  const jump = (s: Session): Panel => ({ ...sessionPanel(s), type: 'locate' })
  const oneSession = (t: Task) => {
    const links = d.taskSessions(t).filter((s) => within(s.agent))
    return links.length === 1 ? jump(links[0]) : undefined
  }
  const taskDetail = (t: Task) => {
    const labels = t.labels.map((v) => v.trim()).filter(Boolean)
    // Extracted tasks inherit the board's default display priority, not a
    // priority reported by the client.
    const priority = t.found
      ? d.data?.local.meta?.[t.id]
        ? '本地优先级 ' + prio[t.priority]
        : '优先级未上报'
      : prio[t.priority]
        ? prio[t.priority] + '优先级'
        : '优先级未上报'
    return clean(
      [
        priority,
        t.pause ? '已暂存 ' + (t.pause.resume || '日期待定') + ' ' + t.pause.note : '',
        labels.length ? '标签 ' + labels.join('、') : '',
        t.blocked_reason,
        t.next_action,
        t.summary !== t.title ? t.summary : '',
        t.due && '截止 ' + t.due,
      ]
        .filter(Boolean)
        .join(' · '),
    )
  }
  const taskSource = (t: Task): Source => ({
    panel: { type: 'task', id: t.id },
    session: oneSession(t),
    agent: d.taskAgent(t),
    at: t.updated_at,
    title: clean(t.title, 96) || '未命名任务',
    label: (t.blocked ? '已阻塞 · ' : '') + lanes[t.status] + (t.localState ? ' · 本地标记' : ''),
    detail: taskDetail(t),
  })
  const sessionSource = (s: Session): Source => ({
    panel: sessionPanel(s),
    session: jump(s),
    agent: s.agent,
    at: s.updated_at,
    title: clean(s.topic || s.title, 96) || '未命名会话',
    label: '会话 · ' + stateNames[s.state],
    detail: clean(s.detail),
  })
  const memorySource = (m: Doc): Source => ({
    panel: { type: 'memory', id: m.id },
    agent: m.source_id,
    at: m.captured_at,
    title: clean(m.title, 96) || '记忆',
    label: '记忆',
    detail: name === 'search_memory' ? clean(m.content, 180, query) : '',
  })
  const alertSource = (a: Alert): Source => {
    const task = a.panel.type === 'task' && d.recent.find((t) => t.id === a.panel.id)
    return {
      panel: a.panel,
      session:
        a.panel.type === 'session'
          ? { ...a.panel, type: 'locate' }
          : task
            ? oneSession(task)
            : undefined,
      agent: a.agent,
      at: a.date,
      title: clean(a.what, 96) || '待处理事项',
      label: clean(a.kind, 32),
      detail: clean(a.why),
    }
  }
  function result(message: string, total: number, items: Source[]): Brief {
    const summary =
      caption + '　' + message + (total > items.length ? '\n列出前 ' + items.length + ' 条。' : '')
    const context = [
      time(now.toISOString()),
      summary,
      ...items.map((row, i) => {
        const when = Number.isFinite(Date.parse(row.at)) ? time(row.at) : ''
        return clip(
          '[' +
            (i + 1) +
            '] ' +
            [clean(d.agentName(row.agent), 48), row.label, row.title, when, row.detail]
              .filter(Boolean)
              .join(' · '),
          180,
        )
      }),
    ]
      .join('\n')
      .slice(0, 8000)
    return { summary, items, context }
  }

  // Avoid sessionMatch/inAgent: the general UI search includes linked tasks
  // owned by other agents. Here, a manual link never expands the chosen scope.
  const sessions = d.sessions.filter((s) => within(s.agent) && inRange(s.updated_at))
  if (name === 'locate_session') {
    const linked = new Set<string>()
    for (const t of d.recent) {
      if (!within(d.taskAgent(t)) || !matches(query, t.title)) continue
      for (const s of d.taskSessions(t)) if (within(s.agent)) linked.add(sessionKey(s))
    }
    const exact = (s: Session) =>
      [s.id, s.title, s.topic].some((v) => v?.toLowerCase() === query.toLowerCase())
    const found = sessions
      .filter((s) => matches(query, s.topic, s.title, s.id) || linked.has(sessionKey(s)))
      .sort((a, b) => Number(exact(b)) - Number(exact(a)))
    return result(
      '匹配到 ' +
        found.length +
        ' 个会话。' +
        (found.length ? '点引用查看详情，点箭头定位原会话。' : '可尝试会话标题或编号。'),
      found.length,
      found.slice(0, limit).map(sessionSource),
    )
  }
  const conversations = sessions.filter((s) => matches(query, s.topic, s.title, s.detail, s.id))
  if (name === 'list_sessions') {
    const status = option(args.status, ['all', ...Object.keys(stateNames)])
    const rows = conversations.filter((s) => status === 'all' || s.state === status)
    const breakdown = Object.entries(stateNames)
      .map(([state, label]) => {
        const n = count(rows, (s) => s.state === state)
        return n ? label + ' ' + n : ''
      })
      .filter(Boolean)
    return result(
      '共 ' +
        rows.length +
        ' 个会话。' +
        (breakdown.length ? breakdown.join('、') + '。' : '') +
        (rows.some((s) => s.state === 'done') ? '本轮结束不能说明任务完成。' : ''),
      rows.length,
      rows.slice(0, limit).map(sessionSource),
    )
  }
  const memories = () =>
    d.docs.filter(
      (m) => within(m.source_id) && inRange(m.captured_at) && matches(query, m.title, m.content),
    )
  if (name === 'search_memory') {
    const rows = memories()
    return result(
      '找到 ' + rows.length + ' 条记忆。' + (rows.length ? '点引用查看原文。' : ''),
      rows.length,
      rows.slice(0, limit).map(memorySource),
    )
  }

  const tasks = d.recent.filter(
    (t) =>
      within(d.taskAgent(t)) &&
      inRange(t.updated_at) &&
      matches(query, t.title, t.summary, t.next_action, t.blocked_reason, ...t.labels),
  )
  if (name === 'list_tasks') {
    if (option(args.kind, ['tasks', 'plans'], 'tasks') === 'plans') {
      const list = d.jobs.filter(
        (j) => within(j.agent) && inRange(j.updated_at) && matches(query, j.name),
      )
      return result(
        '客户端计划共 ' + list.length + ' 项。启用状态与上次执行结果分别统计。',
        list.length,
        list.slice(0, limit).map((j) => ({
          panel: { type: 'job', id: j.id },
          agent: j.agent,
          at: j.updated_at,
          title: clean(j.name, 96),
          label: jobStatus(j),
          detail:
            jobMode(j) +
            ' · ' +
            (j.last
              ? '上次执行' + (j.last.ok ? '成功' : '失败') + ' ' + time(j.last.at)
              : '暂无执行记录'),
        })),
      )
    }
    const status = option(args.status, ['all', 'open', 'blocked', 'paused', ...Object.keys(lanes)])
    const rows = tasks.filter(
      (t) =>
        status === 'all' ||
        (status === 'paused'
          ? !!t.pause
          : status === 'blocked'
            ? t.blocked
            : status === 'open'
              ? open(t)
              : t.status === status),
    )
    const label =
      status === 'paused'
        ? '已暂存'
        : status === 'all'
          ? ''
          : status === 'open'
            ? '未完成'
            : status === 'blocked'
              ? '受阻'
              : lanes[status]
    const pending = count(rows, (t) => t.status === 'unsure')
    const blocked = count(rows, (t) => t.blocked)
    const summary =
      status === 'unsure'
        ? '待确认请求共 ' + pending + ' 条。'
        : label +
          '任务共 ' +
          (rows.length - pending) +
          ' 项。' +
          (pending ? '另有 ' + pending + ' 条待确认请求。' : '') +
          (blocked && status !== 'blocked' ? '其中 ' + blocked + ' 项受阻。' : '')
    return result(summary, rows.length, rows.slice(0, limit).map(taskSource))
  }
  if (name !== 'analyze_progress' && name !== 'build_report') throw Error('未识别的查询工具。')
  const focus =
    name === 'analyze_progress'
      ? option(args.focus, ['all', 'attention', 'stale', 'duplicates'])
      : 'all'
  const days = number(args.days, 365, 3)
  const stale = tasks.filter((t) => open(t) && +now - Date.parse(t.updated_at) >= days * day)
  if (focus === 'stale') {
    stale.sort((a, b) => Date.parse(a.updated_at) - Date.parse(b.updated_at))
    return result(
      '至少 ' +
        days +
        ' 天未更新的未完成任务有 ' +
        stale.length +
        ' 项。' +
        (stale.length ? '按停滞时间从长到短列出，建议先核对来源会话。' : ''),
      stale.length,
      stale.slice(0, limit).map(taskSource),
    )
  }
  if (focus === 'duplicates') {
    const groups = new Map<string, Task[]>()
    for (const t of tasks) {
      const key = t.title.normalize('NFKC').toLowerCase().replace(/\s+/g, '')
      if (!key) continue
      const group = groups.get(key) || []
      group.push(t)
      groups.set(key, group)
    }
    const repeated = [...groups.values()].filter((group) => group.length > 1)
    const rows = repeated.flatMap((group, i) => group.map((t) => ({ t, n: i + 1 })))
    return result(
      '发现 ' +
        repeated.length +
        ' 组同名记录，共 ' +
        rows.length +
        ' 条。' +
        (rows.length ? '仅按标题比对，合并前请核实来源和目标。' : ''),
      rows.length,
      rows.slice(0, limit).map(({ t, n }) => {
        const row = taskSource(t)
        return { ...row, label: '同名组 ' + n + ' · ' + row.label }
      }),
    )
  }
  const alerts = d.alerts.filter(
    (a) => within(a.agent) && inRange(a.date) && matches(query, a.what, a.why, a.kind),
  )
  if (focus === 'attention') {
    const kinds = [...new Set(alerts.map((a) => a.kind))]
    const details = kinds.map(
      (kind) => clean(kind, 32) + ' ' + count(alerts, (a) => a.kind === kind),
    )
    return result(
      '有 ' +
        alerts.length +
        ' 条待处理提醒。' +
        (details.length ? details.join('、') + '。建议先看高优先级提醒。' : ''),
      alerts.length,
      alerts.slice(0, limit).map(alertSource),
    )
  }

  const total = (status: string) => count(tasks, (t) => t.status === status)
  const pending = total('unsure')
  const active = count(conversations, (s) => s.state === 'active')
  const blocked = count(tasks, (t) => t.blocked)
  const docs = name === 'build_report' ? memories() : []
  const digest = (label: string, entries: Task[]) =>
    entries.length
      ? label +
        '　' +
        entries
          .slice(0, 3)
          .map((t) => clean(t.title, 45))
          .join('、') +
        (entries.length > 3 ? ' 等 ' + entries.length + ' 项' : '')
      : ''
  const groups = d.agents
    .filter((a) => within(a.id))
    .map((a) => {
      const group = tasks.filter((t) => d.taskAgent(t) === a.id && t.status !== 'unsure')
      const running = conversations.filter((s) => s.agent === a.id && s.state === 'active').length
      return group.length || running
        ? clean(a.name, 40) +
            ' · ' +
            group.filter((t) => t.status === 'doing').length +
            ' 项进行中，' +
            group.filter((t) => t.status === 'done').length +
            ' 项已完成，' +
            running +
            ' 个会话执行中'
        : ''
    })
    .filter(Boolean)
    .slice(0, 8)
  const message = [
    '任务共 ' +
      (tasks.length - pending) +
      ' 项，已完成 ' +
      total('done') +
      ' 项、进行中 ' +
      total('doing') +
      ' 项、待验收 ' +
      total('review') +
      ' 项、待办 ' +
      total('todo') +
      ' 项。另有 ' +
      pending +
      ' 条待确认请求。',
    '会话共 ' +
      conversations.length +
      ' 个，执行中 ' +
      active +
      ' 个。待处理提醒 ' +
      alerts.length +
      ' 条，受阻任务 ' +
      blocked +
      ' 项。' +
      (name === 'build_report' ? '记忆更新 ' + docs.length + ' 条。' : ''),
    ...(name === 'build_report'
      ? [
          digest(
            '已完成',
            tasks.filter((t) => t.status === 'done'),
          ),
          digest(
            '正在推进',
            tasks.filter((t) => t.status === 'doing' && !t.blocked),
          ),
          digest(
            '需跟进',
            tasks.filter((t) => t.blocked || t.status === 'review'),
          ),
        ]
      : !agent
        ? groups
        : []),
    (stale.length ? stale.length + ' 项未完成任务已至少 ' + days + ' 天无更新。' : '') +
      (blocked
        ? '建议先排查阻塞原因。'
        : total('review')
          ? '建议先验收已提交的任务。'
          : pending
            ? '建议核对待确认请求的实际进度。'
            : ''),
  ]
    .filter(Boolean)
    .join('\n')
  const prioritized = [
    ...tasks.filter((t) => t.blocked || t.status === 'review'),
    ...tasks.filter((t) => !t.blocked && t.status !== 'review'),
  ]
  const items = prioritized.slice(0, limit).map(taskSource)
  items.push(...conversations.slice(0, limit - items.length).map(sessionSource))
  items.push(...docs.slice(0, limit - items.length).map(memorySource))
  return result(message, tasks.length + conversations.length + docs.length, items)
}
