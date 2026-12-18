import type { Data, Doc, Task } from './store'
import type { Continuation, ReviewItem } from './continuation'
import { localDay, memoryRef, stable } from './upkeepModel'

export type Observation = {
  kind: 'checked' | 'done' | 'open' | 'todo' | 'file'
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
}
export type Activity = {
  last?: string
  sweep?: string
  changed?: number
  sources?: number
  files?: number
  error?: string
  events: Observation[]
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
  /未|还没|没有|不通过|失败|取消|放弃|撤回|搁置|待(?:办|确认|测试|验收|定|补|审|修改|反馈)|等(?:我|你|待)|暂时|暂不|部分|初稿|草稿|仅|只完成|仍需|还需|还要|如(?:果|需)|计划|下一步|将要|将会|准备|打算|预计|建议|能否|是否|声称|据说|示例|例如|模板示范|不要|[?？]/
const stage =
  /验收|实测|评审|签署|签约|报送|付款|上线|发布|部署|交付|真机|侧载|反馈|审核|审批|联调|测试|确认/g

function verifiedStage(title: string, e: Observation) {
  if (e.kind === 'checked') return true
  for (const gate of title.match(stage) || []) {
    if (!e.text.includes(gate)) return false
  }
  return true
}

const pathKey = (s: string) => s.replaceAll('\\', '/').toLowerCase()
function evidenceTime(e: Observation) {
  const date = e.path?.match(/(?:^|\/)(20\d\d-\d\d-\d\d)\.md$/)?.[1]
  const at = Date.parse(e.at)
  if (!Number.isFinite(at) || at > Date.parse(e.seen) + 60_000) return 0
  // A journal imported today can contain a much older entry.
  return date ? Math.min(at, Date.parse(date + 'T23:59:59')) : at
}

function match(t: Task, e: Observation) {
  const link = t.continuation
  const memory = link?.memory
  const sameThread = !!e.session && t.driver_agent === e.agent && t.session_ref === e.session
  const sameDoc =
    !!memory &&
    !!e.path &&
    memory.agent === e.agent &&
    memory.workspace === e.workspace &&
    memory.path === e.path
  if (e.workspace && memory?.workspace && e.workspace !== memory.workspace) return 0
  const title = normalize(t.title)
  const line = normalize(e.text)
  const [project, ...parts] = t.title.split(' · ')
  const step = normalize(parts.join(' '))
  const question = normalize(e.request || '')
  const context = compact(e.context || '')
  if (!title) return 0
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
  if (e.agent && t.driver_agent===e.agent) {
    if (e.session && e.session===t.session_ref) return true
    const source=t.continuation?.memory || t.continuation?.review
    if (e.path && source?.path===e.path && source.workspace===e.workspace) return true
  }
  if (!t.continuation?.review && !t.continuation?.memory) return false
  const [label,...rest]=t.title.split(' · ')
  const project=compact(label)
  const step=normalize(rest.join(' '))
  const line=normalize(e.text)
  return project.length>=3 && step.length>=3 && line.includes(step) &&
    (line.includes(project) || compact(e.context||'')===project)
}

// Promote only explicit new hand-offs, including daily journals missed by
// the static topic reader. A later receipt reuses the original identity.
export function newActions(data: Data, docs: Doc[], hints: Continuation[], known: Task[]) {
  const actions = new Map<string, Continuation>()
  for (const e of data.activity?.events || []) {
    // A checkbox that predates the first scan has no live "todo" event.
    // Keep its original identity on completion, even after it leaves memoryWork.
    const checked = e.kind === 'checked' && !!e.path
    if (
      (!checked && e.kind !== 'todo') ||
      !e.agent ||
      !evidenceTime(e) ||
      !(checked ? normalize(e.text).length >= 3 : enough(normalize(e.text))) ||
      /已完成|已取消|已放弃|无需|不再|示例|例如|暂不|^无|^如果|^若|^建议|^考虑/.test(e.text)
    )
      continue
    const sameSource = (t: Task) =>
      t.driver_agent === e.agent &&
      (e.session ? t.session_ref === e.session : t.continuation?.memory?.workspace === e.workspace)
    if (
      known.some(
        (t) =>
          sameSource(t) &&
          [t.title, t.next_action || ''].some(
            (s) => normalize(s) === normalize(e.text) || normalize(s).endsWith(normalize(e.text)),
          ),
      )
    )
      continue
    const doc = e.path
      ? docs.find(
          (m) => m.source_id === e.agent && m.workspace === e.workspace && m.rel_path === e.path,
        )
      : undefined
    const hint =
      doc && hints.find((h) => h.memory?.id === doc.id && normalize(h.next) === normalize(e.text))
    if (checked && !doc) continue
    const key =
      hint?.key ||
      (doc
        ? 'memory-' +
          stable(JSON.stringify([doc.source_id, doc.workspace, doc.rel_path || doc.id, e.text]))
        : '') ||
      'review-live-' +
        stable(JSON.stringify([e.agent, e.session, e.workspace, e.path, normalize(e.text)]))
    const previous = data.review?.items.find((item) => item.agent === e.agent && item.key === key)
    if (previous && (previous.covers.length || previous.day > localDay(new Date(evidenceTime(e)))))
      continue
    if (checked && (!previous || actions.has(key))) continue
    const context =
      e.context && !/^\d{4}-\d{2}-\d{2}/.test(e.context) && !e.context.includes(e.text)
        ? e.context.slice(0, 34)
        : ''
    const item: ReviewItem = {
      agent: e.agent,
      session: e.session || '',
      key,
      path: e.path || '',
      workspace: e.workspace || '',
      status: checked ? 'done' : 'todo',
      title: previous?.title || hint?.title || (context ? context + ' · ' : '') + e.text,
      next: e.text,
      day: localDay(new Date(evidenceTime(e))),
      evidence:
        '增量复盘 · ' +
        (e.path || '会话') +
        (checked ? ' 已勾选完成 · ' + e.text : ' 记录了明确的下一步'),
      files: e.files,
      covers: [],
    }
    actions.set(key, {
      ...item,
      source: item.evidence,
      review: item,
      blocked: false,
      updated_at: e.at,
      memory: doc ? memoryRef(doc) : undefined,
    })
  }
  return [...actions.values()]
}

export function reconcile(data: Data, found: Task[]) {
  const events = data.activity?.events || []
  if (!events.length) return
  const pool = found.filter(
    (t) => t.found && !t.blocked && !t.localState && !data.local.pauses?.[t.id],
  )
  const tasks = pool.filter((t) => t.status !== 'done' || t.receipt || t.continuation?.review)
  const changes = new Map<Task, Observation>()
  for (const e of events) {
    const time = evidenceTime(e)
    if (!time) continue
    if (e.kind === 'file') {
      const path = pathKey(e.files[0] || '')
      for (const t of pool) {
        if (
          t.continuation?.review?.files.some((p) => pathKey(p) === path) ||
          pathKey(t.title + ' ' + (t.next_action || '')).includes(path)
        )
          t.fileUpdate = e
      }
      // A recorded, non-empty output can fulfil a literal "export this file"
      // request. It cannot prove testing, deployment or an external decision.
      const exports = tasks.filter(
        (t) =>
          t.fileUpdate === e &&
          time > Date.parse(t.updated_at) &&
          /^(?:请|帮我|麻烦|把)*(?:导出|生成|创建|保存)(?:文件)?[\s：:]*[a-z]:[\\/]/i.test(
            t.title,
          ) &&
          pathKey(t.title).endsWith(path) &&
          !t.continuation?.review,
      )
      if (exports.length === 1 && path && /\.(pdf|docx|pptx|xlsx|csv|png|mp4|html)$/i.test(path)) {
        const prev = changes.get(exports[0])
        if (!prev || time >= evidenceTime(prev)) changes.set(exports[0], e)
      }
      continue
    }
    let best = 0
    let matches: Task[] = []
    for (const t of tasks) {
      if (time < Date.parse(t.updated_at)) continue
      if (
        t.status === 'done' &&
        !t.receipt &&
        !changes.has(t) &&
        ((e.kind !== 'open' && e.kind !== 'todo') || time <= Date.parse(t.updated_at))
      )
        continue
      const score = match(t, e)
      if (!score || score < best) continue
      if (score > best) matches = []
      matches.push(t)
      best = score
    }
    if (matches.length !== 1) continue
    const t = matches[0]
    if (!authoritative(t,e)) continue
    const prev = changes.get(t)
    if (!prev || time >= evidenceTime(prev)) changes.set(t, e)
  }
  for (const [t, e] of changes) {
    const done = e.kind === 'done' || e.kind === 'checked' || e.kind === 'file'
    const proof =
      '增量复盘 · ' +
      localDay(new Date(evidenceTime(e))) +
      ' · ' +
      (e.path || e.agent || (e.kind === 'file' ? '已核实指定文件生成' : '关联记录')) +
      ' · ' +
      e.text
    t.status = done ? 'done' : 'todo'
    t.progress = done ? 100 : 0
    t.receipt = done ? proof : undefined
    t.updated_at = e.at
    t.next_action = done ? proof : e.text
    t.summary = proof
    t.proof = e
    t.found = { ...t.found!, source: proof, status: t.status }
    if (t.continuation) {
      t.continuation = { ...t.continuation, source: proof, status: t.status }
    }
  }
}
