import type { Data, Session, Task } from './store'
import { stable, type Upkeep, upkeepRefs } from './upkeepModel'
import { safe } from './recall'

export type Rule = {
  id: string
  state: 'auto' | 'closed' | 'muted'
  target: string
  name: string
  due: string
}
export type Link = { id: string; name: string; basis: string }
export type Thread = {
  id: string
  name: string
  qualifier?: string
  tasks: Task[]
  sessions: Session[]
  bases: Set<string>
  solo: boolean
}
export type Inputs = {
  data: Data
  recent: Task[]
  upkeep: Upkeep[]
  sessions: Session[]
  taskSessions: (t: Task) => Session[]
  sessionTasks: (s: Session) => Task[]
  taskAgent: (t: Task) => string | undefined
}
export const digest = (...parts: unknown[]) => stable(JSON.stringify(parts))
export const watchId = (t: Task) => digest('task', t.id)
export const customId = (name: string) => digest('custom', normalize(name))
export const defaultRule = (id: string): Rule => ({
  id,
  state: 'auto',
  target: '',
  name: '',
  due: '',
})
const key = (agent: string, id: string) => JSON.stringify([agent, id])
const normalize = (s: string) => s.normalize('NFKC').trim().replace(/\s+/g, ' ').toLowerCase()
const unique = <T>(values: Iterable<T>) => {
  const rows = new Set(values)
  return rows.size === 1 ? [...rows][0] : undefined
}
const generic =
  /^(?:\.?(?:my[-_ ]?agents?|agents?|codex|dsh|claude(?:-code)?|opencode|workbuddy|doubao|gemini|default|workspace[s]?|projects?|repos?|code|src|desktop|documents?|users?|public|home|root|tmp|temp|downloads?|files?|data|logs|output|inbox|test|misc|chat|main|general|shared)|收件箱|(?:我的|本地|默认|全部|临时|个人|公共|共享|通用|其他|其它|未分类|未分配|日常|新建)?(?:项目集?|工作空间|工作区|工作台|任务|文件夹|资料|会话|目录|工作)?|桌面|下载|文档|杂项|测试|备忘|待办(?:事项)?|进度|规划|总结|复盘|文件|记忆|下一步|待确认|待验收|已完成|\d+)$/i
function label(raw?: string) {
  const name = (raw || '').trim()
  return name.length >= 2 &&
    name.length <= 80 &&
    !generic.test(name) &&
    !/[\\/@#?<>{}]/.test(name) &&
    safe(name, 80) === name
    ? name
    : ''
}
// The whole absolute path is the identity. Treat Windows case and slash
// differences as equivalent, but keep POSIX paths case sensitive.
export function dedicated(raw?: string) {
  let path = raw?.trim().replace(/\\/g, '/').replace(/\/+$/, '') || ''
  if (
    !/^(?:[a-z]:\/|\/(?!\/))[^/]/i.test(path) ||
    /(?:^|\/)\.{1,2}(?:\/|$)|\/\/|[\u0000-\u001f]/.test(path)
  )
    return ''
  if (/^[a-z]:\//i.test(path)) path = path.toLowerCase()
  if (/^(?:[a-z]:)?\/(?:users|home)\/[^/]+$/i.test(path)) return ''
  const leaf = path.split('/').at(-1)!
  return label(leaf) && !/^(?:\.|未命名|新建文件夹|临时目录|新建项目)/.test(leaf) ? path : ''
}
function add(map: Map<string, Set<string>>, id: string, value: string) {
  const values = map.get(id) || new Set<string>()
  values.add(value)
  map.set(id, values)
}

export function connectProjects(input: Inputs, rules: Map<string, Rule>) {
  const { data, recent, sessions, upkeep, taskSessions, sessionTasks } = input
  const hub = new Map<string, Link>(),
    names = new Map<string, Set<string>>()
  const saved = new Map<string, Link>(),
    assigned = new Map<string, Set<string>>()
  const explicitSessions = new Map<string, Set<string>>(),
    suggested = new Map<string, Set<string>>()
  const catalog = new Map<string, Link>()
  const register = (link: Link) => {
    catalog.set(link.id, link)
    add(names, normalize(link.name), link.id)
    return link
  }
  for (const p of data.hub.projects || []) {
    const name = label(p.name)
    if (name && p.id) hub.set(p.id, register({ id: digest('hub', p.id), name, basis: '中枢项目' }))
  }
  for (const u of upkeep) {
    if (u.kind !== 'project' || u.state !== 'active' || u.suggested || !label(u.title)) continue
    const refs = u.refs.filter((r) => r.kind === 'project' && hub.has(r.id))
    const link =
      refs.length === 1
        ? hub.get(refs[0].id)!
        : register({ id: digest('maintained', u.id), name: u.title, basis: '已保存的维护项目' })
    saved.set(link.id, link)
    for (const alias of u.aliases || []) if (label(alias)) add(names, normalize(alias), link.id)
    for (const r of upkeepRefs(u)) {
      if (r.kind === 'task') add(u.refs.includes(r) ? assigned : suggested, r.id, link.id)
      if (r.kind === 'session' && u.refs.includes(r))
        add(explicitSessions, key(r.agent, r.id), link.id)
    }
  }
  const links = new Map<string, Link>()
  const roots = new Map<string, string>(),
    anchors = new Map<string, Set<string>>()
  const confirmed = new Set<string>()
  const ambiguous = new Set<string>()
  function named(t: Task) {
    const title = t.continuation?.review?.title || t.title
    const parts = title.split(' · ')
    const name = parts.length > 1 && label(parts[0])
    if (!name) return
    const candidates = names.get(normalize(name))
    // A title by itself is not a project. Only a structured project label
    // from review/memory or an exact, previously established label qualifies.
    if (candidates?.size === 1)
      return { ...catalog.get([...candidates][0])!, basis: '明确的项目名' }
    if (!t.continuation?.review && !t.continuation?.memory) return
    if (candidates?.size) return
    return register({ id: digest('named', normalize(name)), name, basis: '复盘或记忆的项目名' })
  }
  // Establish labels independently of the order in which agents report tasks.
  for (const t of recent) if (t.continuation?.review || t.continuation?.memory) named(t)
  // A client sometimes has only a session title, before a checklist exists.
  // Require one complete leading project label, delimited like a heading.
  const headings = [...names].filter(
    ([name, ids]) =>
      ids.size === 1 && (/[\u3400-\u9fff]/.test(name) ? name.length >= 4 : name.length >= 6),
  )
  const byTitle = new Map<string, Link>()
  for (const s of sessions) {
    if (s.multipleTopics || !safe(s.title)) continue
    const name = normalize(s.title).replace(/^[【「《\[]/, '')
    const matches = headings.filter(([prefix]) => {
      if (
        name.startsWith(prefix) &&
        /^(?:$|[\s:：·|｜\-—/】」》\]])/.test(name.slice(prefix.length))
      )
        return true
      // Chinese titles often join a full project name directly to a verb.
      // Require a long, distinctive prefix for this unseparated form.
      const compact = prefix.replace(/[\s·—\-]/g, '')
      return (
        compact.length >= 9 &&
        /[\u3400-\u9fff]/.test(compact) &&
        name.replace(/[\s·—\-]/g, '').startsWith(compact)
      )
    })
    if (matches.length === 1) {
      const link = catalog.get([...matches[0][1]][0])!
      byTitle.set(key(s.agent, s.id), { ...link, basis: '会话标题中的完整项目名' })
    }
  }
  for (const t of recent) {
    const refs = taskSessions(t)
    const dirs = refs.map((s) => dedicated(s.workspace))
    const root =
      unique(dirs) ||
      (!dirs.length
        ? dedicated(t.continuation?.review?.workspace || t.continuation?.memory?.workspace)
        : '')
    if (root) roots.set(t.id, root)
    const rule = rules.get(watchId(t))
    const manual =
      rule?.target && rule.target !== 'solo'
        ? { id: rule.target, name: catalog.get(rule.target)?.name || rule.name, basis: '手动关联' }
        : undefined
    const direct = assigned.get(t.id)
    const via = new Set(refs.flatMap((s) => [...(explicitSessions.get(key(s.agent, s.id)) || [])]))
    let link = manual || hub.get(t.project_id)
    if (!link) {
      if ((direct?.size || 0) > 1) ambiguous.add(t.id)
      else link = saved.get(unique(direct || []) || '') || named(t)
    }
    if (!link && via.size > 1) ambiguous.add(t.id)
    if (
      !link &&
      !via.size &&
      !ambiguous.has(t.id) &&
      refs.length === 1 &&
      sessionTasks(refs[0]).length === 1 &&
      !t.project_id
    )
      link = byTitle.get(key(refs[0].agent, refs[0].id))
    if (!link && !ambiguous.has(t.id)) {
      const candidate = via.size ? via : suggested.get(t.id)
      // Weak matches from the maintenance index require corroboration. They
      // must never bridge two projects solely because they share a document.
      const match = saved.get(unique(candidate || []) || '')
      if (
        match &&
        (via.size ||
          normalize(t.title).startsWith(normalize(match.name) + ' · ') ||
          (root && normalize(root.split('/').at(-1)!) === normalize(match.name)))
      ) {
        link = { ...match, basis: via.size ? '已关联的项目会话' : '项目名与维护记录一致' }
      }
    }
    if (rule?.target === 'solo') {
      link = undefined
      ambiguous.add(t.id)
    }
    if (link) {
      links.set(t.id, link)
      if (root && !manual) {
        add(anchors, root, link.id)
        if (
          !manual &&
          t.continuation?.review?.files.some((file) => {
            const path = file.replace(/\\/g, '/')
            return (
              !/(?:^|\/)\.\.?(?:\/|$)/.test(path) &&
              (/^[a-z]:\//i.test(path) ? path.toLowerCase() : path).startsWith(root + '/')
            )
          })
        )
          confirmed.add(root)
      }
    }
    if (ambiguous.has(t.id) && root && rule?.target !== 'solo') add(anchors, root, '?')
  }
  const dirs = new Map<string, Link>()
  for (const s of sessions) {
    const path = dedicated(s.workspace)
    if (!path || dirs.has(path)) continue
    const ids = anchors.get(path)
    if (ids && (ids.size !== 1 || ids.has('?'))) continue
    const anchor = ids && catalog.get([...ids][0])
    const name = label(
      s.workspace
        .replace(/[\\/]+$/, '')
        .split(/[\\/]/)
        .at(-1),
    )
    if (!name) continue
    // Do not spread a single project found in a common working folder to
    // all of its unrelated conversations.
    if (anchor && normalize(name) !== normalize(anchor.name) && !confirmed.has(path)) continue
    dirs.set(path, {
      id: anchor?.id || digest('folder', path),
      name: anchor?.name || name,
      basis: confirmed.has(path) ? '复盘交付物所在目录' : '相同的完整目录',
    })
  }
  const threads = new Map<string, Thread>(),
    byTask = new Map<string, Thread>()
  const bySession = new Map<string, Thread[]>()
  const ensure = (link: Link, solo = false) => {
    let thread = threads.get(link.id)
    if (!thread) {
      thread = { id: link.id, name: link.name, bases: new Set(), tasks: [], sessions: [], solo }
      threads.set(link.id, thread)
    }
    thread.bases.add(link.basis)
    return thread
  }
  for (const t of recent) {
    const root = roots.get(t.id)
    const link = links.get(t.id) || (!ambiguous.has(t.id) && root ? dirs.get(root) : undefined)
    const choice = link || {
      id: digest('single', t.id),
      name: '单独跟进',
      basis: rules.get(watchId(t))?.target === 'solo' ? '手动分开' : '暂无唯一项目线索',
    }
    const thread = ensure(choice, !link)
    thread.tasks.push(t)
    byTask.set(t.id, thread)
    links.set(t.id, choice)
  }
  const unattached = new Map<string, { link: Link; rows: Session[] }>()
  for (const s of sessions) {
    const sid = key(s.agent, s.id)
    const attached = new Set(sessionTasks(s).map((t) => byTask.get(t.id)!))
    if (!attached.size && !s.multipleTopics) {
      const specific = explicitSessions.get(sid)
      const link = specific
        ? saved.get(unique(specific) || '')
        : byTitle.get(sid) || dirs.get(dedicated(s.workspace))
      if (link && threads.has(link.id)) attached.add(ensure(link))
      else if (link) {
        const pending = unattached.get(link.id) || { link, rows: [] }
        pending.rows.push(s)
        unattached.set(link.id, pending)
      }
    }
    for (const thread of attached) thread.sessions.push(s)
    if (attached.size) bySession.set(sid, [...attached])
  }
  // A project may consist exclusively of conversations. An empty checklist
  // is not grounds to create tasks or to infer that the work is complete.
  for (const { link, rows } of unattached.values())
    if (rows.length > 1) {
      const thread = ensure(link)
      thread.sessions = rows
      for (const s of rows) bySession.set(key(s.agent, s.id), [thread])
    }
  const sameNames = new Map<string, Thread[]>()
  for (const thread of threads.values()) {
    if (thread.solo) continue
    const name = normalize(thread.name),
      rows = sameNames.get(name) || []
    rows.push(thread)
    sameNames.set(name, rows)
  }
  for (const rows of sameNames.values())
    if (rows.length > 1) {
      const seen = new Set<string>()
      for (const p of rows.sort((a, b) => a.id.localeCompare(b.id))) {
        const dir = unique(p.sessions.map((s) => dedicated(s.workspace)))
        const parent = dir?.split('/').at(-2)
        const text =
          parent && !/^[a-z]:$/i.test(parent) && !/\/(?:home|users)\/[^/]+\/[^/]+$/i.test(dir!)
            ? safe(parent, 24)
            : ''
        p.qualifier = text && !seen.has(text) ? text : '分组 ' + (seen.size + 1)
        seen.add(p.qualifier)
      }
    }
  return { threads, byTask, bySession, links }
}
