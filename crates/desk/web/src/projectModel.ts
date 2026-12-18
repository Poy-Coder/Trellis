import type { Alert, Doc, Task } from './store'
import { projectConstraints } from './execution'
import { localDay } from './upkeepModel'
import { safe } from './recall'
import { waitingForInput, type Signal } from './attention'
import {
  connectProjects,
  defaultRule,
  digest,
  watchId,
  type Inputs,
  type Rule,
  type Thread,
} from './projectLinks'

type Sample = { id: string; progress: string; reason: string; pending: boolean; changed: number }
export type Tracking = {
  views?: Record<string, { at: number; hashes: Record<string, string> }>
  revision: number
  since: number
  rules: Rule[]
  samples: Sample[]
}
type Trigger = { id: string; reason: string; request: string; changed: number }
export type FollowUp = {
  triggers: Trigger[]
  id: string
  task: Task
  note?: Doc
  action: string
  rule: Rule
  project: Thread
  active: boolean
  status: string
  request: string
  reason: string
  changed: number
  pending: boolean
  evidence?: Task
}
const current = (t: Task) => ['doing', 'todo', 'review'].includes(t.status)
const compact = (s: string) =>
  s
    .normalize('NFKC')
    .toLowerCase()
    .replace(/[\s。！？!?,，；;]+/g, '')
function wording(s: string, p: Thread) {
  const [first, ...rest] = s.split(' · ')
  return compact(
    !p.solo && rest.length && compact(first) === compact(p.name) ? rest.join(' · ') : s,
  )
}
const human =
  /^(?:(?:请|需要?)(?:你|您|本人|用户|我来)?(?:先|尽快|手动)?|(?:等待|等|待)(?:你|您|本人|用户|我)(?:来|先|手动)?)(?:确认|决定|选择|验收|复核|核对|审核|审批|批准|回复|授权|签字|签署|提供|补充|实测|测试|拍板)/
const ask = (s: string) =>
  s
    .split(/[。！；\n，,]/)
    .some(
      (part) => human.test(part.trim()) && !/(?:不用|不需要|无需|已确认|请勿|不必|暂不)/.test(part),
    )
const complete =
  /^(?:已完成|已取消|无需|不再|已落实|放弃|示例|例如|无$|暂无|如果|待定|取消|已处理|没有)/
const usable = (n: number) => (Number.isFinite(n) ? n : 0)

// Decisions describe a policy as often as a task. Track only explicit action
// lines in a locally attached note. Quotes and code examples are not promises.
export function promised(note: Doc) {
  const actions = new Map<string, string>()
  let code = false
  for (const row of note.content.split(/\r?\n/)) {
    if (/^\s*(?:~~~|\x60\x60\x60)/.test(row)) {
      code = !code
      continue
    }
    if (code || /^\s*>/.test(row)) continue
    const line = row.trim().replace(/^[-*+]\s+/, '')
    const box = line.match(/^\[([xX ])\]\s*(.+)/)
    const text = (
      box?.[2] ||
      line.match(/^(?:约定(?:事项)?|承诺|跟进|下一步|待办|TODO)\s*[：:]\s*(.+)$/i)?.[1] ||
      ''
    ).trim()
    if (text.length < 3 || text.length > 240 || !safe(text, 240) || /[?？]$/.test(text)) continue
    if (
      /^约定\s*[：:]/.test(line) &&
      !/(?:提交|交付|核对|整理|修复|输出|检查|跟进|确认|验收|提供|联系|部署|发送|测试|完成|更新|复核|补充|回访)/.test(
        text,
      )
    )
      continue
    const id = compact(text)
    if (box && box[1] !== ' ') actions.delete(id)
    else if (!complete.test(text)) actions.set(id, text)
  }
  return [...actions.values()]
}

type Draft = { id: string; task: Task; note?: Doc; action: string; project: Thread }
function deliveries(drafts: Draft[], input: Inputs) {
  const matches = new Map<string, Task>()
  const ambiguous = new Set<string>()
  const candidates = new Map<string, Draft[]>()
  const byAction = (p: Thread, s: string) => JSON.stringify([p.id, wording(s, p)])
  for (const row of drafts) {
    if (row.project.solo || row.task.pause || (!row.note && !current(row.task))) continue
    for (const s of new Set([
      wording(row.action, row.project),
      ...(!row.note ? [wording(row.task.title, row.project)] : []),
    ])) {
      if (s.length < 6 || /^(?:这个|继续|确认一下|下一步|按计划|如有需要|等待|同上)/.test(s))
        continue
      const id = byAction(row.project, s)
      const choices = candidates.get(id) || []
      choices.push(row)
      candidates.set(id, choices)
    }
  }
  for (const row of drafts) {
    if (row.note || row.task.status !== 'done' || row.project.solo || row.task.blocked) continue
    const done = row.task
    const choices = candidates.get(byAction(row.project, done.title))
    if (choices?.length !== 1) continue
    const open = choices[0]
    const earlier = open.task
    if (
      done === earlier ||
      !(Date.parse(done.updated_at) > Date.parse(open.note?.captured_at || earlier.updated_at))
    )
      continue
    const a = input.taskSessions(earlier),
      b = input.taskSessions(done)
    if (
      !a.length ||
      !b.length ||
      b.some((s) => a.some((ref) => s.agent === ref.agent && s.id === ref.id))
    )
      continue
    // A second, equally plausible receipt is inconclusive.
    if (matches.has(open.id)) ambiguous.add(open.id)
    else matches.set(open.id, done)
  }
  for (const id of ambiguous) matches.delete(id)
  return matches
}

export function buildProjects(input: Inputs, alerts: Alert[], now = Date.now()) {
  const { data, recent, taskAgent } = input
  const state = data.local.tracking || { revision: 0, since: 0, rules: [], samples: [] }
  const rules = new Map(state.rules.map((r) => [r.id, r]))
  const prior = new Map(state.samples.map((s) => [s.id, s]))
  const graph = connectProjects(input, rules)
  const policies = projectConstraints(data, graph.threads.values())
  const notes = new Map<string, Doc[]>()
  for (const n of data.local.notes)
    if (n.task) {
      const list = notes.get(n.task) || []
      list.push(n)
      notes.set(n.task, list)
    }
  const drafts: Draft[] = []
  for (const t of recent) {
    const project = graph.byTask.get(t.id)!
    const action = t.next_action?.trim() || t.title
    drafts.push({ id: watchId(t), task: t, action, project })
    const present = new Set<string>()
    for (const note of notes.get(t.id) || [])
      for (const step of promised(note)) {
        const name = wording(step, project)
        if (present.has(name)) continue
        if (
          (current(t) ||
            (t.status === 'done' && Date.parse(t.updated_at) >= Date.parse(note.captured_at))) &&
          (name === wording(action, project) || name === wording(t.title, project))
        )
          continue
        present.add(name)
        drafts.push({
          id: digest('promise', t.id, note.id, compact(step)),
          task: t,
          action: step,
          project,
          note,
        })
      }
  }
  const receipts = deliveries(drafts, input)
  const today = localDay(new Date(now))
  const changes: {
    id: string
    progress: string
    reason: string
    observed: number
    covered: boolean
  }[] = []
  const items: FollowUp[] = [],
    groups = new Map<string, FollowUp[]>()
  const active = new Set<string>()
  const available = new Set(input.sessions.map((s) => JSON.stringify([s.agent, s.id])))
  const original = new Set(
    alerts.filter((a) => ['task', 'pause'].includes(a.panel.type)).map((a) => a.panel.id),
  )
  const client = new Set(
    alerts
      .filter((a) => a.panel.type === 'session' && a.rank !== 4)
      .map((a) => JSON.stringify([a.panel.agent, a.panel.sid])),
  )
  const errors = new Set((data.errors || []).map((e) => e.id))
  for (const row of drafts) {
    const { task: t, id, action, note, project } = row
    const previous = prior.get(id),
      rule = rules.get(id) || defaultRule(id)
    const owner = taskAgent(t)
    const source = JSON.stringify([t.driver_agent, t.session_ref])
    const open = !!note || current(t)
    if (!open && !previous && !rules.has(id)) continue
    const tracking = open && rule.state === 'auto'
    const waiting = t.hold || t.waiting_on || waitingForInput(t)
    const evidence = receipts.get(id)
    const partial =
      errors.has(owner || '') ||
      (!!evidence && errors.has(taskAgent(evidence) || '')) ||
      (!!data.activity?.error && !!t.continuation) ||
      (!!t.found &&
        !!t.session_ref &&
        !available.has(source) &&
        !t.continuation?.memory &&
        !t.continuation?.review)
    // A raw user prompt such as “please check” is addressed to the agent.
    // Only the next step or an explicit handoff can ask the user to intervene.
    const question = safe(note ? action : t.next_action || '', 240)
    const due = !!rule.due && rule.due <= today
    // Track independent causes separately. Acknowledging a delivery must not
    // suppress tomorrow's deadline. Removing a delivery cannot wake a snooze.
    const triggers: Trigger[] = []
    let changed = previous?.changed || 0
    const observed = usable(Date.parse(note?.captured_at || t.updated_at))
    const progress = digest(
      t.status,
      t.progress,
      t.blocked,
      t.blocked_reason,
      t.waiting_on || '',
      !!t.pause,
      compact(action),
      evidence?.id || '',
    )
    function observe(
      sampleId: string,
      request: string,
      value: string,
      at: number,
      covered = false,
    ) {
      const saved = prior.get(sampleId)
      if (sampleId !== id && !saved && !value) return
      const reason = value ? digest(request, value) : ''
      const stamp = sampleId === id ? progress : digest(request, reason)
      const silent = covered || !tracking || !!t.pause
      const dirty =
        saved?.reason !== reason || saved?.progress !== stamp || (saved?.pending && silent)
      if (dirty && !partial && changes.length < 2048)
        changes.push({ id: sampleId, progress: stamp, reason, observed: at, covered: silent })
      if (!saved) return
      changed = Math.max(changed, saved.changed)
      if (reason && saved.pending && saved.reason === reason && !partial && !silent)
        triggers.push({ id: sampleId, request, reason, changed: saved.changed })
    }
    observe(
      id,
      '另一会话有完成记录',
      evidence?.id || '',
      evidence ? usable(Date.parse(evidence.updated_at)) : observed,
    )
    observe(
      digest('question', id),
      '需要你确认',
      ask(question) ? compact(question) : '',
      previous ? now : observed,
      !note && (client.has(source) || original.has(t.id)),
    )
    if (!note)
      observe(
        digest('after-test', id),
        '测试有完成记录，请确认是否发布',
        t.afterTest ? digest(t.afterTest.id, t.afterTest.requested) : '',
        t.afterTest?.at || observed,
        original.has(t.id),
      )
    observe(digest('due', id), '约定到期', due ? rule.due : '', now)
    const pending = triggers.length > 0,
      request = triggers[0]?.request || '',
      reason = triggers[0]?.reason || ''
    const status =
      rule.state === 'closed'
        ? '已落实'
        : rule.state === 'muted'
          ? '暂停跟进'
          : !open
            ? '已收尾'
            : partial
              ? '来源待恢复'
              : t.pause
                ? '已暂存'
                : t.blocked
                  ? '受阻'
                  : t.status === 'review'
                    ? '待验收'
                    : pending
                      ? request
                      : waiting
                        ? '等待反馈'
                        : note
                          ? '已约定'
                          : t.status === 'doing'
                            ? '进行中'
                            : '待落实'
    if (!open && rule.state === 'auto') continue
    const entry: FollowUp = {
      ...row,
      active: tracking,
      rule,
      reason,
      request,
      status,
      changed,
      pending,
      evidence,
      triggers,
    }
    items.push(entry)
    const list = groups.get(project.id) || []
    list.push(entry)
    groups.set(project.id, list)
    if (tracking) active.add(id)
    for (const trigger of triggers) {
      alerts.push({
        key: 'promise:' + trigger.id,
        kind: trigger.request,
        what: safe(t.title, 96) || '查看约定',
        why: [
          project.solo ? '' : project.name,
          trigger.id === id ? '请核对是否已落实' : trigger.request === '约定到期' ? rule.due : '',
          safe(action, 140),
        ]
          .filter(Boolean)
          .join(' · '),
        panel: { type: 'task', id: t.id },
        rank: 1,
        agent: owner,
        date: new Date(trigger.changed).toISOString(),
        followUp: id,
        reasonKey: trigger.reason,
      })
    }
  }
  const order = (a: FollowUp, b: FollowUp) =>
    Number(b.pending) - Number(a.pending) ||
    Number(b.active) - Number(a.active) ||
    b.changed - a.changed ||
    usable(Date.parse(b.note?.captured_at || b.task.updated_at)) -
      usable(Date.parse(a.note?.captured_at || a.task.updated_at))
  items.sort(order)
  for (const list of groups.values()) list.sort(order)
  const scan =
    changes.length || !state.since
      ? { action: 'scan', revision: state.revision, samples: changes }
      : undefined
  return { ...graph, policies, state, rules, items, groups, active, scan, notes }
}
export type Projects = ReturnType<typeof buildProjects>

// A waiting conversation may have no checklist yet. Surface its existing
// signal once in the project, without creating an extra task or reminder.
export function projectSignals(projects: Projects, waiting: Signal[]) {
  const byProject = new Map<string, Signal[]>()
  const bySignal = new Map<string, Thread>()
  for (const g of waiting) {
    const p = g.primary.panel
    if (g.primary.rank === 4) continue
    const links =
      p.type === 'session' ? projects.bySession.get(JSON.stringify([p.agent, p.sid])) : undefined
    const thread = g.task
      ? projects.byTask.get(g.task.id)
      : links?.length === 1
        ? links[0]
        : undefined
    if (!thread) continue
    const list = byProject.get(thread.id) || []
    list.push(g)
    byProject.set(thread.id, list)
    bySignal.set(g.id, thread)
  }
  return { byProject, bySignal }
}
