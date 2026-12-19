import type { Data, Session, Task } from './store'
import { dedicated, watchId } from './projectLinks'

// Facts come from typed native messages. Neither a session name nor an
// assistant's suggestion can start a request. Hints never grant permissions.
export type WorkSignal = {
  at: number
  turn?: string
  kind: string
  flags: string[]
  version?: string
}
const intents = {
  release: '版本发布',
  upgrade: '本机升级',
  review: '复核工作记录',
  default: '界面默认行为',
}
type Intent = keyof typeof intents
const checks = {
  backup: '先核对备份和恢复办法',
  real: '仅在本次授权范围内用真实任务副本验证',
  private: '核查公开内容，排除私人配置和本地数据',
  format: '核对内容与原格式是否保留',
}
type Check = keyof typeof checks
const values = <T extends object>(x: T) => Object.keys(x) as (keyof T)[]
export type Round = {
  session: Session
  start: number
  last: number
  turn?: string
  intent?: Intent
  requests: number[]
  status: string
  check: Set<Check>
  carried: Check[]
  evidence?: WorkSignal
  activity?: WorkSignal
  hold: boolean
  limited: boolean
  gate: boolean
  simple: boolean
  probe: number[]
}
function split(session: Session, events: WorkSignal[], now: number) {
  const rows: Round[] = []
  let row: Round | undefined
  for (const e of events) {
    if (!Number.isFinite(e.at) || e.at > now + 30000 || !Array.isArray(e.flags)) continue
    if (e.kind === 'start' || (row?.turn && e.turn && row.turn !== e.turn)) {
      if (row) row.status = 'superseded'
      row = undefined
    }
    const has = (k: string) => e.flags.includes(k)
    if (!row && e.kind === 'activity' && e.turn) {
      // Background jobs can be interrupted without ever receiving a human prompt.
      row = {
        session,
        start: e.at,
        last: e.at,
        turn: e.turn,
        requests: [],
        status: 'open',
        check: new Set(),
        carried: [],
        hold: false,
        limited: false,
        gate: false,
        simple: false,
        probe: [],
        activity: e,
      }
      rows.push(row)
    } else if (e.kind === 'user') {
      if (!row || has('switch')) {
        if (row) row.status = 'superseded'
        row = {
          session,
          start: e.at,
          last: e.at,
          turn: e.turn,
          requests: [],
          status: 'open',
          check: new Set(),
          carried: [],
          hold: false,
          limited: false,
          gate: false,
          simple: true,
          probe: [],
        }
        rows.push(row)
      }
      row.last = e.at
      row.evidence = undefined
      if (!has('probe')) row.activity = undefined
      row.requests.push(e.at)
      if (has('probe')) row.probe.push(e.at)
      if (has('hold')) {
        row.hold = true
        row.check.clear()
      }
      if (has('override')) {
        row.limited = true
        row.check.clear()
      }
      if (has('gate')) row.gate = true
      row.simple &&= has('single') && row.requests.length === 1
      const kinds = values(intents).filter(has)
      if (kinds.length > 1 || (kinds.length && row.intent && row.intent !== kinds[0]))
        row.limited = true
      if (kinds.length) row.intent = kinds[0]
      for (const key of values(checks)) if (has(key)) row.check.add(key)
    } else if (row && e.at >= row.last) {
      row.last = e.at
      if (e.kind === 'answer') row.evidence = e
      else if (e.kind === 'activity') row.activity = e
      else if (e.kind === 'waiting') row.gate = true
      else if (['interrupted', 'failed', 'end'].includes(e.kind)) {
        row.status = e.kind
        row = undefined
      }
    }
  }
  return rows.filter(
    (r) => r.requests.length || ['interrupted', 'open', 'failed'].includes(r.status),
  )
}
export function corroborated(r: Round) {
  const a = r.evidence
  return !!(
    r.intent &&
    r.turn &&
    a &&
    a.turn === r.turn &&
    r.status === 'end' &&
    !r.hold &&
    !r.limited &&
    !r.gate &&
    a.flags.includes(r.intent) &&
    a.flags.includes('verified') &&
    !a.flags.includes('gap')
  )
}
export function guidance(r: Round) {
  if (r.hold) return ['本轮有暂停或缩小范围的要求，继续前先核对后续明确指令']
  if (r.limited) return ['要求发生变化，请以最新范围为准']
  const list: string[] = []
  if (r.gate) list.push('先核对前置条件，未满足时暂停')
  for (const k of r.check) list.push(checks[k])
  if (r.carried.length)
    list.push(
      '同目录有过类似核验，本次可参考「' +
        r.carried.map((k) => checks[k]).join('、') +
        '」。不扩大授权。',
    )
  if (r.intent === 'review') list.push('先核对后续记录与实际交付，只列证据不足或确需取舍的事项')
  if (r.intent === 'default') list.push('分别核对首次打开、切换和再次进入后的状态')
  if (r.status === 'interrupted')
    list.push('上轮中断，先核对已写入、已发送或已交付的部分，避免重复执行')
  return list
}
export function roundLabel(r: Round) {
  if (r.intent === 'release' && r.evidence?.version && corroborated(r))
    return '版本发布 · ' + r.evidence.version
  if (!r.requests.length) return '后台执行'
  return r.intent
    ? intents[r.intent]
    : r.hold
      ? '范围有变化'
      : r.check.size
        ? '核对交付要求'
        : '本轮请求'
}
export function rounds(sessions: Session[], signals: Data['work_signals'], now = Date.now()) {
  const list = sessions
    .flatMap((s) =>
      s.agent === 'codex' && Array.isArray(signals?.[s.id]) ? split(s, signals[s.id], now) : [],
    )
    .sort((a, b) => a.start - b.start)
  const history = new Map<string, Round[]>()
  for (const r of list) {
    const folder = dedicated(r.session.workspace)
    if (!folder || !r.intent) continue
    const key = JSON.stringify([folder, r.intent])
    const prior = history.get(key) || []
    if (r.limited || r.hold) {
      history.delete(key)
      continue
    }
    // A prior check is just a local suggestion, even within the same folder.
    // Never train on a later reply, on a suggestion, or solely on a file.
    for (const k of values(checks)) {
      if (r.check.has(k)) continue
      if (
        prior.some(
          (p) =>
            p.last < r.start &&
            r.start - p.last < 30 * 86400000 &&
            p.check.has(k) &&
            p.evidence?.flags.includes(k),
        )
      )
        r.carried.push(k)
    }
    if (corroborated(r)) history.set(key, [r, ...prior].slice(0, 16))
  }
  return list
}
export function attachWork(data: Data, sessions: Session[], recent: Task[]) {
  const list = rounds(sessions, data.work_signals)
  const byTime = new Map<string, Round | null>()
  const muted = new Set<Round>()
  const latest = new Map<string, Round>()
  const key = (id: string, at: number) => JSON.stringify([id, at])
  for (const r of list) {
    latest.set(r.session.id, r)
    for (const at of r.requests) {
      const id = key(r.session.id, at)
      byTime.set(id, byTime.has(id) ? null : r)
    }
  }
  for (const t of recent) {
    if (t.found?.agent !== 'codex' || !t.found.topic_order) continue
    const r = byTime.get(key(t.found.session, t.found.topic_order))
    if (!r) continue
    if (t.localState || t.pause || t.conflict || t.hold || t.status === 'done') {
      muted.add(r)
      continue
    }
    t.work = r
    if (r.hold || r.status === 'interrupted')
      t.hold = r.hold ? guidance(r)[0] : '本轮中断，先核对已完成的步骤'
  }
  return { latest, list, muted }
}

// Change presentation only. Keep manual choices, blocked tasks, commitments
// and conflicting or incomplete results in the regular queue.
export function canFold(t: Task, data: Data) {
  const r = t.work
  return !!(
    r &&
    r.simple &&
    corroborated(r) &&
    r.requests.length === 1 &&
    r.evidence &&
    r.evidence.at > r.start &&
    r.session.state === 'done' &&
    t.status === 'unsure' &&
    t.found?.source === '用户请求' &&
    !t.localState &&
    !t.pause &&
    !t.blocked &&
    !t.conflict &&
    !t.hold &&
    !t.waiting_on &&
    !t.due &&
    !t.proof &&
    !t.fileUpdate &&
    !t.next_action &&
    !t.continuation &&
    t.priority === 'medium' &&
    !data.local.meta?.[t.id] &&
    !data.local.links.some((x) => x.task === t.id) &&
    !data.local.notes.some((x) => x.task === t.id) &&
    !data.local.tracking?.rules.some((x) => x.id === watchId(t)) &&
    !data.local.marks.some(
      (x) => x.pinned && x.agent === r.session.agent && x.session === r.session.id,
    )
  )
}
