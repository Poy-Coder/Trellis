import { watchId } from './projectLinks'
import { localDeliveries, type Delivery } from './deliveries'
import type { Data, Doc, Task } from './store'
import { exportTarget, pathKey, personalCheck, requestTime, sameDeliverable } from './evidence'
import type { Continuation, ReviewItem } from './continuation'
import { localDay, memoryRef, stable } from './upkeepModel'

export type Observation = {
  kind:
    | 'checked'
    | 'done'
    | 'open'
    | 'todo'
    | 'file'
    | 'decision'
    | 'cancel'
    | 'defer'
    | 'stop'
    | 'request'
  agent?: string
  session?: string
  workspace?: string
  path?: string
  source?: string
  context?: string
  request?: string
  text: string
  files: string[]
  at: string
  seen: string
  role?: 'user' | 'assistant'
  precision?: 'session' | 'day' | 'event'
  sequence?: number
  request_at?: string
  historical?: boolean
  summary_only?: boolean
}
export type Activity = {
  revision?: string
  indexed?: number
  deliveries?: Delivery[]
  delivery_error?: string
  last?: string
  sweep?: string
  coverage?: {
    checked: number
    pending: number
    partial: number
    summary_restricted?: number
    summary_missing?: number
    unreadable: number
    total_unknown: boolean
    windows: number
    body_budget_mib?: number
  }
  changed?: number
  sources?: number
  files?: number
  error?: string
  products?: { path: string; at: string }[]
  events: Observation[]
}

// A normal state poll does not carry the local evidence cache.
export async function withEvidence(
  summary: Omit<Activity, 'events'>,
  current: Activity | null | undefined,
  read: () => Promise<Pick<Activity, 'revision' | 'events'>>,
): Promise<Activity> {
  if (!summary.revision) return { ...summary, events: [] }
  if (current?.revision === summary.revision) return { ...summary, events: current.events }
  try {
    return { ...summary, ...(await read()) }
  } catch {
    return {
      ...summary,
      revision: undefined,
      events: current?.events || [],
      error: '暂时无法读取复盘依据，稍后自动重试',
    }
  }
}

const compact = (s: string) => s.toLowerCase().replace(/[^\p{L}\p{N}]/gu, '')
const normalize = (s: string) =>
  compact(
    s
      .replace(/^(?:请|帮我|麻烦|请帮我|继续|把)+/, '')
      .replace(
        /已经完成|已完成|已经|完成了|已(?=提交|验收|部署|修复|发布|交付|上线|确认|生成)|验收通过|测试通过|评审通过/g,
        (s) => (s.endsWith('通过') ? s.slice(0, -2) : ''),
      ),
  )
const enough = (s: string) =>
  s.length >= 5 && !/^(?:这个|那个|上面|继续|当前|本次|刚才|本轮|全部|所有)/.test(s)
const uncertain =
  /未|还没|没有|不通过|失败|取消|放弃|撤回|搁置|待(?:办|确认|测试|验收|定|补|审|修改|反馈)|等(?:我|你|待)|暂时|暂不|部分|仅|只完成|仍需|还需|还要|如(?:果|需)|计划|下一步|将要|将会|准备|打算|预计|建议|能否|是否|声称|据说|示例|例如|模板示范|不要|[?？]/
const stage =
  /验收|实测|评审|签署|签约|报送|付款|上线|发布|部署|交付|真机|侧载|反馈|审核|审批|联调|测试|确认/g

function verifiedStage(title: string, e: Observation) {
  if (e.kind === 'checked') return true
  for (const gate of title.match(stage) || []) {
    if (!e.text.includes(gate)) return false
  }
  return true
}

function evidenceTime(e: Observation) {
  const date = e.path?.match(/(?:^|\/)(20\d\d-\d\d-\d\d)\.md$/)?.[1]
  const at = Date.parse(e.at)
  if (!Number.isFinite(at) || at > Date.parse(e.seen) + 60_000) return 0
  // A journal imported today can contain a much older entry.
  return date ? Math.min(at, Date.parse(date + 'T23:59:59')) : at
}

const absolute = (p: string) => /^(?:[a-z]:[\\/]|\/)/i.test(p)
const workspaceKey = (p: string) => (absolute(p) ? pathKey(p).replace(/\/+$/, '') : '')
const sameOrigin = (t: Task, e: Observation) =>
  !!e.session &&
  ((t.driver_agent === e.agent && t.session_ref === e.session) ||
    t.otherOrigins?.some((r) => r.agent === e.agent && r.session === e.session))

// Only collapse explicit mirrors with the same dated step and the very same
// set of deliverable paths. Independent requests, edits and rounds stay apart.
export function combineMirrors(data: Data, found: Task[]) {
  const local = data.local
  const reserved = new Set((local.tracking?.rules || []).map((r) => r.id))
  const groups = new Map<string, Task[]>()
  for (const t of found) {
    const r = t.continuation?.review
    if (
      !r?.session ||
      !r.agent ||
      !r.files?.length ||
      !r.files.every(absolute) ||
      !r.next ||
      !enough(normalize(r.title)) ||
      !r.day ||
      t.found?.topic_order ||
      t.blocked ||
      t.conflict ||
      t.retired
    )
      continue
    const key = JSON.stringify([
      r.day,
      workspaceKey(r.workspace),
      r.title.trim(),
      r.next.trim(),
      r.status,
      [...new Set(r.files.map(pathKey))].sort(),
    ])
    const items = groups.get(key) || []
    items.push(t)
    groups.set(key, items)
  }
  const merged = new Set<Task>()
  for (const group of groups.values()) {
    if (group.length < 2 || new Set(group.map((t) => t.driver_agent)).size !== group.length)
      continue
    if (
      group.some(
        (t) =>
          t.localState ||
          local.pauses?.[t.id] ||
          local.meta?.[t.id] ||
          local.links.some((l) => l.task === t.id) ||
          reserved.has(watchId(t)) ||
          local.notes.some((n) => n.task === t.id),
      )
    )
      continue
    const [first, ...others] = group.sort((a, b) => a.id.localeCompare(b.id))
    first.otherOrigins = others.map((t) => t.continuation!.review!)
    for (const t of others) merged.add(t)
  }
  return merged.size ? found.filter((t) => !merged.has(t)) : found
}

function match(t: Task, e: Observation) {
  const link = t.continuation
  const memory = link?.memory
  const sameThread = sameOrigin(t, e)
  const sameDoc =
    !!memory &&
    !!e.path &&
    memory.agent === e.agent &&
    memory.workspace === e.workspace &&
    memory.path === e.path
  if (e.workspace && memory?.workspace && e.workspace !== memory.workspace) return 0
  const root = workspaceKey(link?.review?.workspace || '')
  const other = workspaceKey(e.workspace || '')
  if (root && other && root !== other) return 0
  const title = normalize(t.title)
  const line = normalize(e.text)
  const [project, ...parts] = t.title.split(' · ')
  const step = normalize(parts.join(' '))
  const question = normalize(e.request || '')
  const context = e.session ? '' : compact(e.context || '')
  if (!title) return 0
  const shortAnswer =
    sameThread &&
    title === question &&
    /^(?:已完成|已经完成|已解决|已处理|完成了)[。！!.\s]*$/.test(e.text)
  if (!sameDeliverable(t.title, shortAnswer ? e.request || '' : e.text)) return 0
  if (e.request_at && sameThread && (t.found?.source === '用户请求' || t.found?.topic_order)) {
    const anchor = Date.parse(e.request_at),
      round = requestTime(t.found)
    if (
      !Number.isFinite(anchor) ||
      !Number.isFinite(round) ||
      anchor < round ||
      (question === title && anchor !== round)
    )
      return 0
  }
  if (
    (e.kind === 'done' || e.kind === 'checked') &&
    personalCheck.test(t.title + ' ' + (t.next_action || '')) &&
    e.role !== 'user'
  )
    return 0
  if (e.kind === 'checked' && t.continuation?.review?.covers.length) return 0
  if (
    e.kind === 'done' &&
    (uncertain.test(e.text) ||
      /还有问题|但是|不过|尚需|需修改|待修改|待返工/.test(e.text) ||
      !verifiedStage(t.title, e))
  )
    return 0
  // Link a short terminal response only to its exact, single request.
  if (
    sameThread &&
    !link?.review &&
    enough(title) &&
    title === question &&
    e.kind === 'done' &&
    /^(?:已完成|已经完成|已解决|已处理|完成了)[。！!.\s]*$/.test(e.text)
  )
    return 6
  if (!line) return 0
  if (
    sameThread &&
    title === question &&
    enough(title) &&
    e.kind === 'done' &&
    /^(?:已完成|已经完成|已处理|已生成|已修复|已导出|已交付)/.test(e.text) &&
    line.length >= 4 &&
    title.endsWith(line)
  )
    return 5
  if (sameDoc && (step === line || normalize(t.next_action || '') === line)) return 6
  if (title === line && (sameThread || sameDoc || enough(title))) return 5
  if (enough(title) && line.includes(title)) return 4
  if (
    step &&
    (sameDoc ||
      (compact(project).length >= 3 &&
        (line.includes(compact(project)) || context.includes(compact(project)))))
  ) {
    if (step.length >= 3 && line.includes(step)) return 4
  }
  return 0
}

// Rank all candidates first so a duplicate title remains ambiguous. Only a
// direct source or an explicit project and stage may change the derived lane.
// A matching title from another session can instead go to human review.
function authoritative(t: Task, e: Observation) {
  if (sameOrigin(t, e)) return true
  if (e.agent && t.driver_agent === e.agent) {
    const source = t.continuation?.memory || t.continuation?.review
    if (e.path && source?.path === e.path && source.workspace === e.workspace) return true
  }
  if (!t.continuation?.review && !t.continuation?.memory) return false
  const [label, ...rest] = t.title.split(' · ')
  const project = compact(label)
  const step = normalize(rest.join(' '))
  const line = normalize(e.text)
  return (
    project.length >= 3 &&
    step.length >= 3 &&
    line.includes(step) &&
    (line.includes(project) || (!e.session && compact(e.context || '') === project))
  )
}

// Promote only explicit new hand-offs, including daily journals missed by
// the static topic reader. A later receipt reuses the original identity.
export function newActions(data: Data, docs: Doc[], hints: Continuation[], known: Task[]) {
  const actions = new Map<string, Continuation>()
  const visible = new Set(data.sessions.map((s) => JSON.stringify([s.agent, s.id])))
  const sourceKey = (agent?: string, session?: string, workspace?: string) =>
    JSON.stringify([agent, session || '', session ? '' : workspace])
  const bySource = new Map<string, Task[]>()
  for (const t of known) {
    for (const id of new Set([
      sourceKey(t.driver_agent, t.session_ref),
      sourceKey(t.driver_agent, '', t.continuation?.memory?.workspace),
    ])) {
      const group = bySource.get(id) || []
      group.push(t)
      bySource.set(id, group)
    }
  }
  const byDoc = new Map(
    docs.map((m) => [JSON.stringify([m.source_id, m.workspace, m.rel_path]), m]),
  )
  const activeHints = new Map(
    hints.map((h) => [
      JSON.stringify([h.memory?.id, normalize(h.next.replace(/^等待本人实测。/, ''))]),
      h,
    ]),
  )
  const items = new Map(
    (data.review?.items || []).map((i) => [JSON.stringify([i.agent, i.key]), i]),
  )

  for (const e of [...(data.activity?.events || [])].sort(compareEvidence)) {
    // A checkbox that predates the first scan has no live "todo" event.
    // Keep its original identity on completion, even after it leaves memoryWork.
    const checked = e.kind === 'checked' && !!e.path
    const oldRequest =
      e.kind === 'request' &&
      e.historical &&
      e.role === 'user' &&
      !!e.session &&
      !visible.has(JSON.stringify([e.agent, e.session]))
    if (
      (!checked && !oldRequest && e.kind !== 'todo') ||
      !e.agent ||
      !evidenceTime(e) ||
      !(checked ? normalize(e.text).length >= 3 : enough(normalize(e.text))) ||
      /已完成|已取消|已放弃|无需|不再|示例|例如|暂不|^无|^如果|^若|^建议|^考虑/.test(e.text)
    )
      continue
    const sameSource = (t: Task) =>
      t.driver_agent === e.agent &&
      !(oldRequest && t.found?.topic_order && Date.parse(e.at) !== requestTime(t.found)) &&
      (e.session ? t.session_ref === e.session : t.continuation?.memory?.workspace === e.workspace)
    if (
      bySource
        .get(sourceKey(e.agent, e.session, e.workspace))
        ?.some(
          (t) =>
            sameSource(t) &&
            [t.title, t.next_action || ''].some(
              (s) =>
                sameDeliverable(s, e.text) &&
                (normalize(s) === normalize(e.text) || normalize(s).endsWith(normalize(e.text))),
            ),
        )
    )
      continue
    const doc = e.path ? byDoc.get(JSON.stringify([e.agent, e.workspace, e.path])) : undefined
    const hint = doc && activeHints.get(JSON.stringify([doc.id, normalize(e.text)]))
    // Curated memory already has a date-aware parser. An old snapshot
    // cannot re-create a retired action or bypass a manual grouping.
    if (doc && !checked && !/(?:^|[\\/])20\d\d-\d\d-\d\d\.md$/i.test(e.path || '')) continue
    if (checked && !doc) continue
    const key =
      hint?.key ||
      (doc
        ? 'memory-' +
          stable(JSON.stringify([doc.source_id, doc.workspace, doc.rel_path || doc.id, e.text]))
        : '') ||
      'review-live-' +
        stable(
          JSON.stringify([
            e.agent,
            e.session,
            e.workspace,
            e.path,
            normalize(e.text),
            ...(oldRequest ? [e.at] : []),
          ]),
        )
    const previous = items.get(JSON.stringify([e.agent, key]))
    if (previous && (previous.covers.length || previous.day > localDay(new Date(evidenceTime(e)))))
      continue
    if (checked && (!previous || actions.has(key))) continue
    const context =
      !e.session &&
      e.context &&
      !/^\d{4}-\d{2}-\d{2}/.test(e.context) &&
      !e.context.includes(e.text)
        ? e.context.slice(0, 34)
        : ''
    const item: ReviewItem = {
      agent: e.agent,
      session: e.session || '',
      key,
      path: e.path || '',
      workspace: e.workspace || '',
      status: checked ? 'done' : oldRequest ? 'unsure' : 'todo',
      title:
        previous?.title || hint?.title || (context && !oldRequest ? context + ' · ' : '') + e.text,
      next: e.text,
      day: localDay(new Date(evidenceTime(e))),
      evidence:
        (oldRequest
          ? '历史请求 · 尚无足够的完成依据 · '
          : e.historical
            ? '历史补查 · '
            : '增量复盘 · ') +
        (e.path || '会话') +
        (checked ? ' 已勾选完成 · ' + e.text : oldRequest ? '' : ' 记录了明确的下一步'),
      files: e.files,
      covers: [],
    }
    actions.set(key, {
      ...item,
      source: item.evidence,
      review: item,
      blocked: false,
      updated_at: e.at,
      topic_order: oldRequest ? Date.parse(e.at) : undefined,
      memory: doc ? memoryRef(doc) : undefined,
    })
  }
  return [...actions.values()]
}

const positive = (e: Observation) => e.kind === 'done' || e.kind === 'checked' || e.kind === 'file'

function compareEvidence(a: Observation, b: Observation) {
  return (
    evidenceTime(a) - evidenceTime(b) ||
    (a.sequence || 0) - (b.sequence || 0) ||
    Number(a.kind === 'checked') - Number(b.kind === 'checked') ||
    JSON.stringify([a.source, a.agent, a.session, a.path, a.kind, a.text]).localeCompare(
      JSON.stringify([b.source, b.agent, b.session, b.path, b.kind, b.text]),
    )
  )
}

const onlySummary = (e: Observation) =>
  !!(e.summary_only || (e.session && e.precision === 'session' && !e.role))
function supersedes(a: Observation, b: Observation) {
  if (onlySummary(a)) return false
  const sameSource = a.source && a.source === b.source
  const sameFile = a.path && a.path === b.path && a.agent === b.agent && a.workspace === b.workspace
  // Stable message order within the same read, never the list traversal order.
  if (
    sameSource &&
    a.at === b.at &&
    a.sequence !== undefined &&
    b.sequence !== undefined &&
    a.sequence !== b.sequence
  )
    return a.sequence > b.sequence
  if (sameFile && a.kind === 'checked' && b.kind === 'todo' && a.text === b.text && a.at === b.at)
    return true
  if (a.precision === 'session' && b.precision !== 'session') return false
  if (!sameSource && (a.precision === 'session' || b.precision === 'session')) return false
  if (a.precision === 'day' || b.precision === 'day')
    return localDay(new Date(evidenceTime(a))) > localDay(new Date(evidenceTime(b)))
  return evidenceTime(a) > evidenceTime(b)
}

export function reconcile(data: Data, found: Task[]) {
  const events = data.activity?.events || []
  if (!events.length && !data.activity?.deliveries?.length) return
  const locked = new Set(
    (data.local.tracking?.rules || [])
      .filter((r) => r.state === 'closed' || r.state === 'muted')
      .map((r) => r.id),
  )
  const pool = found.filter(
    (t) =>
      t.found &&
      !t.blocked &&
      !t.localState &&
      !data.local.pauses?.[t.id] &&
      !locked.has(watchId(t)),
  )
  const tasks = pool.filter((t) => t.status !== 'done' || t.receipt || t.continuation?.review)
  // Limit comparison to direct thread/document matches and titles whose
  // normalized prefix occurs in the public line. Full checks still apply.
  const threads = new Map<string, Task[]>(),
    docs = new Map<string, Task[]>(),
    prefixes = new Map<string, Task[]>()
  const add = (map: Map<string, Task[]>, key: string, t: Task) => {
    const group = map.get(key) || []
    group.push(t)
    map.set(key, group)
  }
  const direct = (agent?: string, sid?: string) => JSON.stringify([agent, sid])
  for (const t of tasks) {
    if (t.session_ref) add(threads, direct(t.driver_agent, t.session_ref), t)
    for (const origin of t.otherOrigins || []) add(threads, direct(origin.agent, origin.session), t)
    const ref = t.continuation?.memory || t.continuation?.review
    if (ref?.path) add(docs, JSON.stringify([t.driver_agent, ref.workspace, ref.path]), t)
    for (const text of new Set([
      normalize(t.title),
      normalize(t.title.split(' · ').slice(1).join(' ')),
    ])) {
      if (text.length >= 3) add(prefixes, text.slice(0, 3), t)
    }
  }
  function candidates(e: Observation) {
    const rows = new Set<Task>(e.session ? threads.get(direct(e.agent, e.session)) : undefined)
    if (e.path)
      for (const t of docs.get(JSON.stringify([e.agent, e.workspace, e.path])) || []) rows.add(t)
    const line = normalize(e.text)
    for (let i = 0; i + 3 <= line.length; i++) {
      for (const t of prefixes.get(line.slice(i, i + 3)) || []) rows.add(t)
    }
    return rows
  }
  const changes = new Map<Task, Observation[]>()
  const collect = (t: Task, e: Observation) => {
    const list = changes.get(t) || []
    list.push(e)
    changes.set(t, list)
  }
  localDeliveries(data, tasks, collect)
  for (const e of events) {
    if (e.kind === 'decision' || e.kind === 'request') continue
    const time = evidenceTime(e)
    if (!time) continue
    if (e.kind === 'file') {
      const path = pathKey(e.files[0] || '')
      if (!path) continue
      for (const t of pool) {
        if (
          t.continuation?.review?.files.some((p) => pathKey(p) === path) ||
          pathKey(t.title + ' ' + (t.next_action || '')).includes(path) ||
          exportTarget(t.title) === path
        ) {
          if (!t.fileUpdate || compareEvidence(t.fileUpdate, e) < 0) t.fileUpdate = e
        }
      }
      const exports = tasks.filter(
        (t) =>
          time > Date.parse(t.updated_at) &&
          exportTarget(t.title) === path &&
          !t.continuation?.review,
      )
      if (exports.length === 1) collect(exports[0], e)
      continue
    }
    let best = 0
    let matches: Task[] = []
    for (const t of candidates(e)) {
      if (time < Date.parse(t.updated_at) || (t.receiptAt && time <= Date.parse(t.receiptAt)))
        continue
      if (t.status === 'done' && !t.receipt && time <= Date.parse(t.updated_at)) continue
      if (
        ['cancel', 'stop', 'defer'].includes(e.kind) &&
        (e.role !== 'user' ||
          !e.session ||
          t.driver_agent !== e.agent ||
          t.session_ref !== e.session ||
          (normalize(e.text) !== normalize(t.title) &&
            normalize(e.text) !== normalize(t.next_action || '')))
      )
        continue
      const score = match(t, e)
      if (!score || score < best) continue
      if (score > best) matches = []
      matches.push(t)
      best = score
    }
    if (matches.length > 1 && e.request_at && e.session) {
      const exact = matches.filter(
        (t) =>
          e.agent === t.driver_agent &&
          e.session === t.session_ref &&
          normalize(e.request || '') === normalize(t.title) &&
          t.found &&
          requestTime(t.found) === Date.parse(e.request_at!),
      )
      if (exact.length === 1) matches = exact
    }
    if (matches.length === 1 && authoritative(matches[0], e)) collect(matches[0], e)
  }
  for (const [t, rows] of changes) {
    const sorted = rows.sort(compareEvidence)
    const rest = sorted.filter((e) => !sorted.some((other) => other !== e && supersedes(other, e)))
    rest.reverse()
    const yes = rest.find((e) => positive(e) && !onlySummary(e)) || rest.find(positive),
      no = rest.find((e) => !positive(e))
    // An unresolved contradiction must not authorize dependent work. Keep
    // both references available, even when several clients echoed one side.
    if (yes && no) {
      t.conflict = [yes, no]
      t.status = 'todo'
      t.progress = 0
      t.receipt = undefined
      t.next_action = '核对完成与返工记录，再继续这一步'
      t.summary = '完成依据有冲突，已保留两条来源'
      t.found = { ...t.found!, status: t.status, source: t.summary }
      if (t.continuation)
        t.continuation = { ...t.continuation, status: t.status, source: t.summary }
      continue
    }
    const e = yes || no
    if (!e || onlySummary(e)) continue
    if (e.kind === 'cancel' || e.kind === 'defer' || e.kind === 'stop') {
      t.retired = {
        event: e,
        reason:
          e.kind === 'cancel' ? '用户已取消' : e.kind === 'stop' ? '用户已停止执行' : '用户已暂缓',
      }
      continue
    }
    const done = positive(e)
    if (t.status === 'done' && !t.receipt && done) continue
    const proof =
      (e.historical ? '历史补查 · ' : '增量复盘 · ') +
      localDay(new Date(evidenceTime(e))) +
      ' · ' +
      (e.path ||
        e.agent ||
        (e.source?.startsWith('release:')
          ? '本机发布脚本'
          : e.kind === 'file'
            ? '已核实指定文件生成'
            : '关联记录')) +
      ' · ' +
      e.text
    t.status = done ? 'done' : 'todo'
    t.progress = done ? 100 : 0
    t.receipt = done ? proof : undefined
    t.updated_at = e.at
    t.next_action = done ? proof : e.text
    t.summary = proof
    t.proof = e
    const seen = new Set([JSON.stringify([e.agent, e.session, e.path])])
    t.corroboration = rest.filter((other) => {
      if (onlySummary(other) || positive(other) !== done || !other.agent || !other.session)
        return false
      const key = JSON.stringify([other.agent, other.session, other.path])
      if (seen.has(key)) return false
      seen.add(key)
      return true
    })
    t.found = { ...t.found!, source: proof, status: t.status }
    if (t.continuation) t.continuation = { ...t.continuation, source: proof, status: t.status }
  }
}
