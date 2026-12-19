import { independent } from './execution'
import type { Brief, Source } from './brief'
import { choices, describe, instruction, needsDecision, scopedSignals } from './attention'
import { waitLabel } from './waiting'
import { checkpoint, internal, sensitive, progressEvidence } from './recall'
import { memoryRef } from './upkeepModel'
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
    if (!raw || ids.has(raw) || sensitive.test(raw) || internal.test(raw.trim())) return ''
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

// Only available to the local "all tasks" command. The model's tool has no
// flag to opt into this list and receives the usual bounded excerpts.
export function taskOutline(d: Desk, scope: string, requested = '') {
  const agent = owner(d, scope, requested)
  const { clean } = formatter(d)
  const groups = new Map<string, string[]>()
  for (const t of agent ? d.recent : d.overview) {
    const id = d.taskAgent(t)
    if (agent && id !== agent) continue
    const key = t.status === 'unsure' ? '待确认请求' : clean(d.agentName(id), 48) || '未分配'
    const lines = groups.get(key) || []
    const status = [t.pause && '暂存', t.blocked && '阻塞', lanes[t.status]].filter(Boolean)
    const name = clean(t.title, 160) || '标题已隐藏，请在看板核对'
    const prefix = t.status === 'unsure' ? clean(d.agentName(id), 48) : status.join(' · ')
    lines.push('  - ' + prefix + '　' + name)
    groups.set(key, lines)
  }
  return [...groups]
    .sort(([a], [b]) => Number(a === '待确认请求') - Number(b === '待确认请求'))
    .map(([title, lines]) => title + '（' + lines.length + '）\n' + lines.join('\n'))
    .join('\n\n')
}

// Expand only in a local answer. The model still receives at most twelve
// short references, never this complete list or the saved project rules.
export function projectOutline(d: Desk, scope: string, requested = '', query = '') {
  const agent = owner(d, scope, requested)
  const { clean } = formatter(d)
  const byProject = new Map<string, { title: string; lines: string[] }>()
  for (const w of d.projects.items) {
    if (
      !w.active ||
      (agent && (d.taskAgent(w.task) !== agent || (w.note && w.note.source_id !== agent)))
    )
      continue
    if (!matches(query, w.action, w.task.title, w.project.solo ? '' : w.project.name)) continue
    const key = w.project.solo ? '' : w.project.id
    const group = byProject.get(key) || {
      title: key ? clean(w.project.name, 80) || '本地项目' : '单独跟进',
      lines: [],
    }
    const state = agent && w.evidence && d.taskAgent(w.evidence) !== agent ? '待落实' : w.status
    group.lines.push(
      '  - ' +
        [
          state,
          clean(d.agentName(d.taskAgent(w.task)), 40),
          clean(w.action, 200) || '打开原任务核对',
          w.rule.due && '复查 ' + w.rule.due,
        ]
          .filter(Boolean)
          .join(' · '),
    )
    byProject.set(key, group)
  }
  return [...byProject.values()]
    .map((g) => g.title + '（' + g.lines.length + '）\n' + g.lines.join('\n'))
    .join('\n\n')
}

/** Pure queries on one Desk snapshot. Navigation and mutations require a
 * separate user action and are never invoked by the query itself. */
export function runTool(d: Desk, scope: string, call: ToolCall, reference?: Panel): Brief {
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
        t.pause && within(t.pause.agent)
          ? '已暂存 ' + (t.pause.resume || '日期待定') + ' ' + t.pause.note
          : '',
        labels.length ? '标签 ' + labels.join('、') : '',
        waitLabel(t),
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
  // The materialized Hub document includes a structured envelope after
  // the approved summary. Keep that metadata out of tool matches and text.
  const memoryText = (m: Doc) =>
    m.workspace === 'Hub 收件箱' || m.task_ids?.length
      ? (m.excerpt ?? m.content.split(/\n\s*(?:\{|---)/, 1)[0])
      : m.content
  const memorySource = (m: Doc): Source => ({
    panel: { type: 'memory', id: m.id, ref: memoryRef(m) },
    agent: m.source_id,
    at: m.captured_at,
    title: clean(m.title, 96) || '记忆',
    label: '记忆',
    detail: name === 'search_memory' ? clean(memoryText(m), 180, query) : '',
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
      (m) =>
        within(m.source_id) && inRange(m.captured_at) && matches(query, m.title, memoryText(m)),
    )
  if (name === 'search_memory') {
    const rows = memories()
    return result(
      '找到 ' + rows.length + ' 条记忆。' + (rows.length ? '点引用查看原文。' : ''),
      rows.length,
      rows.slice(0, limit).map(memorySource),
    )
  }

  const tasks = (agent ? d.recent : d.overview).filter(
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
      ? option(args.focus, [
          'all',
          'attention',
          'stale',
          'duplicates',
          'next',
          'resume',
          'parallel',
          'waiting',
          'feedback',
          'projects',
          'promises',
          'intervene',
          'decisions',
        ])
      : 'all'
  if (['projects', 'promises', 'intervene', 'decisions'].includes(focus)) {
    // Rebuild the visible slice before counting projects or choosing evidence.
    // Neither a secondary link nor an inferred sibling grants read access.
    const visible = d.projects.items.filter(
      (w) =>
        w.active &&
        within(d.taskAgent(w.task)) &&
        (!w.note || within(w.note.source_id)) &&
        inRange(
          w.changed ? new Date(w.changed).toISOString() : w.note?.captured_at || w.task.updated_at,
        ) &&
        matches(query, w.task.title, w.action, w.project.solo ? '' : w.project.name),
    )
    if (focus === 'intervene' || focus === 'decisions') {
      const signals = scopedSignals(d.plan.waiting, agent).filter(
        (g) =>
          g.primary.rank !== 4 &&
          g.primary.panel.type !== 'capability' &&
          within(g.primary.agent) &&
          inRange(g.primary.date) &&
          matches(query, g.primary.what, g.primary.why, d.projects.bySignal.get(g.id)?.name),
      )
      const rows = signals.filter(
        (g) =>
          !agent ||
          !g.primary.followUp ||
          visible.some(
            (w) => w.id === g.primary.followUp && (!w.evidence || within(d.taskAgent(w.evidence))),
          ),
      )
      const decisions = rows.filter(needsDecision)
      const other = rows.filter((g) => !needsDecision(g))
      const shown = focus === 'decisions' ? decisions : [...decisions, ...other]
      const message = decisions.length
        ? '有 ' + decisions.length + ' 项明确等你回复或决定。'
        : '没有明确等你回复或决定的事项。'
      return result(
        message + (other.length ? '另有 ' + other.length + ' 项异常或提醒，可在待处理查看。' : ''),
        shown.length,
        shown.slice(0, limit).map((g) => alertSource(g.primary)),
      )
    }
    if (focus === 'projects' && query && !visible.length) {
      const past = [...d.projects.threads.values()]
        .filter((p) => !p.solo && matches(query, p.name))
        .flatMap((p) => {
          const t = p.tasks.find(
            (t) => within(d.taskAgent(t)) && inRange(t.updated_at) && t.status === 'done',
          )
          return t ? [{ ...taskSource(t), label: clean(p.name, 64) + ' · 最近完成' }] : []
        })
      if (past.length)
        return result(
          '未发现正在跟进的事项。以下为最近的完成记录。',
          past.length,
          past.slice(0, limit),
        )
      const conversations = [...d.projects.threads.values()]
        .filter((p) => !p.solo && matches(query, p.name))
        .flatMap((p) => p.sessions.filter((s) => within(s.agent) && inRange(s.updated_at)))
      if (conversations.length)
        return result(
          '未发现正在跟进的事项。请核对项目会话。',
          conversations.length,
          conversations.slice(0, limit).map(sessionSource),
        )
    }
    const distinct = new Set(visible.filter((w) => !w.project.solo).map((w) => w.project.id))
    const alone = visible.filter((w) => w.project.solo).length
    const seen = new Set<string>()
    const rows = visible.filter((w) => {
      if (focus !== 'projects' || w.project.solo) return true
      if (seen.has(w.project.id)) return false
      seen.add(w.project.id)
      return true
    })
    const summary = visible.length
      ? '正在跟进 ' +
        visible.length +
        ' 项未落实事项，涉及 ' +
        distinct.size +
        ' 个项目' +
        (alone ? '，另有 ' + alone + ' 项单独跟进' : '') +
        '。' +
        (focus === 'projects' ? '按项目展示最新进展和下一步。' : '')
      : '当前范围内没有匹配的未落实事项。'
    return result(
      summary,
      rows.length,
      rows.slice(0, limit).map((w) => {
        const entry = taskSource(w.task)
        const finished = w.project.tasks.find(
          (t) => t.status === 'done' && within(d.taskAgent(t)) && t.id !== w.task.id,
        )
        const links = w.project.sessions.filter((s) => within(s.agent)).length
        const siblings = visible.filter((v) => v.project === w.project)
        const status = w.evidence && !within(d.taskAgent(w.evidence)) ? '待落实' : w.status
        return {
          ...entry,
          title:
            clean(focus === 'projects' && !w.project.solo ? w.project.name : w.task.title, 96) ||
            '查看原任务',
          label: clean(
            focus === 'projects'
              ? links + ' 个会话 · ' + siblings.length + ' 项跟进'
              : [w.project.solo ? '' : w.project.name, status].filter(Boolean).join(' · '),
            72,
          ),
          detail: [
            clean(w.action, 116),
            w.rule.due && '复查 ' + w.rule.due,
            focus === 'projects' && finished && clean('已完成 ' + finished.title, 64),
          ]
            .filter(Boolean)
            .join(' · '),
          at: w.note?.captured_at || w.task.updated_at,
        }
      }),
    )
  }
  if (focus === 'parallel') {
    const eligible = new Set(tasks)
    const used = new Set<string>()
    // One suggestion per explicit owner. Don't assume spare capacity if the
    // owner already has a live session or is the current focus.
    for (const s of d.sessions) if (s.state === 'active') used.add(s.agent)
    const focused = d.plan.current?.task
    const busy = focused && d.taskAgent(focused)
    if (busy) used.add(busy)
    const active = tasks.filter((t) => t.status === 'doing' && used.has(t.driver_agent || ''))
    const { selected: picks, conflicts } = independent(
      d.plan.ready.filter((t) => eligible.has(t)),
      used,
      active,
    )
    const items = picks.slice(0, Math.min(3, limit)).map((t) => ({
      ...taskSource(t),
      detail: clean(instruction(d.plan, t, agent), 132) || '先核对任务详情',
    }))
    return result(
      (picks.length > 1
        ? '可考虑分给不同 Agent 并行推进，共 ' + picks.length + ' 项候选。'
        : picks.length
          ? '只找到 1 项候选，暂时凑不出两项独立工作。'
          : '没有找到适合并行推进的候选。') +
        (conflicts.size
          ? '暂缓 ' + conflicts.size + ' 项。' + [...new Set(conflicts.values())].join('。') + '。'
          : '') +
        '已排除前置未完成或 Agent 正忙的工作。未声明的目标仍需核对，尚未派发。',
      picks.length,
      items,
    )
  }
  if (focus === 'feedback') {
    const outside = d.plan.feedback.filter(
      (a) => within(a.agent) && inRange(a.date) && matches(query, a.what, a.why),
    )
    return result(
      outside.length
        ? '有 ' + outside.length + ' 项在等外部反馈，无需现在回复。'
        : '当前范围没有符合条件的外部反馈等待记录。',
      outside.length,
      outside.slice(0, limit).map(alertSource),
    )
  }
  if (focus === 'waiting') {
    const rows = tasks.filter(
      (t) =>
        open(t) &&
        !t.pause &&
        (t.waiting_on ||
          t.blocked ||
          d.plan.pending.has(t.id) ||
          d.plan.awaiting.has(t.id) ||
          d.plan.feedbackTasks.has(t.id)),
    )
    const linked = new Set(rows.map((t) => d.plan.feedbackTasks.get(t.id)))
    const feedback = d.plan.feedback.filter(
      (a) => !linked.has(a) && within(a.agent) && inRange(a.date) && matches(query, a.what, a.why),
    )
    const total = rows.length + feedback.length
    return result(
      total
        ? total + ' 项有未完成的前置任务、等待对象或阻塞记录。'
        : '没有找到明确的等待或阻塞记录。',
      total,
      [
        ...feedback.map(alertSource),
        ...rows.slice(0, limit).map((t) => {
          const outside = d.plan.feedbackTasks.get(t.id)
          if (outside) return { ...taskSource(t), detail: clean(outside.why) }
          const detail = [
            d.plan.pending.has(t.id) && instruction(d.plan, t, agent),
            waitLabel(t),
            d.plan.awaiting.has(t.id) && '下一步注明 · ' + t.next_action,
            t.blocked_reason,
          ]
            .filter(Boolean)
            .join(' · ')
          return { ...taskSource(t), detail: clean(detail) || '需要进一步核对受阻原因' }
        }),
      ].slice(0, limit),
    )
  }
  if (focus === 'next') {
    const list = choices(d.plan, d.taskAgent, agent).filter(
      ({ signal, task }) =>
        (signal &&
          signal.primary.panel.type !== 'capability' &&
          inRange(signal.primary.date) &&
          matches(query, signal.primary.what, signal.primary.why, signal.primary.kind)) ||
        (task && inRange(task.updated_at) && matches(query, task.title, task.next_action)),
    )
    if (!list.length) return result('暂无明确需要你介入的事项或可直接推进的任务。', 0, [])
    const items = list.slice(0, Math.min(limit, 3)).map((choice) => {
      const { reason, step } = describe(d.plan, choice, agent)
      const src = choice.task ? taskSource(choice.task) : alertSource(choice.signal!.primary)
      return { ...src, label: clean(reason, 52), detail: clean(step, 124) || '请核对原始记录' }
    })
    const first = items[0]
    const lead = list[0].focus ? '继续专注' : '建议先看'
    return result(
      lead + '「' + first.title + '」 · ' + first.label + '。\n' + first.detail,
      list.length,
      items,
    )
  }
  if (focus === 'resume') {
    // A follow-up can only resolve a pointer selected by the local UI. Do not
    // accept an opaque id from model arguments, or guess among similar titles.
    const eligible = (agent ? d.recent : d.overview).filter(
      (t) => within(d.taskAgent(t)) && inRange(t.updated_at),
    )
    const byTitle = eligible.filter((t) => matches(query, t.title))
    const exact = byTitle.filter((t) => t.title.trim().toLowerCase() === query.toLowerCase())
    const last = d.plan.history.find((r) => r.task && eligible.includes(r.task))?.task
    if (!reference && !query && !last) {
      const recent: Source[] = []
      for (const t of eligible) {
        if (!open(t) || d.plan.older.has(t.id) || d.plan.byTask.get(t.id)?.later) continue
        const note = t.pause && within(t.pause.agent) ? clean(t.pause.note) : ''
        const detail = note || clean(progressEvidence(d, t, agent), 144)
        if (!detail || detail === t.title) continue
        const item = taskSource(t)
        const label = note
          ? '暂存备注'
          : t.continuation?.review && !t.proof && !t.receipt
            ? '历史复盘'
            : '进度记录'
        recent.push({ ...item, detail, label })
        if (recent.length === Math.min(3, limit)) break
      }
      if (recent.length)
        return result(
          '当前范围没有专注记录。最近有进展依据的工作中，最新一项是「' +
            recent[0].title +
            '」。\n' +
            recent[0].label +
            '　' +
            recent[0].detail +
            '\n可按下方编号追问，例如「第一项怎么继续」。',
          recent.length,
          recent,
        )
    }
    const rows = reference
      ? eligible.filter(
          (t) => ['task', 'checkpoint'].includes(reference.type) && t.id === reference.id,
        )
      : query
        ? exact.length
          ? exact
          : byTitle
        : last
          ? [last]
          : []
    if (!rows.length)
      return result(
        reference || query
          ? '找不到对应的任务，请核对标题和范围。'
          : '当前范围没有专注记录。请指定任务标题，或问「现在先做什么」。',
        0,
        [],
      )
    if (rows.length !== 1)
      return result(
        '有多项匹配，请核对来源后问「第几项做到哪了」。',
        rows.length,
        rows.slice(0, limit).map(taskSource),
      )
    const t = rows[0]
    const { s, last: evidence, shared, memory, point } = checkpoint(d, t, agent)
    const primary = taskSource(t)
    const step = clean(instruction(d.plan, t, agent), 160) || '请核对原始记录'
    const changes = point?.changed ? '自上次专注以来，' + point.changes.join('、') + '有变化。' : ''
    const choice = choices(d.plan, d.taskAgent, agent).find((c) => c.task === t)
    const why = choice && describe(d.plan, choice, agent).reason
    const detail = clean(evidence, 132)
    const items = [{ ...primary, detail: step }]
    for (const m of memory) {
      if (items.length >= limit || !inRange(m.doc.captured_at)) continue
      const snippet = clean(m.snippet, 116)
      if (snippet) items.push({ ...memorySource(m.doc), label: m.reason, detail: snippet })
    }
    if (s && items.length < limit && !shared && inRange(s.updated_at)) items.push(sessionSource(s))
    const summary = [
      '「' + primary.title + '」 · ' + primary.label + '。' + changes,
      why && why !== primary.label && '排序依据　' + clean(why, 90),
      detail && detail !== step && '最近记录　' + detail,
      (t.status === 'done' ? '当前状态　' : '建议下一步　') + step,
      shared && '原会话有多个任务，已略去会话摘录。',
      !detail && !memory.length && '没有找到可核实的历史摘录。',
    ]
      .filter(Boolean)
      .join('\n')
    return result(summary, items.length, items)
  }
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
  const alerts = d.plan.waiting.flatMap((group) => {
    const match = group.alerts.find(
      (a) =>
        a.panel.type !== 'capability' &&
        within(a.agent) &&
        inRange(a.date) &&
        matches(query, a.what, a.why, a.kind),
    )
    return match ? [match] : []
  })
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
            ? '待确认请求缺少进度依据，无需逐条确认。'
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
