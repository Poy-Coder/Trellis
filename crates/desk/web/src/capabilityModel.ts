import type { Alert, Desk, Task, Data } from './store'
import type { Inputs, Thread } from './projectLinks'
import { localDay, stable } from './upkeepModel'

export const kinds = { skill: '技能', plugin: '插件', mcp: 'MCP 服务', rule: '指令', hook: 'Hook' }
export const modes: Record<string, string> = {
  found: '发现文件',
  enabled: '配置启用',
  disabled: '配置停用',
  cache: '仅缓存',
  registered: '已登记',
  manual: '仅手动',
  brief: '仅名称',
  inherit: '未单独设置',
}
export const actions: Record<string, string> = {
  visible: '开场列出',
  read: '按需读取',
  invoke: '已调用',
  ok: '调用成功',
  fail: '调用失败',
  expired: '已到期',
  incompatible: '不兼容',
  missing: '缺少依赖',
  available: '恢复可用',
  connected: '已连接',
  disconnected: '连接中断',
  updated: '有新版本',
}
export type Entry = {
  id: string
  agent: string
  kind: keyof typeof kinds
  name: string
  scope: string
  origin: string
  mode: string
  description: string
  version: string
  parent: string
  fingerprint: string
  bytes: number
  first: string
  changed: string
  previous: string
  expires: string
  issue: string
  tools: string[]
  unverified?: boolean
}
export type Usage = {
  agent: string
  session: string
  at: string
  kind: string
  name: string
  action: string
  ref_id: string
  id: string
  tool: string
  task: string
  version: string
  code: string
  chars?: number | null
  tokens?: number | null
  duration_ms?: number | null
  model?: string
  relevant: boolean
  report: boolean
}
type Source = {
  agent: string
  scope: string
  kind: string
  at: string
  partial: boolean
  error: string
  coverage: string
  through?: string
  sampled: number
  indexed?: number
  overrides?: Record<string, string>
}
type Feedback = {
  phase: string
  project: string
  version: string
  signal: 'useful' | 'skip' | 'keep'
  at: string
}
export type Preference = {
  feedback?: Feedback[]
  aliases?: string
  mute?: boolean
  protect?: boolean
  projects?: string[]
  excluded?: string[]
  tasks?: string[]
  dismissed?: string[]
  jobs?: string[]
  until?: string
  ignored?: string
  due?: string
}
export const operations = {
  check: '复核',
  update: '更新',
  cleanup: '清理',
  optimize: '优化',
  repair: '修复',
  enable: '启用',
  disable: '停用',
  restore: '恢复',
}
export const progress = {
  todo: '待接手',
  doing: '处理中',
  blocked: '需要协助',
  review: '待验收',
  done: '已验收',
  cancelled: '已撤回',
}
export type Operation = keyof typeof operations
export type Order = {
  id: string
  status: keyof typeof progress
  summary: string
  revision: number
  created_at: string
  updated_at: string
  restores?: string
  attempt?: number
  claim_id?: string
  reported_at?: string
  returned?: string
  decision?: string
  note?: string
  request_id?: string
  target: Pick<
    Entry,
    'name' | 'agent' | 'scope' | 'kind' | 'mode' | 'origin' | 'version' | 'fingerprint'
  > & {
    entry: string
    scope_ref?: string
    action: Operation
    protected: boolean
    dependents: number
  }
}
export function suggestedAction(e: Capability): Operation {
  if (e.fault) return 'repair'
  if (e.problems.some((p) => p.startsWith('可复核新版'))) return 'update'
  if (e.idle) return 'optimize'
  if (e.mode === 'cache' && !e.protected) return 'cleanup'
  return 'check'
}
export const pending = (o: Order) => o.status !== 'done' && o.status !== 'cancelled'
export function compareOrder(o: Order, e: Capability | undefined, sources: Source[]) {
  const t = o.target
  if (
    e &&
    (e.id !== t.entry ||
      e.agent !== t.agent ||
      e.origin !== t.origin ||
      (t.scope_ref !== undefined && e.scope !== t.scope_ref))
  )
    return '安装来源不一致，等待核对原位置'
  const source = sources.find(
    (s) =>
      s.kind === 'inventory' &&
      s.agent === t.agent &&
      (t.scope_ref !== undefined
        ? s.scope === t.scope_ref
        : e
          ? s.scope === e.scope
          : !s.scope && !t.scope),
  )
  if (!source || source.error || source.partial) return '来源尚未完整核对'
  const since = o.reported_at || (o.status === 'review' ? o.updated_at : o.created_at)
  if (!(Date.parse(source.at) > Date.parse(since)))
    return o.reported_at || o.status === 'review'
      ? '最近盘点早于本次回报，等待重新核对'
      : '等待下一次盘点'
  if (!e) return '原位置未再发现，请核对是否迁移或移除'
  const diff = [
    e.mode !== t.mode && '开关或登记状态变化',
    e.version !== t.version && '版本变化',
    e.fingerprint !== t.fingerprint && '入口内容变化',
  ].filter(Boolean)
  return diff.join(' · ') || '盘点未发现版本、开关或入口变化'
}
export type Inventory = {
  revision: number
  items: Entry[]
  rules: Record<string, Preference>
  events: Usage[]
  sources: Source[]
  roots: Record<string, string>
}
export type Capability = Entry & {
  rule: Preference
  events: Usage[]
  calls: Usage[]
  last?: Usage
  read?: Usage
  visible?: Usage
  children: Entry[]
  siblings: Entry[]
  duplicates: Entry[]
  protected: boolean
  stale: boolean
  fault: string
  problems: string[]
  signature: string
  review: boolean
  fresh: boolean
  matching: string
  topics: string[]
  dependencies: Task[]
  used: Task[]
  idle: boolean
  contrary: Map<string, { at: string; title: string; id: string }>
  scoped: Map<string, string>
}
const topics: Record<string, RegExp> = {
  演示文稿: /pptx?|presentation|幻灯片|路演|演示文稿|汇报课件/i,
  表格: /xlsx?|excel|spreadsheet|报表|表格|工作簿|预算|台账|数据透视|csv/i,
  公文: /公文|红头|报送稿|正式通知|发文|gov-doc/i,
  文档: /docx?|word文档|documents?\b|文档|手册|排版|成稿/i,
  扫描识别: /\bocr\b|扫描件|文字识别|图片转文字|图转表/i,
  PDF: /pdf|便携式文档/i,
  浏览器: /browser|playwright|网页操作|浏览器|自动填表|网页采集/i,
  视频: /视频|video|字幕|剪辑/i,
  图片: /图片生成|生图|imagegen|图像生成|制作海报|绘图/i,
  法规: /法律|法规|法条|legal|司法解释/i,
  邮件: /email|邮件|gmail|信箱/i,
  发布: /github|发版|发布版本|版本发布|release\b/i,
  音频: /音频|录音|转写|audio/i,
}
const words = (s: string) => Object.keys(topics).filter((k) => topics[k].test(s))
const lower = (s: string) => s.normalize('NFKC').toLowerCase().trim()
const key = (...s: string[]) => JSON.stringify(s)
const byTime = (a: Usage, b: Usage) => b.at.localeCompare(a.at)
const use = (v: Usage) => ['invoke', 'ok', 'fail'].includes(v.action)
const groupKey = (agent: string, kind: string, name: string) => key(agent, kind, name)
const sessionKey = (e: Usage) => key(e.agent, e.session)
const aliases = (r: Preference) =>
  r.aliases
    ?.split(/[,，、\s/]+/)
    .map(lower)
    .filter((x) => x.length >= 2) || []
const phase = (t: Task) => stable(key(t.id, t.status, t.next_action || ''))
export function feedbackKey(e: Capability, t: Task, project: string) {
  return {
    phase: phase(t),
    project: stable(project || t.id),
    version: stable(key(e.agent, e.scope, e.origin, e.version, e.fingerprint)),
  }
}
export function feedbackFor(e: Capability, t: Task, project: string) {
  const current = feedbackKey(e, t, project)
  return e.rule.feedback?.find(
    (f) =>
      f.phase === current.phase && f.project === current.project && f.version === current.version,
  )
}
export function withFeedback(e: Capability, t: Task, project: string, signal: Feedback['signal']) {
  const prev = feedbackFor(e, t, project)
  const feedback = [
    { ...feedbackKey(e, t, project), signal, at: new Date().toISOString() },
    ...(e.rule.feedback || []).filter((r) => r !== prev),
  ].slice(0, 64)
  return signal === 'keep' && project
    ? { feedback, projects: [...new Set([...(e.rule.projects || []), project])] }
    : { feedback }
}
const day = 86_400_000

export function buildCapabilities(
  input: Inputs,
  graph: {
    threads: Map<string, Thread>
    byTask: Map<string, Thread>
    bySession: Map<string, Thread[]>
  },
  alerts: Alert[],
  now = Date.now(),
) {
  const inv = input.data.capabilities
  const orders = input.data.hub.capability_orders || []
  const activeOrders = new Map(orders.filter(pending).map((o) => [o.target.entry, o]))
  const checked = new Map<string, string>()
  for (const o of orders)
    if (o.status === 'done' && !checked.has(o.target.entry))
      checked.set(o.target.entry, localDay(new Date(o.updated_at)))
  for (const o of activeOrders.values()) {
    if (o.status !== 'review' && o.status !== 'blocked') continue
    alerts.push({
      key: 'capability-order:' + o.id,
      kind: '能力复核',
      rank: 1,
      what: o.target.name,
      why: operations[o.target.action] + ' · ' + progress[o.status],
      reasonKey: o.status + o.revision,
      date: o.updated_at,
      agent: o.target.agent,
      panel: { type: 'capability', id: o.target.entry },
    })
  }
  const items = inv?.items || [],
    sources = inv?.sources || []
  const today = localDay(new Date(now))
  const all = new Map<string, Entry[]>(),
    names = new Map<string, Entry[]>(),
    children = new Map<string, Entry[]>()
  const entries = new Map(items.map((e) => [e.id, e]))
  function add(map: Map<string, Entry[]>, k: string, e: Entry) {
    const group = map.get(k) || []
    if (!group.includes(e)) group.push(e)
    map.set(k, group)
  }
  for (const e of items) {
    add(all, key(e.kind, e.name), e)
    if (e.parent) add(children, e.parent, e)
    add(names, groupKey(e.agent, e.kind, e.name), e)
    const parent = entries.get(e.parent)
    if (parent && e.kind === 'skill')
      add(names, groupKey(e.agent, e.kind, parent.name.split('@')[0] + ':' + e.name), e)
  }
  const assignments = new Map<string, Usage[]>()
  const eventEntry = new Map<string, string>()
  const seen = new Set<string>()
  const events: Usage[] = []
  const taskById = new Map(input.recent.map((t) => [t.id, t]))
  const taskBySession = new Map<string, Task[]>()
  for (const t of input.recent) {
    const refs = new Set(input.taskSessions(t).map((s) => key(s.agent, s.id)))
    if (t.session_ref && t.driver_agent) refs.add(key(t.driver_agent, t.session_ref))
    for (const k of refs) {
      const list = taskBySession.get(k) || []
      list.push(t)
      taskBySession.set(k, list)
    }
  }
  function eventTask(v: Usage) {
    const link = taskById.get(v.task)
    if (v.task)
      return link &&
        (input.taskAgent(link) === v.agent || taskBySession.get(sessionKey(v))?.includes(link))
        ? link
        : undefined
    const list = taskBySession.get(sessionKey(v))
    return list?.length === 1 ? list[0] : undefined
  }
  const unassigned: Usage[] = []
  for (const v of [...(inv?.events || [])].sort(
    (a, b) => Number(b.report) - Number(a.report) || byTime(a, b),
  )) {
    if (seen.has(v.id)) continue
    seen.add(v.id)
    events.push(v)
    const direct = entries.get(v.ref_id)
    let list = names.get(groupKey(v.agent, v.kind, v.name)) || []
    if (!v.ref_id && list.some((x) => x.mode !== 'cache'))
      list = list.filter((x) => x.mode !== 'cache')
    if (!v.ref_id && v.version && list.some((x) => x.version === v.version))
      list = list.filter((x) => x.version === v.version)
    if (v.ref_id) list = direct && list.includes(direct) ? [direct] : []
    else if (list.length > 1 || list[0]?.scope) {
      const ps = graph.bySession.get(sessionKey(v)) || []
      const exact = list.filter((e) => e.scope && ps.length === 1 && ps[0].id === e.scope)
      list = exact.length ? exact : list.filter((e) => !e.scope)
    }
    if (list.length !== 1) {
      unassigned.push(v)
      continue
    }
    const id = list[0].id
    eventEntry.set(v.id, id)
    const rows = assignments.get(id) || []
    rows.push(v)
    assignments.set(id, rows)
  }
  events.sort(byTime)
  const maintenance = new Set<string>()
  for (const j of input.data.jobs || []) {
    if (j.mode === 'recurring' && j.status !== 'done')
      for (const sid of j.sessions) maintenance.add(key(j.agent, sid))
  }
  const decisions = new Map<string, { at: string; title: string; id: string }[]>()
  for (const d of [...input.data.local.notes, ...input.data.hub.memory_docs]) {
    for (const id of new Set([d.task, ...(d.task_ids || [])])) {
      const pr = id && graph.byTask.get(id)
      if (!pr || pr.solo) continue
      for (const line of d.content.slice(0, 4096).split(/\r?\n/)) {
        const m = line
          .trim()
          .match(
            /^(?:决定[：: ]*)?(?:停用|废弃|不再使用|停止使用)[「“"]([^」”"]{2,80})[」”"](?:$|[。 ，,])/,
          )
        if (!m) continue
        const k = key(d.source_id, lower(m[1])),
          list = decisions.get(k) || []
        list.push({ at: d.captured_at, title: pr.id, id: d.id })
        decisions.set(k, list)
      }
    }
  }
  const byId = new Map<string, Capability>()
  const inventory = items.map((e) => {
    const rule = inv?.rules[e.id] || {}
    const scoped = new Map<string, string>()
    if (!e.scope)
      for (const src of sources) {
        if (src.agent !== e.agent || src.kind !== 'inventory' || !src.scope) continue
        if (src.error || src.partial) scoped.set(src.scope, 'unverified')
        else if (src.overrides?.[e.id]) scoped.set(src.scope, src.overrides[e.id])
      }
    const src = sources.find(
      (s) => s.agent === e.agent && s.scope === e.scope && s.kind === 'inventory',
    )
    const report = sources.find((s) => s.agent === e.agent && s.kind === 'report')
    const rows = (assignments.get(e.id) || []).sort(byTime)
    const calls = rows.filter(use),
      visible = rows.find((v) => v.action === 'visible'),
      read = rows.find((v) => v.action === 'read')
    const used = [...new Set(calls.map(eventTask).filter((t): t is Task => !!t))]
    const dependencies = (rule.tasks || [])
      .flatMap((id) => taskById.get(id) || [])
      .filter((t) => t.status !== 'done')
    const protect = !!(
      rule.protect ||
      rule.projects?.length ||
      dependencies.length ||
      rule.jobs?.length ||
      calls.some((v) => maintenance.has(sessionKey(v))) ||
      used.some((t) => t.status !== 'done')
    )
    const stale = !!src?.error || !!e.unverified
    const siblings = (all.get(key(e.kind, e.name)) || []).filter((x) => x !== e)
    const duplicates = siblings.filter(
      (x) =>
        x.agent === e.agent &&
        (!x.scope || !e.scope || x.scope === e.scope) &&
        !['cache', 'disabled'].includes(x.mode) &&
        !['cache', 'disabled'].includes(e.mode) &&
        ((!x.parent && !e.parent) || entries.get(x.parent)?.name === entries.get(e.parent)?.name),
    )
    const current = rows.filter(
      (v) =>
        (!v.version || !e.version || v.version === e.version) &&
        (v.version || !e.changed || v.at >= e.changed),
    )
    const failures = current.find((v) =>
      ['expired', 'incompatible', 'missing', 'available', 'ok'].includes(v.action),
    )
    const connection = current.find((v) =>
      ['disconnected', 'connected', 'ok', 'available'].includes(v.action),
    )
    const health =
      failures && ['expired', 'incompatible', 'missing'].includes(failures.action)
        ? failures
        : connection?.action === 'disconnected'
          ? connection
          : undefined
    const fault =
      e.expires && e.expires < today ? '已过有效期' : health ? actions[health.action] : ''
    const problems: string[] = []
    if (e.issue && e.issue !== '仅手动调用') problems.push(e.issue)
    const contrary = new Map<string, { at: string; title: string; id: string }>()
    for (const d of decisions.get(key(e.agent, lower(e.name))) || []) {
      if ((contrary.get(d.title)?.at || '') < d.at) contrary.set(d.title, d)
    }
    if (contrary.size) problems.push('项目已决定停用')
    if (duplicates.length) {
      problems.push(
        duplicates.every((d) => d.fingerprint && d.fingerprint === e.fingerprint)
          ? '同名 · 入口相同'
          : '同名 · 待比对',
      )
    }
    if (
      calls.length >= 2 &&
      calls[0].action === 'fail' &&
      calls[1].action === 'fail' &&
      calls[0].code === calls[1].code &&
      calls[0].session !== calls[1].session &&
      calls[0].version === calls[1].version &&
      (!e.version || !calls[0].version || e.version === calls[0].version) &&
      Date.parse(calls[1].at) > now - 30 * day
    ) {
      problems.push(
        (
          { network: '网络', permission: '权限', timeout: '超时', dependency: '依赖' } as Record<
            string,
            string
          >
        )[calls[0].code] || '连续失败',
      )
    }
    const updated = rows.find((v) => v.action === 'updated')
    if (updated?.version && updated.version !== e.version && updated.at > (e.changed || ''))
      problems.push('可复核新版 ' + updated.version)
    const through = Date.parse(report?.through || '')
    const idle = !!(
      report &&
      !report.error &&
      now - through <= day &&
      through - Date.parse(report.coverage) >= 60 * day &&
      visible &&
      !protect &&
      !stale &&
      !['cache', 'disabled'].includes(e.mode) &&
      !rows.some(
        (v) => (use(v) || v.action === 'read') && Date.parse(v.at) >= through - 60 * day,
      ) &&
      new Set(
        rows
          .filter(
            (v) =>
              v.report &&
              v.relevant &&
              v.action === 'visible' &&
              Date.parse(v.at) >= through - 60 * day &&
              Date.parse(v.at) <= through,
          )
          .map(sessionKey),
      ).size >= 10
    )
    if (idle) problems.push('建议缩小范围')
    const due = rule.due && rule.due <= today && rule.due > (checked.get(e.id) || '')
    if (due) problems.push('复核到期')
    if (fault) problems.unshift(fault)
    const matching = lower([e.name, e.description, rule.aliases, ...e.tools].join(' '))
    const signature = stable(
      key(
        e.id,
        e.fingerprint,
        e.version,
        e.mode,
        ...problems,
        ...duplicates.map((x) => x.fingerprint),
        rule.due || '',
        ...dependencies.map((t) => t.id),
      ),
    )
    const review =
      !!problems.length &&
      rule.ignored !== signature &&
      !(rule.until && rule.until > today) &&
      !stale &&
      e.mode !== 'cache'
    const cap: Capability = {
      ...e,
      rule,
      events: rows,
      calls,
      last: calls[0],
      read,
      visible,
      matching,
      topics: words(matching),
      siblings,
      duplicates,
      scoped,
      children: children.get(e.id) || [],
      stale,
      protected: protect,
      dependencies,
      used,
      problems,
      fault,
      signature,
      review,
      idle,
      contrary,
      fresh: Date.parse(e.changed || e.first) > now - 7 * day,
    }
    byId.set(e.id, cap)
    if (
      !activeOrders.has(e.id) &&
      review &&
      ((fault && dependencies.some((t) => !t.pause && ['todo', 'doing'].includes(t.status))) ||
        problems.includes('复核到期'))
    ) {
      alerts.push({
        key: 'capability:' + e.id,
        kind: '能力复核',
        rank: 1,
        what: e.name,
        why: [fault || '复核到期', ...dependencies.slice(0, 2).map((t) => t.title)].join(' · '),
        reasonKey: signature,
        date: due ? rule.due! : health?.at || e.changed || e.first,
        agent: e.agent,
        panel: { type: 'capability', id: e.id },
      })
    }
    return cap
  })
  return {
    inventory,
    byId,
    events,
    unassigned,
    sources,
    eventTask,
    orders,
    activeOrders,
    eventEntry,
  }
}
export function matchesCapability(e: Capability, raw: string) {
  const q = lower(raw)
  return (
    !q ||
    e.matching.includes(q) ||
    lower(e.origin).includes(q) ||
    e.agent.includes(q) ||
    words(q).some((t) => e.topics.includes(t))
  )
}
export function canRecommend(e: Capability, project: string, chosen = false) {
  return (
    !e.fault &&
    !e.rule.mute &&
    !e.stale &&
    !['disabled', 'cache', 'unverified'].includes(e.scoped.get(project) || e.mode) &&
    (!e.scope || e.scope === project) &&
    !e.rule.excluded?.includes(project) &&
    !e.contrary.has(project) &&
    (e.kind === 'skill' || e.kind === 'mcp' || e.kind === 'plugin') &&
    (chosen || !e.duplicates.some((x) => !x.scope || x.scope === project))
  )
}
export function suggestions(d: Desk, t: Task, target = d.taskAgent(t), handoff = false) {
  const p = d.projects.byTask.get(t.id),
    project = p && !p.solo ? p.id : ''
  const query = lower([t.title, t.next_action, ...t.labels].join(' '))
  const tags = words(query)
  const action =
    /制作|写|做|整理|排版|更新|汇总|统计|核对|起草|提取|识别|生成|查询|设计|分析|创建|修改|编制|校对|转成|导出|复核|处理|发布|准备|绘制|编写|测试|检查|抓取|采集|翻译|create|draft|generate|build|export|review|update|parse|convert/.test(
      query,
    )
  const list = []
  for (const original of d.capabilities.inventory) {
    const e = original.scoped.has(project)
      ? { ...original, mode: original.scoped.get(project)! }
      : original
    const explicit = (x: Capability) =>
      x.rule.tasks?.includes(t.id) || (project && x.rule.projects?.includes(project))
    const chosen =
      !!explicit(e) && !e.duplicates.some((other) => explicit(d.capabilities.byId.get(other.id)!))
    if (
      (target && e.agent !== target) ||
      !canRecommend(e, project, chosen) ||
      feedbackFor(e, t, project)?.signal === 'skip' ||
      e.rule.dismissed?.includes(phase(t))
    )
      continue
    if (
      !handoff &&
      e.calls.some((v) => d.capabilities.eventTask(v)?.id === t.id && v.action !== 'fail')
    )
      continue
    const bound = e.rule.tasks?.includes(t.id)
    const named =
      (lower(e.name).length >= 3 && query.includes(lower(e.name))) ||
      aliases(e.rule).some((x) => query.includes(x))
    const matching = e.topics.filter((x) => tags.includes(x))
    const prior = e.calls.find((v) => {
      if (v.action !== 'ok') return false
      const old = d.capabilities.eventTask(v)
      return (
        old &&
        old.id !== t.id &&
        old.status === 'done' &&
        (matching.some((x) => topics[x].test(old.title)) || old.title === t.title)
      )
    })
    if (!bound && !named && !prior && !(matching.length && action)) continue
    const preferred = project && e.rule.projects?.includes(project)
    const old = prior && d.capabilities.eventTask(prior)
    const same = old && project && d.projects.byTask.get(old.id)?.id === project
    const why = bound
      ? '任务依赖'
      : preferred
        ? '此项目优先'
        : same
          ? '同项目曾成功调用'
          : prior
            ? '同类任务曾成功调用'
            : named
              ? '名称或别名匹配'
              : matching.slice(0, 2).join('、') + '用途匹配'
    const score =
      (bound ? 100 : 0) +
      (preferred ? 60 : 0) +
      (same ? 50 : prior ? 35 : 0) +
      (named ? 30 : 0) +
      matching.length * 8 +
      (e.mode === 'enabled' ? 3 : 0) +
      (e.kind === 'skill' ? 2 : 0)
    list.push({ e, why, score, old })
  }
  return list.sort((a, b) => b.score - a.score || a.e.name.localeCompare(b.e.name)).slice(0, 3)
}
export const dismissPhase = phase
export function capabilityQuestion(d: Desk, agent: string, q: string) {
  const tags = words(q)
  const history =
    !!tags.length &&
    /(?:以前|之前|上次).{0,15}(?:怎么做|用什么|用过|用的|靠什么|用哪个|如何|怎么处理)/.test(q)
  if (
    !history &&
    !/技能|插件|能力库|工具.{0,6}(?:闲置|过期|重复)|上下文.{0,6}(?:占用|影响)|(?:哪个|哪些).{0,5}agent.{0,8}(?:能|可以|适合)|\b(mcp|skills?|plugins?|hooks?)\b/i.test(
      q,
    )
  )
    return
  const query = q.match(/[「“"]([^」”"]+)[」”"]/)?.[1] || ''
  const kindsIn = q.match(/插件|技能|mcp|hook/i)?.[0].toLowerCase()
  const available = /(可以|能做|能用|能处理|适合|可用)/.test(q)
  const specified =
    agent ||
    ['codex', 'workbuddy', 'myagents', 'claude-code'].find((a) =>
      lower(q).includes(a.replace('-', ' ')),
    )
  const idle = /闲置|没用|未使用|没怎么用|不常用|未调用/.test(q)
  const cached = /缓存/.test(q)
  const list = d.capabilities.inventory
    .filter(
      (e) =>
        (!specified || e.agent === specified) &&
        (cached ? e.mode === 'cache' : e.mode !== 'cache') &&
        (!available || (!e.fault && !e.stale && e.mode !== 'disabled')) &&
        (!kindsIn || kinds[e.kind].toLowerCase().includes(kindsIn)) &&
        (!query || matchesCapability(e, query)) &&
        (!tags.length || tags.some((t) => e.topics.includes(t))) &&
        (!idle || e.idle) &&
        (!/过期|失效/.test(q) || e.fault) &&
        (!/重复|同名/.test(q) || e.duplicates.length) &&
        (!history || e.calls.some((c) => c.action === 'ok')) &&
        (idle || !/用过|调用过/.test(q) || e.last) &&
        (!/占用/.test(q) || e.visible || e.read),
    )
    .sort((a, b) => (b.last?.at || '').localeCompare(a.last?.at || ''))
  const summary = list.length
    ? '找到 ' +
      list.length +
      ' 项。' +
      (history
        ? '按用途查到了有成功调用记录的能力。打开详情可核对当时的会话、任务和产物。'
        : idle
          ? '只列出有完整观察记录、符合低频条件的能力。'
          : '可查看来源和使用依据。')
    : history
      ? '未找到可对应的成功调用。可在「技能与插件」按用途找候选。'
      : idle
        ? '没有达到低频判断条件的能力。缺少连续使用记录时会保留为未知。'
        : '没有找到符合条件的记录。可在「技能与插件」重新盘点或按用途查找。'
  return {
    summary,
    context: '',
    items: list.slice(0, 25).map((e) => ({
      title: e.name,
      agent: e.agent,
      label: kinds[e.kind],
      at: e.last?.at || e.changed || e.first,
      panel: { type: 'capability' as const, id: e.id },
      detail: [modes[e.mode], e.problems[0], e.last ? actions[e.last.action] : '使用情况未知']
        .filter(Boolean)
        .join(' · '),
    })),
  }
}

// Only compare direct observations for matching tasks. A listing is never
// counted as loading. A missing token meter is never converted to zero.
export function maintenanceSample(d: Desk, e: Capability, o: Order) {
  const cutoff = Date.parse(o.reported_at || (o.status === 'review' ? o.updated_at : ''))
  const start = Date.parse(o.created_at)
  if (!Number.isFinite(cutoff) || e.id !== o.target.entry || e.agent !== o.target.agent || e.stale)
    return
  const groups = new Map<string, { before: Map<string, number>; after: Map<string, number> }>()
  let missing = 0
  const later = d.capabilities.orders.filter(
    (x) => x.id !== o.id && x.target.entry === o.target.entry && Date.parse(x.created_at) > cutoff,
  )
  const end = Math.min(cutoff + 30 * day, ...later.map((x) => Date.parse(x.created_at)))
  for (const v of e.events) {
    if (!v.report || v.agent !== e.agent || v.action !== 'read') continue
    const at = Date.parse(v.at)
    const before = at < start && at >= start - 30 * day
    if (!before && !(at > cutoff && at <= end)) continue
    const t = d.capabilities.eventTask(v),
      p = t && d.projects.byTask.get(t.id)
    const tags = t && words(t.title).sort()
    if (
      !p ||
      p.solo ||
      !tags?.length ||
      !v.model ||
      !v.session ||
      !v.version ||
      v.ref_id !== e.id ||
      v.version !== (before ? o.target.version : e.version) ||
      v.tokens == null
    ) {
      missing++
      continue
    }
    const id = key(p.id, v.model, ...tags)
    if (!groups.has(id)) groups.set(id, { before: new Map(), after: new Map() })
    const bucket = groups.get(id)![before ? 'before' : 'after']
    bucket.set(v.session, (bucket.get(v.session) || 0) + v.tokens)
  }
  const pairs = Array.from(groups.values()).flatMap((g) => {
    for (const s of g.before.keys())
      if (g.after.has(s)) {
        g.before.delete(s)
        g.after.delete(s)
        missing += 2
      }
    if (!g.before.size || !g.after.size) {
      missing += g.before.size + g.after.size
      return []
    }
    const avg = (a: Map<string, number>) =>
      Math.round([...a.values()].reduce((p, n) => p + n, 0) / a.size)
    return [{ before: avg(g.before), after: avg(g.after), n: g.before.size, m: g.after.size }]
  })
  return { pairs, missing }
}

export function pendingRescans(data: Data, seen: Set<string>) {
  if (data.hub.server.demo || !data.capabilities) return []
  const keys: string[] = []
  for (const o of data.hub.capability_orders || []) {
    const at = o.reported_at || (o.status === 'review' ? o.updated_at : '')
    const id = o.id + '/' + o.revision + '/' + at
    if (!at || o.status !== 'review' || seen.has(id)) continue
    const entry = data.capabilities.items.find((v) => v.id === o.target.entry)
    const scope = o.target.scope_ref ?? entry?.scope ?? (o.target.scope ? undefined : '')
    const src = data.capabilities.sources.find(
      (s) => s.kind === 'inventory' && s.agent === o.target.agent && s.scope === scope,
    )
    if (src && Date.parse(src.at) > Date.parse(at)) continue
    keys.push(id)
  }
  return keys
}
