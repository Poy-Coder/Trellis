import type { Data, Doc, Extracted, Session, Task } from './store'
import {
  addToGroup,
  autoTaskId,
  directSessionKeys,
  linkKey,
  sessionKey,
  sourceKey,
} from './identity'
import { combineMirrors, newActions, reconcile } from './autoReview'
import { requestTime } from './evidence'
import { localDay, stable } from './upkeepModel'
import {
  memoryWork,
  reviewedWork,
  sessionWork,
  type Continuation,
  type MemoryClosure,
} from './continuation'

type Evidence = Pick<Task, 'receipt' | 'receiptAt' | 'continuation'> & {
  reviewed?: string
  recheck?: string
}

// Rebuild local display copies from this snapshot only. An automatic
// receipt must never replace a manual status or change a Hub task.
export function indexLocalTasks(
  data: Data,
  sessions: Session[],
  bySession: Map<string, Session>,
  docs: Doc[],
  linksByTask: Map<string, Data['local']['links']>,
) {
  const { hub: h, local: l } = data
  const topics = new Map<Session, Map<string, number>>()
  let found: Task[] = []
  const hidden: Task[] = []
  // Only an explicit link to this exact source can suppress an extracted
  // task. Index each association once while preserving Hub order.
  const hubBySession = new Map<string, Task[]>()
  for (const task of h.tasks) {
    for (const key of directSessionKeys(task, linksByTask.get(task.id))) {
      addToGroup(hubBySession, key, task)
    }
  }

  function add(x: Extracted, id: string, evidence: Evidence) {
    const { reviewed, receipt, recheck, receiptAt, continuation } = evidence
    const localState = l.flags[id]
    const status = (localState !== 'hidden' && localState) || reviewed || x.status || 'unsure'
    const task: Task = {
      id,
      status,
      localState,
      receipt,
      receiptAt,
      continuation,
      title: x.title,
      summary: continuation?.source || '',
      next_action: continuation?.next || recheck,
      driver_agent: x.agent,
      session_ref: x.session || undefined,
      project_id: '',
      branch_id: '',
      priority: l.meta?.[id]?.priority || 'medium',
      progress: status === 'done' ? 100 : 0,
      updated_at: x.updated_at,
      blocked: !continuation && x.blocked && !localState,
      labels: l.meta?.[id]?.labels || [],
      found: reviewed ? { ...x, source: recheck || '历史复盘', status } : x,
    }
    ;(localState === 'hidden' ? hidden : found).push(task)
    return task
  }

  for (const x of data.extracted) {
    const key = linkKey(x)
    const s = bySession.get(key)
    if (!s) continue
    const existing = hubBySession
      .get(key)
      ?.find(
        (t) =>
          t.title.trim() === x.title &&
          !(
            t.status === 'done' &&
            (/:r[0-9a-f]{16}$/i.test(x.key) || Date.parse(x.updated_at) > Date.parse(t.updated_at))
          ),
      )
    const id = autoTaskId(x.agent, x.session, x.key)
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
    add(x, id, { reviewed, receipt, recheck, receiptAt })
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
    const id = sourceKey(agent, t.session_ref)
    knownIds.add(t.id)
    addToGroup(perSession, id, t)
    addToGroup(perAgent, agent, t)
  }
  for (const t of known) {
    track(t)
    if (t.session_ref) occupied.add(sourceKey(t.driver_agent || '', t.session_ref))
  }
  for (const link of l.links) occupied.add(linkKey(link))
  function include(x: Continuation) {
    const id = autoTaskId(x.agent, x.memory || x.review ? '' : x.session, x.key)
    if (
      knownIds.has(id) ||
      (x.session ? perSession.get(linkKey(x)) : perAgent.get(x.agent))?.some(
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
    const task = add(x, id, { continuation: x })
    track(task)
    known.push(task)
    return task
  }
  for (const s of sessions) {
    const x = sessionWork(s)
    if (!x) continue
    if (!occupied.has(sessionKey(s))) include(x)
    else {
      const linked = perSession.get(sessionKey(s)) || []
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
    memoryHistory.map(({ step }) => autoTaskId(step.agent, '', step.key)),
  )
  for (const item of data.review?.items || []) {
    const id = autoTaskId(item.agent, '', item.key)
    if (closedMemory.has(id) && !l.flags[id] && !l.pauses?.[id]) continue
    const x = reviewedWork(item, docs, hints)
    if (!x) continue
    const t = include(x)
    if (!t) continue
    for (const key of item.covers) {
      const id = autoTaskId(item.agent, '', key)
      // A separate manual decision makes the subtask independently actionable.
      if (!l.flags[id] && !l.pauses?.[id] && !l.meta?.[id] && !linksByTask.has(id)) covered.add(id)
    }
  }
  for (const x of newActions(data, docs, hints, known)) include(x)
  for (const x of hints) {
    if (!covered.has(autoTaskId(x.agent, '', x.key))) include(x)
  }
  found = combineMirrors(data, found)
  reconcile(data, found)
  const retiredWork = found.filter((t) => t.retired)
  found = found.filter((t) => !t.retired)
  return { found, hidden, memoryHistory, retiredWork, topics }
}
