import { pathKey } from './evidence'
import { watchId } from './projectLinks'
import type { Data, Job, Session, Task } from './store'
import { stable } from './upkeepModel'

const workspace = (s: Session) =>
  /^(?:[a-z]:[\\/]|\/)/i.test(s.workspace) ? pathKey(s.workspace).replace(/\/+$/, '') : ''
const near = (a: string, b: string, ms: number) => Math.abs(Date.parse(a) - Date.parse(b)) <= ms

type Endpoint = Session | Job
type Incident = { key: string; peer: Endpoint }

// A desktop SDK turn may be indexed by both clients. Keep the underlying
// records separate so per-client views, links and edits always use their own IDs.
export function findMirrors(data: Data, sessions: Session[], tasks: Task[]) {
  const local = data.local
  const incidents = new Map<Endpoint, Incident>()
  const duplicates = new Set<string>()
  const counterparts = new Map<string, Task>()
  const reserved = new Set([
    ...local.links.map((x) => x.task),
    ...local.notes.map((x) => x.task),
    ...(local.focus || []).map((x) => x.id),
  ])
  const tracked = new Set((local.tracking?.rules || []).map((x) => x.id))
  const linked = new Set([
    ...local.links.map((x) => JSON.stringify([x.agent, x.session])),
    ...data.hub.tasks
      .filter((t) => t.session_ref)
      .map((t) => JSON.stringify([t.driver_agent, t.session_ref])),
  ])
  const protectedSession = (s: Session) => linked.has(JSON.stringify([s.agent, s.id]))
  const pair = (a: Session, b: Endpoint) => {
    const key = stable(JSON.stringify(['run', a.agent, a.id, b.agent, b.id]))
    incidents.set(a, { key, peer: b })
    incidents.set(b, { key, peer: a })
  }
  const requests = new Map<string, Task[]>()
  for (const t of tasks) {
    if (!t.session_ref || !['myagents', 'claude-code'].includes(t.driver_agent || '')) continue
    const rows = requests.get(t.session_ref) || []
    rows.push(t)
    requests.set(t.session_ref, rows)
  }
  const eligible = (t: Task) =>
    t.found?.source === '用户请求' &&
    !!t.found.topic_order &&
    !t.found.status &&
    !t.found.blocked &&
    (t.status === 'unsure' || !!t.localState) &&
    !t.blocked &&
    !t.proof &&
    !t.conflict &&
    !t.hold &&
    !t.due &&
    !t.waiting_on &&
    !t.next_action &&
    !local.pauses?.[t.id] &&
    !local.meta?.[t.id] &&
    !reserved.has(t.id) &&
    !tracked.has(watchId(t))
  const claude = new Map<string, Session>()
  const identities = new Set<string>()
  const ambiguous = new Set<string>()
  for (const s of sessions) {
    if (s.agent !== 'claude-code' && s.agent !== 'myagents') continue
    const key = JSON.stringify([s.agent, s.id])
    if (identities.has(key)) ambiguous.add(s.id)
    identities.add(key)
    if (s.agent === 'claude-code') claude.set(s.id, s)
  }
  for (const s of sessions) {
    if (s.agent !== 'myagents' || ambiguous.has(s.id) || protectedSession(s)) continue
    if (s.state === 'failed' && s.detail === '本次自动执行失败') {
      const jobs = data.jobs.filter(
        (j) =>
          j.agent === s.agent &&
          j.status !== 'blocked' &&
          j.last?.session === s.id &&
          j.last.ok === false &&
          j.last.at &&
          near(j.last.at, s.updated_at, 0),
      )
      if (jobs.length === 1) pair(s, jobs[0])
    }
    if (!s.shared_sdk || !workspace(s)) continue
    const other = claude.get(s.id)
    if (!other || protectedSession(other) || workspace(s) !== workspace(other)) continue
    const rows = requests.get(s.id) || []
    for (const t of rows) {
      if (
        t.driver_agent !== s.agent ||
        !eligible(t) ||
        !t.title.trim() ||
        /…|\.\.\.$/.test(t.title)
      )
        continue
      const same = rows.filter((u) => u.title === t.title)
      const u = same.find((x) => x.driver_agent === other.agent)
      if (!u || same.length !== 2 || !eligible(u) || !near(t.updated_at, u.updated_at, 2000))
        continue
      // A previous explicit choice wins over an unclassified mirror. Never
      // propagate a flag or resolve two independent choices.
      if (!t.localState || !u.localState) {
        duplicates.add(u.localState ? t.id : u.id)
        counterparts.set(t.id, u)
        counterparts.set(u.id, t)
      }
      if (
        t.id === s.topicTask &&
        u.id === other.topicTask &&
        s.state === 'failed' &&
        other.state === 'failed' &&
        [s.detail, other.detail].every((v) => /^(最近一轮出现错误|本轮请求失败)$/.test(v)) &&
        Date.parse(s.updated_at) >= Date.parse(t.updated_at) &&
        Date.parse(other.updated_at) >= Date.parse(u.updated_at) &&
        near(s.updated_at, other.updated_at, 5000)
      )
        pair(s, other)
    }
  }
  return { duplicates, counterparts, incidents }
}
