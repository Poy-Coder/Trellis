import { independent } from './execution'
import { watchId } from './projectLinks'
import type { Alert, Data, Session, Task } from './store'
import { localDay, stable, upkeepRefs, type Upkeep } from './upkeepModel'
import { asksForDecision, externalParty, feedbackReason, waitLabel, waitingOnUser } from './waiting'

export type Timer = { id: string; signature: string; at: number; until: number }
export type Signal = {
  id: string
  signature: string
  primary: Alert
  alerts: Alert[]
  task?: Task
  later?: Timer
}
export type ReturnPoint = {
  timer: Timer
  task?: Task
  changed: boolean
  changes: string[]
  active: boolean
}
type Inputs = {
  data: Data
  upkeep?: Upkeep[]
  recent: Task[]
  alerts: Alert[]
  sessions: Session[]
  taskAgent: (t: Task) => string | undefined
  taskSessions: (t: Task) => Session[]
  sessionTasks: (s: Session) => Task[]
}

const priority = (t?: Task) => ({ urgent: 4, high: 3, medium: 2, low: 1 })[t?.priority || ''] || 0
const byDate = (a: string, b: string) => (Date.parse(b) || 0) - (Date.parse(a) || 0)
const sessionId = (agent?: string, id?: string) => JSON.stringify([agent, id])
const day = 86_400_000

function cause(a: Alert) {
  return a.reasonKey
    ? [a.key, a.reasonKey]
    : [
        a.key,
        a.kind,
        a.what,
        a.why,
        ['job', 'pause', 'upkeep'].includes(a.panel.type) || a.rank === 4 ? a.date : '',
      ]
}

function conditions(t: Task, today: string) {
  return [
    t.status,
    t.blocked_reason,
    t.waiting_on,
    t.next_action,
    t.priority,
    t.due,
    !!t.due && t.due < today,
    t.pause?.note,
  ]
}

// Treat an explicit prerequisite at the start of a suggested next step as
// a reason to check back, never as a change to the task's actual status.
export function waitingForInput(t: Task) {
  if (
    !t.continuation ||
    t.localState ||
    t.waiting_on ||
    t.blocked ||
    t.pause ||
    !['todo', 'doing'].includes(t.status)
  )
    return false
  const step = t.next_action?.trim() || ''
  return (
    /^(?:请|需|先)?(?:等待|等|待)(?:客户|用户|本人|我方|供应商|同事|上游|对方|甲方|乙方|负责人|财务|老板|你|我)(?:先|进一步|给出|来)?(?:补充|提供|回复|反馈|明确|发来|确认|批准|决定|实测|验收|测试|授权|签字)/.test(
      step,
    ) || /^(?:等待|等)(?:反馈|回复|审批|批准|授权|结果)(?:后|再|[。！!，, ]|$)/.test(step)
  )
}
const weight = (a: Alert) =>
  a.kind === '待回复'
    ? 0
    : a.kind === '执行失败'
      ? 1
      : a.rank === 0
        ? 2
        : a.kind === '已逾期'
          ? 3
          : a.kind === '待验收'
            ? 4
            : a.kind === '到期接续'
              ? 5
              : a.kind === '维护复核'
                ? 6
                : a.rank === 3
                  ? 7
                  : 8

export function buildPlan(input: Inputs, now = Date.now()) {
  const { data, recent, sessions, alerts, taskAgent, sessionTasks, taskSessions } = input
  const tasks = new Map(recent.map((t) => [t.id, t]))
  const threads = new Map(sessions.map((s) => [sessionId(s.agent, s.id), s]))
  const pending = new Map<string, (Task | undefined)[]>()
  const unlock = new Map<string, number>()
  for (const dep of data.hub.task_dependencies || []) {
    const before = tasks.get(dep.depends_on_task_id)
    if (before?.status === 'done' || tasks.get(dep.task_id)?.status === 'done') continue
    const list = pending.get(dep.task_id) || []
    if (!before || !list.includes(before)) list.push(before)
    pending.set(dep.task_id, list)
  }
  for (const deps of pending.values()) {
    const id = deps.length === 1 && deps[0]?.id
    if (id) unlock.set(id, (unlock.get(id) || 0) + 1)
  }

  // Only join a client signal to an unambiguous, explicit owner. Display names,
  // similar words and manually attached secondary sessions never identify tasks.
  const groups = new Map<string, { alerts: Alert[]; task?: Task }>()
  for (const a of alerts) {
    const p = a.panel
    let task = p.type === 'task' || p.type === 'pause' ? tasks.get(p.id!) : undefined
    if (p.type === 'session' && a.rank !== 4) {
      const s = threads.get(sessionId(p.agent, p.sid))
      if (s && !s.multipleTopics) {
        const linked = sessionTasks(s)
        const t = linked[0]
        if (
          linked.length === 1 &&
          t.status !== 'done' &&
          !(a.incident && t.status === 'unsure') &&
          t.driver_agent === s.agent &&
          t.session_ref === s.id
        )
          task = t
      }
    }
    if (task && taskAgent(task) !== a.agent) task = undefined
    const id =
      !task && a.incident
        ? a.incident
        : stable(JSON.stringify([a.agent, task ? ['task', task.id] : ['signal', a.key]]))
    const group = groups.get(id) || { alerts: [], task }
    group.alerts.push(a)
    groups.set(id, group)
  }
  const reminders = new Map((data.local.reminders || []).map((r) => [r.id, r]))
  const waiting: Signal[] = [],
    later: Signal[] = []
  const feedback: Alert[] = []
  const feedbackTasks = new Map<string, Alert>()
  const agents = [...data.hub.agents, ...data.feeds]
  const byTask = new Map<string, Signal>()
  const retired: (Timer & { action: 'restore' | 'stop' })[] = []
  const today = localDay(new Date(now))
  for (const [id, group] of groups) {
    const { task, alerts: rows } = group
    rows.sort(
      (a, b) =>
        weight(a) - weight(b) ||
        Number(b.agent === 'myagents') - Number(a.agent === 'myagents') ||
        a.key.localeCompare(b.key),
    )
    const primary = rows[0]
    // Background timestamp churn should not re-alert. A changed question,
    // blocker, new turn completion or newly crossed deadline should.
    const signature = stable(
      JSON.stringify([
        rows.map(cause),
        task && !rows.every((a) => a.followUp) && conditions(task, today),
      ]),
    )
    const timer = reminders.get(id)
    const deferred = timer && timer.until > now && timer.signature === signature ? timer : undefined
    // A changed question cancels the old deferral for good, even if the
    // original wording later comes back. A missing source is inconclusive.
    if (timer && timer.until > now && timer.signature !== signature)
      retired.push({ ...timer, action: 'restore' })
    const why = !deferred && feedbackReason(task, rows, agents, today)
    if (why) {
      const entry = { ...primary, kind: '等待反馈', rank: 3, why }
      feedback.push(entry)
      if (task) feedbackTasks.set(task.id, entry)
      continue
    }
    const signal = { ...group, id, signature, primary, later: deferred }
    if (task) byTask.set(task.id, signal)
    if (deferred) later.push(signal)
    else waiting.push(signal)
  }
  waiting.sort(
    (a, b) =>
      weight(a.primary) - weight(b.primary) ||
      priority(b.task) - priority(a.task) ||
      byDate(a.primary.date, b.primary.date) ||
      a.id.localeCompare(b.id),
  )
  later.sort((a, b) => a.later!.until - b.later!.until)

  // A short per-category digest explains what changed without retaining a
  // second copy of past questions, decisions or extracted conversation text.
  const signature = (t: Task) =>
    [
      [t.title, t.status, t.progress, t.summary, t.receipt, t.fileUpdate?.at, t.proof?.text],
      [t.blocked, t.blocked_reason, t.waiting_on, t.next_action, t.pause?.note, t.due, t.priority],
      pending
        .get(t.id)
        ?.map((dep) => dep?.id)
        .sort() || [],
      [byTask.get(t.id)?.signature],
      [...data.local.notes, ...data.hub.memory_docs]
        .filter((m) => m.task === t.id || m.task_ids?.includes(t.id))
        .map((m) => [m.id, m.captured_at])
        .sort(),
    ]
      .map((section) => stable(JSON.stringify(section)))
      .join('/')
  const categories = ['进度', '推进条件', '前置任务', '提醒', '任务记忆']
  const history: ReturnPoint[] = (data.local.focus || []).map((timer, i) => {
    const task = tasks.get(timer.id)
    const current = task ? signature(task).split('/') : []
    const saved = timer.signature.split('/')
    const changes = !task
      ? []
      : saved.length === categories.length
        ? categories.filter((_, i) => saved[i] !== current[i])
        : ['记录']
    return {
      timer,
      task,
      changes,
      changed: changes.length > 0,
      active: i === 0 && timer.until > now && !!task && task.status !== 'done' && !task.pause,
    }
  })
  const current = history.find((r) => r.active)
  const last = history[0]
  if (last?.task && !last.active && last.timer.until > now)
    retired.push({ ...last.timer, action: 'stop' })
  const older = new Set<string>()
  const requestThreads = new Map<string, string>()
  const tracked = new Set((data.local.tracking?.rules || []).map((r) => r.id))
  const awaiting = new Set<string>()
  const retained = new Set([
    ...Object.keys(data.local.meta || {}),
    ...data.local.links.map((r) => r.task),
    ...data.local.notes.map((n) => n.task),
    ...history.map((p) => p.timer.id),
  ])
  // An adopted maintenance project is a deliberate long-running commitment.
  // Keep linked work available even if the original checklist is old.
  for (const u of input.upkeep || data.local.upkeep || []) {
    if (u.suggested || u.state !== 'active') continue
    for (const ref of upkeepRefs(u)) if (ref.kind === 'task') retained.add(ref.id)
  }
  const pinned = new Set(
    data.local.marks.filter((m) => m.pinned).map((m) => sessionId(m.agent, m.session)),
  )
  const dependencies = new Set(
    (data.hub.task_dependencies || []).flatMap((dep) => [dep.task_id, dep.depends_on_task_id]),
  )
  for (const t of recent) {
    if (waitingForInput(t)) awaiting.add(t.id)
    if ((t.waiting_on || awaiting.has(t.id)) && !byTask.has(t.id) && !feedbackTasks.has(t.id)) {
      const why = feedbackReason(t, [], agents, today)
      if (why) {
        const entry: Alert = {
          key: 't' + t.id,
          agent: taskAgent(t),
          kind: '等待反馈',
          rank: 3,
          what: t.title,
          why,
          date: t.updated_at,
          panel: { type: 'task', id: t.id },
        }
        feedback.push(entry)
        feedbackTasks.set(t.id, entry)
      }
    }
    // Folding only affects unconfirmed requests and automatically derived
    // follow-ups. Never remove them from the board, search or the original DB.
    if (
      !t.found ||
      !(t.status === 'unsure' || (t.status === 'todo' && t.continuation)) ||
      t.localState ||
      t.pause ||
      t.due ||
      priority(t) >= 3 ||
      t.blocked ||
      t.waiting_on ||
      retained.has(t.id) ||
      dependencies.has(t.id) ||
      byTask.has(t.id)
    )
      continue
    const refs = taskSessions(t)
    const only = refs.length === 1 && refs[0]
    if (
      only &&
      only.state === 'done' &&
      only.id === t.session_ref &&
      only.agent === t.driver_agent &&
      t.status === 'unsure' &&
      t.found.source === '用户请求' &&
      !t.next_action &&
      !t.conflict &&
      !t.hold &&
      !t.proof &&
      !t.fileUpdate &&
      !tracked.has(watchId(t)) &&
      !pinned.has(sessionId(only.agent, only.id)) &&
      Date.parse(only.updated_at) >= Date.parse(t.updated_at)
    )
      requestThreads.set(t.id, sessionId(only.agent, only.id))
    if (!(now - Date.parse(t.updated_at) >= 30 * day)) continue
    if ([t.proof?.at, t.fileUpdate?.at].some((at) => at && now - Date.parse(at) < 30 * day))
      continue
    if (
      refs.some(
        (s) =>
          pinned.has(sessionId(s.agent, s.id)) || ['active', 'waiting', 'failed'].includes(s.state),
      )
    )
      continue
    older.add(t.id)
  }
  const available = (t: Task) => {
    if (
      t.pause ||
      t.hold ||
      t.conflict ||
      t.blocked ||
      t.waiting_on ||
      feedbackTasks.has(t.id) ||
      older.has(t.id) ||
      awaiting.has(t.id) ||
      byTask.has(t.id) ||
      !['doing', 'todo'].includes(t.status)
    )
      return false
    const thread = threads.get(sessionId(t.driver_agent, t.session_ref))
    if (thread && ['active', 'waiting', 'failed'].includes(thread.state)) return false
    return !taskSessions(t).some((s) => s.state === 'active' && s.agent === taskAgent(t))
  }
  const newlyReady = new Map<string, Task[]>()
  const busyAgents = new Set(sessions.filter((s) => s.state === 'active').map((s) => s.agent))
  for (const [key, conditions] of pending) {
    const parent = conditions.length === 1 ? conditions[0] : undefined
    const child = tasks.get(key)
    if (
      !parent ||
      !child ||
      parent === child ||
      !available(child) ||
      busyAgents.has(taskAgent(child) || '')
    )
      continue
    const list = newlyReady.get(parent.id) || []
    list.push(child)
    newlyReady.set(parent.id, list)
  }
  const benefit = new Map(
    [...newlyReady].map(([id, children]) => [
      id,
      independent(children, new Set(), [], false).selected,
    ]),
  )
  const rank = (t: Task) => [
    Number(t.due === today),
    priority(t),
    benefit.get(t.id)?.length || 0,
    unlock.get(t.id) || 0,
    Number(t.status === 'doing'),
    Number(!!t.localState || !!data.local.meta?.[t.id]),
    Number(!!t.next_action),
  ]
  const ready = recent
    .filter((t) => available(t) && !pending.has(t.id))
    .map((t) => ({ t, rank: rank(t) }))
    .sort((a, b) => {
      for (let i = 0; i < a.rank.length; i++)
        if (a.rank[i] !== b.rank[i]) return b.rank[i] - a.rank[i]
      return byDate(a.t.updated_at, b.t.updated_at) || a.t.id.localeCompare(b.t.id)
    })
    .map((v) => v.t)
  return {
    waiting,
    feedback: feedback.sort((a, b) => byDate(a.date, b.date)),
    feedbackTasks,
    later,
    ready,
    older,
    requestThreads,
    awaiting,
    current,
    history,
    byTask,
    pending,
    unlock,
    benefit,
    signature,
    today,
    retired,
    incomplete: !!data.errors?.length || !!data.activity?.error,
  }
}

export type Plan = ReturnType<typeof buildPlan>

// Group after filtering so a hidden, out-of-scope or older row cannot
// become the head of a visible group. Status changes still target one ID.
export function groupRequests(items: Task[], threads?: Map<string, string>) {
  const heads: Task[] = []
  const first = new Map<string, Task>()
  const related = new Map<string, Task[]>()
  for (const t of items) {
    const key = threads?.get(t.id)
    const head = key && first.get(key)
    if (head) {
      const rows = related.get(head.id) || []
      rows.push(t)
      related.set(head.id, rows)
    } else {
      heads.push(t)
      if (key) first.set(key, t)
    }
  }
  return { heads, related }
}
export function scopedSignals(groups: Signal[], scope = '') {
  if (!scope) return groups
  return groups.flatMap((g) => {
    const alerts = g.alerts.filter((a) => a.agent === scope)
    return alerts.length ? [{ ...g, alerts, primary: alerts[0] }] : []
  })
}

export function needsDecision(g: Signal) {
  const t = g.task
  return (
    !!(
      t &&
      (waitingOnUser(t) ||
        t.status === 'review' ||
        asksForDecision(t.blocked_reason || '') ||
        asksForDecision(t.next_action || ''))
    ) ||
    g.alerts.some(
      (a) =>
        (a.kind === '待回复' && !externalParty(a.why)) ||
        [
          '待验收',
          '工单待验收',
          '需要你确认',
          '回执冲突',
          '另一会话有完成记录',
          '记忆建议',
          '任务建议',
          '测试有完成记录，请确认是否发布',
        ].includes(a.kind),
    )
  )
}

export type Choice = { task?: Task; signal?: Signal; focus?: ReturnPoint }
export function choices(plan: Plan, owner: Inputs['taskAgent'], scope = ''): Choice[] {
  const within = (agent?: string) => !scope || scope === agent
  const current = plan.current
  const pinned = current?.task && within(owner(current.task)) ? current.task : undefined
  const items: Choice[] = pinned
    ? [{ task: pinned, focus: current, signal: plan.byTask.get(pinned.id) }]
    : []
  for (const signal of scopedSignals(plan.waiting, scope)) {
    if (!pinned || signal.task !== pinned) items.push({ signal, task: signal.task })
  }
  for (const task of plan.ready) {
    if (within(owner(task)) && task !== pinned) items.push({ task })
  }
  return items
}

export function instruction(plan: Plan, t: Task, scope = '') {
  if (t.conflict) return '完成与返工记录有冲突，先核对两条依据'
  if (t.hold) return t.afterTest ? '测试有完成记录，发布仍暂停，等待本人确认' : t.hold
  const before = plan.pending.get(t.id)
  const followUp = plan.byTask.get(t.id)?.primary
  if (followUp?.followUp) return scope ? '请核对待处理中的这条约定' : followUp.why
  if (t.status === 'done') return '任务已完成，按需核对交付记录'
  if (before?.length) {
    const first = before[0]
    const title = first && (!scope || scope === first.driver_agent) ? first.title : ''
    return (
      '先核对前置任务' +
      (title ? '「' + title + '」' : '') +
      (before.length > 1 ? '等 ' + before.length + ' 项' : '')
    )
  }
  const signal = plan.byTask.get(t.id)?.primary
  if (signal?.kind === '待回复') return signal.why || '回原会话回复待确认的问题'
  if (signal?.kind === '执行失败') return signal.why || '查看本轮失败原因，再决定是否重试'
  const feedback = plan.feedbackTasks.get(t.id)
  if (feedback) return feedback.why
  if (waitingOnUser(t)) return t.blocked_reason || t.next_action || '等待你确认后继续'
  if (t.blocked || t.waiting_on)
    return t.blocked_reason || waitLabel(t) || '核对受阻原因和需要补充的条件'
  if (t.status === 'review') return '核对交付和验收依据，再决定是否完成'
  if (t.pause?.note && (!scope || scope === t.pause.agent)) return t.pause.note
  if (t.pause) return '核对暂存记录，决定是否恢复跟进'
  if (t.status === 'unsure') return '来源尚未确认进度，先核对这条请求'
  if (t.localState && !t.next_action && t.session_ref) return '回到原会话核对进度，确认下一步。'
  return (
    t.next_action ||
    (t.status === 'todo' ? '确认目标和负责人，再开始推进' : '还没有明确下一步，先核对最近进度')
  )
}

export function describe(plan: Plan, choice: Choice, scope = '') {
  const { task: t, signal: group, focus } = choice
  const a = group?.primary
  const unlock = t && !scope && plan.unlock.get(t.id)
  const reason = [
    focus && '专注中',
    a?.kind,
    t?.localState && '手动标记',
    t?.due && t.due === plan.today && '今天截止',
    t?.priority === 'urgent' ? '紧急' : t?.priority === 'high' && '高优先级',
    unlock && '是 ' + unlock + ' 项工作的最后一项前置任务',
    unlock && t && '完成后可开始 ' + (plan.benefit.get(t.id)?.length || 0) + ' 项',
  ]
    .filter(Boolean)
    .join(' · ')
  return {
    title: t?.title || a?.what || '',
    reason: reason || (t?.status === 'doing' ? '进行中' : '可开始'),
    step: t ? instruction(plan, t, scope) : a?.why || '核对来源，决定如何处理',
  }
}

// Hold the pre-focus baseline until quiet time ends. Each still-pending
// change then produces at most one native attention request for the batch.
export function notifications(previous: Set<string> | undefined, plan: Plan) {
  // A group can lose one entry or gain a task link without a new question.
  // Compare the individual causes, independently of their current grouping.
  const groups = plan.waiting.map((g) =>
    g.alerts
      .filter((a) => !a.historical)
      .map((a) =>
        stable(
          JSON.stringify([
            a.agent,
            cause(a),
            a.panel.type === 'task' && !a.followUp && g.task && conditions(g.task, plan.today),
          ]),
        ),
      ),
  )
  const baseline = new Set(groups.flat())
  if (plan.current) return { notify: false, baseline: previous || baseline }
  if (previous && plan.incomplete) for (const id of previous) baseline.add(id)
  const notify =
    !!previous &&
    groups.some((keys, i) => {
      // A second source indexing the same run is not a new failure.
      const g = plan.waiting[i]
      if (
        g.primary.incident &&
        g.alerts.every((a) => a.incident === g.primary.incident) &&
        keys.some((k) => previous.has(k))
      )
        return false
      return keys.some((k) => !previous.has(k))
    })
  return { notify, baseline }
}
