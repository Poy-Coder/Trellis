import type { Desk, Doc, Job, Task, Panel, Session } from './store'

export const kinds = {
  server: '服务器',
  site: '网站',
  service: '服务',
  process: '进程',
  project: '项目',
  other: '其他',
} as const
export const sourceKinds = {
  memory: '记忆',
  job: '计划',
  session: '会话',
  task: '任务',
  project: '项目',
} as const
export type UpkeepRef = {
  kind: keyof typeof sourceKinds
  id: string
  agent: string
  workspace?: string
  path?: string
}
export type Upkeep = {
  id: string
  title: string
  kind: keyof typeof kinds
  owner: string
  agent: string
  note: string
  days: number
  last: string
  state: 'active' | 'paused' | 'archived' | 'ignored'
  refs: UpkeepRef[]
  // Recomputed at sync, separate from the user's saved links and revision.
  automatic?: UpkeepRef[]
  updated: string
  history: { date: string; note: string }[]
  suggested?: boolean
  aliases?: string[]
  inferred?: boolean
}
export const upkeepModel = (d: Desk): Upkeep[] => d.upkeep
export const upkeepRefs = (u: Upkeep) => (u.automatic ? [...u.refs, ...u.automatic] : u.refs)
export const credential =
  /-----BEGIN .{0,32}PRIVATE KEY|(?:api[_ -]?key|authorization|password|passwd|secret|token|cookie|密钥|密码|口令|验证码)\s*["']?\s*[=:：]\s*\S|(?:bearer|basic)\s+[a-z0-9+/_=.-]{6,}|\b(?:sk-|gh[pousr]_|github_pat_|xox[baprs]-)[\w-]{6,}|[a-z]+:\/\/[^/\s]+@/i
export function localDay(d = new Date()) {
  return [
    d.getFullYear().toString().padStart(4, '0'),
    String(d.getMonth() + 1).padStart(2, '0'),
    String(d.getDate()).padStart(2, '0'),
  ].join('-')
}
export function reviewDue(u: Upkeep): string {
  if (u.suggested || u.state !== 'active' || !u.days) return ''
  if (!u.last) return localDay(new Date(u.updated))
  const date = new Date(u.last + 'T12:00:00')
  date.setDate(date.getDate() + u.days)
  return localDay(date)
}
export function memoryRef(m: Doc): UpkeepRef {
  return { kind: 'memory', agent: m.source_id, id: m.id, workspace: m.workspace, path: m.rel_path }
}
export function sameRef(a: UpkeepRef, b: UpkeepRef) {
  if (a.kind !== b.kind) return false
  if (a.kind === 'task' || a.kind === 'project') return a.id === b.id
  if (a.agent !== b.agent) return false
  if (a.kind === 'memory') {
    if ((a.workspace || '') !== (b.workspace || '')) return false
    if (a.path || b.path) return a.path === b.path
  }
  return a.id === b.id
}
// The key is derived from a source and a stable topic, never from a memory
// snapshot UUID, an excerpt or an execution timestamp.
export function stable(s: string) {
  let a = 2166136261,
    b = 5381
  for (let i = 0; i < s.length; i++) {
    a = Math.imul(a ^ s.charCodeAt(i), 16777619)
    b = Math.imul(b, 33) ^ s.charCodeAt(i)
  }
  return 'hint:' + (a >>> 0).toString(16).padStart(8, '0') + (b >>> 0).toString(16).padStart(8, '0')
}
const unit = (agent: string, folder = '') => JSON.stringify([agent, (folder || '').toLowerCase()])
function scopeOwner(text: string) {
  return text.match(
    /(?:^|[，。 、*：\n])([\u4e00-\u9fff]{2,4})(?:所在多\s*AI|负责(?:按|维护|运维|更新|管理|此|本))/imu,
  )?.[1]
}
function publicTitle(title: string) {
  const t = title.split(/[（(｜|—「:：]/)[0].trim()
  if (
    t.length < 2 ||
    t.length > 42 ||
    /[@\\/#?%\x60]|[a-z0-9]\.[a-z0-9]|[a-z0-9_-]{25}|\d{6}|[\u0000-\u001f]|口令|密钥|凭据|密码|token|secret|auth|cookie|passw|api.?key/i.test(
      t,
    )
  )
    return ''
  return t
}
type Kind = Upkeep['kind']
type Hint = { name: string; kind: Kind; note: string }
function topics(m: Doc): Hint[] {
  const out: Hint[] = []
  const title = m.title || '',
    head = publicTitle(title),
    text = m.content || ''
  const add = (name: string, kind: Kind, note: string) => {
    if (name) out.push({ name, kind, note })
  }
  if (/^(个人主页|个人网站|个人博客|作品集网站|企业官网|公司官网)(?:$|[\s（:：—-])/.test(title))
    add(title.match(/^[\u4e00-\u9fff]+/)![0], 'site', '跟进内容更新、发布记录和上线后的核对。')
  if (/^(?:云服务器|服务器运维|主机运维|服务器维护|VPS)(?:$|[\s（:：—-])/i.test(title))
    add(head, 'server', '跟进维护窗口、变更和复核记录。')
  if (
    /(?:阿里云\s*ECS|云服务器\s*ECS)/i.test(text) ||
    /^#{1,4} .{0,30}\bECS\b.{0,15}(?:安全|加固|服务器|巡检|迁移)/im.test(text)
  )
    add('ECS 云服务器', 'server', '跟进云主机变更、运维分工和复核记录。')
  if (
    /网关|反代服务|代理服务/.test(title) &&
    /部署|运维|巡检|看护|维护/.test(title + ' ' + text.slice(0, 2000))
  )
    add(
      head && !head.includes('网关') ? head + ' 网关' : head,
      'service',
      '跟进网关维护、依赖及相关提醒。',
    )
  if (/通道|渠道/.test(title) && /运维|自愈|看护/.test(title + text.slice(0, 200)))
    add(
      (title.match(/微信|飞书|钉钉|企业微信|Telegram|Discord/i)?.[0] || head) + '通道',
      'service',
      '跟进消息收发、故障记录和看护计划。',
    )
  if (/(?:^|\n)#{1,4} (?:本机|本地)服务自启/.test(text) && /进程|守护|watchdog/i.test(text))
    add('本机服务自启与进程看护', 'process', '跟进开机自启、常驻进程和重启后的复核。')
  if (
    !out.length &&
    !oneOff.test(title) &&
    /(?:运维档案|长期维护|维护记录|巡检档案|常驻进程|守护进程|进程看护|定期维护)/.test(title)
  )
    add(
      head,
      /进程/.test(title)
        ? 'process'
        : /服务器/.test(title)
          ? 'server'
          : /服务/.test(title)
            ? 'service'
            : 'project',
      '从维护记录中识别，请核对范围和负责人。',
    )
  return out
}

// Read product and change signals from existing records only. A path, a finished
// task or a new snapshot of the same file does not establish recurring work.
const packaged = /安装包|启动器|代码包|\.(?:exe|msi|apk|dmg|prg|iq)\b/i
const software =
  /小程序|桌面应用|客户端|服务端|前端|后端|源码|代码仓库|开源项目|项目根|表盘应用|Connect IQ|package\.json|Cargo\.toml/i
const release = /发版|上线|部署|打包|发布版本|版本发布|发布[^\d\n]{0,24}\d+\.\d+|安装包|代码包/i
const change = /修复|修补|迭代|升级|重构|回归测试|热更新|版本更新|功能更新|修正缺陷|bug\s*fix/i
const ongoing = /长期维护|持续维护|持续迭代|定期维护/
const oneOff =
  /一次性(?:交付|产物|任务|项目|使用)|(?:无需|不需要|不做|不再)(?:后续|长期|持续)?维护|停止维护|已停止开发/
const profile = /项目档案|项目记忆|项目概况|项目进度|开源项目|项目主页/
function projectName(value: string) {
  const name = publicTitle(value)
  if (
    !name ||
    credential.test(value) ||
    /^(?:我的工作区|工作区|默认项目|默认工作区|项目档案|项目记忆|项目进度|项目概况|开源项目|desktop|downloads?|documents?|projects?|workspace|default|agents?|tmp|temp|users?|home|code|src|test|demo|codex)$/i.test(
      name,
    ) ||
    /(?:报告|报表|课件|文稿|幻灯片|宣传片|会议纪要|周报|日报|月报|草稿|教程|调研|对标|构想)$|一次性|^临时|^20\d\d[-年]/.test(
      name,
    )
  )
    return ''
  return name
}
const folderName = (path: string) => path.split(/[\\/]/).filter(Boolean).at(-1) || ''
const housekeeping = (s: Session) =>
  s.detail === '自动维护记忆' ||
  /Memory[-_ ](?:Gardener|Molt)\b|记忆园丁|自动维护记忆|自动整理记忆/i.test(
    s.title + ' ' + (s.topic || ''),
  )
const rootPath = (path: string) => {
  const key = path.replaceAll('\\', '/').replace(/\/+$/, '')
  return key.startsWith('/') ? key : key.toLowerCase()
}
type ProjectRecord = {
  ref: UpkeepRef
  product: 'package' | 'software' | ''
  changed: boolean
  released: boolean
  days: string[]
  explicit: boolean
  decision?: 'maintain' | 'stop'
  decisionAt?: number
  versions: string[]
}
function releaseVersion(text: string) {
  return text.match(/(?:发布|发版|打包|安装包|代码包|启动器)[^\d\n]{0,24}(\d+\.\d+\.\d+)\b/)?.[1]
}
function projectRecords(
  docs: Doc[],
  sessions: Session[],
  tasks: Task[],
  projects: Desk['h']['projects'],
  activity?: Desk['data']['activity'],
) {
  const groups = new Map<string, { name: string; records: ProjectRecord[] }>()
  // Memory providers may report only a folder name. Only resolve a short
  // workspace to a full session path when there is exactly one matching root.
  const roots = new Map<string, Set<string>>()
  function register(agent: string, path?: string) {
    if (!path || !/[\\/]/.test(path)) return
    const key = unit(agent, folderName(path))
    if (!roots.has(key)) roots.set(key, new Set())
    roots.get(key)!.add(rootPath(path))
  }
  for (const m of docs) register(m.source_id, m.workspace)
  for (const s of sessions) register(s.agent, s.workspace)
  // A short folder label is only meaningful within its original client.
  // A unique, dedicated absolute directory can contribute cross-client
  // evidence for a suggestion. Shared portfolios and conflicting IDs veto it.
  const shared = new Map<string, Set<string>>()
  const assigned = new Map<string, Set<string>>()
  const bySession = new Map(sessions.map((s) => [JSON.stringify([s.agent, s.id]), s]))
  for (const s of sessions) {
    const root = rootPath(s.workspace || '')
    if (
      !/^(?:[a-z]:|)\/[^/]+\/.+/i.test(root) ||
      /(?:^|\/)\.{1,2}(?:\/|$)|\/\//.test(root) ||
      /^(?:[a-z]:)?\/(?:users|home|volumes|mnt)\/[^/]+$/i.test(root) ||
      /\/(?:desktop|documents|downloads|tmp|temp|projects|workspace|repos|桌面|文档|下载|项目|工作区)$/i.test(
        root,
      ) ||
      !projectName(folderName(root)) ||
      housekeeping(s)
    )
      continue
    if (!shared.has(root)) shared.set(root, new Set())
    shared.get(root)!.add(s.agent)
  }
  for (const t of tasks) {
    const s = bySession.get(JSON.stringify([t.driver_agent, t.session_ref]))
    if (!s || !t.project_id) continue
    const k = rootPath(s.workspace || '')
    if (!assigned.has(k)) assigned.set(k, new Set())
    assigned.get(k)!.add(t.project_id)
  }
  for (const m of docs)
    if (m.workspace && profile.test(m.title || '')) {
      const k = rootPath(m.workspace)
      if (projectName(m.title).toLowerCase() !== folderName(k).toLowerCase()) shared.delete(k)
    }
  function scope(agent: string, path: string) {
    const full = rootPath(path)
    if ((shared.get(full)?.size || 0) > 1 && (assigned.get(full)?.size || 0) < 2)
      return JSON.stringify(['root', full])
    const key = unit(agent, folderName(path))
    return (roots.get(key)?.size || 0) > 1 ? unit(agent, rootPath(path)) : key
  }
  function record(
    key: string,
    name: string,
    ref: UpkeepRef,
    text: string,
    date: string,
    archive = false,
    decision?: ProjectRecord['decision'],
  ) {
    if (!name || !ref.id || (!decision && oneOff.test(text.slice(0, 300)))) return
    const product = packaged.test(text) ? 'package' : software.test(text) ? 'software' : ''
    const changed = change.test(text),
      released = release.test(text)
    const explicit = archive && ongoing.test(text)
    if (!product && !changed && !released && !explicit && !decision) return
    const days: string[] = [],
      versions: string[] = []
    function dated(day: string, body: string) {
      if (!Number.isFinite(Date.parse(day))) return
      days.push(day)
      const version = releaseVersion(body)
      if (version) versions.push(version)
    }
    if (archive) {
      // A profile can contain a release history. Ignore its import timestamp.
      for (const section of text.split(/(?=^#{1,6} [^\n]{0,50}?20\d\d-\d\d-\d\d)/m)) {
        const day = section.match(/^#{1,6} [^\n]{0,50}?(20\d\d-\d\d-\d\d)/)?.[1]
        if (day && (change.test(section) || release.test(section))) dated(day, section)
      }
    } else if (!decision && date && Number.isFinite(Date.parse(date))) {
      dated(date.length === 10 ? date : localDay(new Date(date)), text)
    }
    days.sort()
    if (!groups.has(key)) groups.set(key, { name, records: [] })
    groups.get(key)!.records.push({
      ref,
      product,
      changed,
      released,
      days,
      explicit,
      versions,
      decision,
      decisionAt: decision ? Date.parse(date) : undefined,
    })
  }

  const profiles = new Map<string, Set<string>>()
  const portfolios = new Map<string, Set<string>>()
  for (const m of docs) {
    if (!profile.test(m.title || '')) continue
    const name = projectName(m.title)
    if (!name) continue
    const key = unit(m.source_id, name)
    if (!profiles.has(key)) profiles.set(key, new Set())
    profiles.get(key)!.add(rootPath(m.workspace || ''))
    if (m.workspace) {
      const root = scope(m.source_id, m.workspace)
      if (!portfolios.has(root)) portfolios.set(root, new Set())
      portfolios.get(root)!.add(key)
    }
  }
  for (const m of docs) {
    if (!m.id || !m.source_id) continue
    const title = m.title || ''
    const path = m.workspace || ''
    const day = m.rel_path?.match(/(?:^|[\\/])memory[\\/](20\d\d-\d\d-\d\d)\.md$/i)?.[1]
    if (day) {
      const name = projectName(folderName(path))
      const root = scope(m.source_id, path)
      // A general workspace can contain logs for many unrelated products.
      if (name && (portfolios.get(root)?.size || 0) < 2 && m.content?.includes(name))
        record(root, name, memoryRef(m), m.content, day)
      continue
    }
    const name = projectName(title).replace(/工具记忆$/, '工具')
    const topic = m.layer === '主题' || /(?:^|[\\/])topics[\\/]/.test(m.rel_path || '')
    const key = unit(m.source_id, name)
    const sources = profiles.get(key)
    const namedTopic =
      topic &&
      (sources?.has(rootPath(path)) || /(?:工具|助手|系统|平台|应用|插件|软件|小程序)$/.test(name))
    if (!name || (!profile.test(title) && !namedTopic)) continue
    const separate = (sources?.size || 0) > 1 || (roots.get(key)?.size || 0) > 1
    const group = separate ? JSON.stringify([key, rootPath(path)]) : key
    record(group, name, memoryRef(m), title + '\n' + (m.content || ''), '', true)
  }
  const linked = new Map<string, string[]>()
  for (const t of tasks) {
    if (!t.driver_agent || !t.session_ref) continue
    const key = JSON.stringify([t.driver_agent, t.session_ref])
    if (!linked.has(key)) linked.set(key, [])
    linked.get(key)!.push(t.title)
  }
  const intents = new Map<string, Array<{ text: string; at: string }>>()
  for (const e of activity?.events || []) {
    if (
      e.kind !== 'decision' ||
      e.role !== 'user' ||
      !e.session ||
      !Number.isFinite(Date.parse(e.at))
    )
      continue
    const k = JSON.stringify([e.agent, e.session])
    const items = intents.get(k) || []
    items.push(e)
    intents.set(k, items)
  }
  for (const s of sessions) {
    if (
      !s.workspace ||
      !s.agent ||
      housekeeping(s) ||
      (portfolios.get(scope(s.agent, s.workspace))?.size || 0) > 1
    )
      continue
    const name = projectName(folderName(s.workspace))
    const titles = linked.get(JSON.stringify([s.agent, s.id])) || []
    const root = rootPath(s.workspace)
    const key = scope(s.agent, s.workspace)
    if (!name || (assigned.get(root)?.size || 0) > 1) continue
    const ref: UpkeepRef = { kind: 'session', agent: s.agent, id: s.id }
    const direct = intents.get(JSON.stringify([s.agent, s.id])) || []
    for (const hint of direct) {
      const value = hint.text.trim()
      if (!value.includes(name) && !/(?:这个|该|本)项目/.test(value)) continue
      if (/(?:如果|假设|建议|考虑|比如|是否|怎么|例如|[?？])/.test(value)) continue
      if (/停止维护|不再维护|无需长期维护/.test(value))
        record(key, name, ref, '', hint.at, false, 'stop')
      else if (
        /(?:以后|今后|需要|纳入|加入|决定|请|要|将|确定|继续).{0,10}(?:长期维护|持续维护)/.test(
          value,
        )
      )
        record(key, name, ref, '', hint.at, false, 'maintain')
    }
    // A title can suppress an old *suggestion*, never change a saved choice.
    if (
      !direct.length &&
      /^(?:现决定|已决定|现在|决定)?(?:停止维护|不再维护)(?:这个项目|本项目|该项目)?[。！! ]*$/.test(
        s.title,
      )
    )
      record(key, name, ref, '', s.updated_at, false, 'stop')
    const artifact = activity?.products?.find(
      (file) =>
        root &&
        rootPath(file.path).startsWith(root + '/') &&
        s.title.toLowerCase().includes(folderName(file.path).toLowerCase()),
    )
    if (artifact) record(key, name, ref, '安装包', artifact.at)
    record(
      scope(s.agent, s.workspace),
      name,
      { kind: 'session', agent: s.agent, id: s.id },
      [s.title, s.topic, ...titles].join('\n'),
      s.updated_at,
    )
  }
  const names = new Map(projects.map((p) => [p.id, projectName(p.name)]))
  for (const t of tasks) {
    const name = names.get(t.project_id)
    if (!name) continue
    record(
      'project:' + t.project_id,
      name,
      { kind: 'project', agent: '', id: t.project_id },
      t.title + '\n' + (t.summary || ''),
      t.updated_at,
    )
  }
  return groups
}

export function collectUpkeep(
  saved: Upkeep[],
  docs: Doc[],
  jobs: Job[],
  tasks: Task[],
  sessions: Session[] = [],
  projects: Desk['h']['projects'] = [],
  taskSessions?: (t: Task) => Session[],
  activity?: Desk['data']['activity'],
): Upkeep[] {
  const owners = new Map<string, Set<string>>(),
    hints = new Map<string, Upkeep>()
  const skip = new Set(saved.map((u) => u.id))
  const bound = (r: UpkeepRef) => saved.some((u) => u.refs.some((v) => sameRef(v, r)))
  for (const doc of docs) {
    if (!doc.workspace) continue
    const owner = scopeOwner((doc.content || '').slice(0, 400))
    if (!owner) continue
    const k = unit(doc.source_id, doc.workspace)
    if (!owners.has(k)) owners.set(k, new Set())
    owners.get(k)!.add(owner)
  }
  function add(scope: string, label: string, h: Hint, ref: UpkeepRef, owner = '') {
    const id = stable(JSON.stringify([scope, h.kind, label]))
    const names = owners.get(scope)
    const inferred = names?.size === 1 ? [...names][0] : ''
    const u =
      hints.get(id) ||
      ({
        id,
        title: h.name,
        kind: h.kind,
        note: h.note,
        owner: owner || inferred,
        agent: ref.agent,
        days: 0,
        last: '',
        state: 'active',
        updated: '',
        history: [],
        refs: [],
        suggested: true,
      } as Upkeep)
    if (owner) u.owner = owner
    if (u.refs.length < 12 && !u.refs.some((r) => sameRef(r, ref))) u.refs.push(ref)
    hints.set(id, u)
  }
  for (const m of docs) {
    if (!m.id || !m.source_id) continue
    const scope = unit(m.source_id, m.workspace)
    for (const h of topics(m))
      add(scope, h.name, h, memoryRef(m), scopeOwner((m.content || '').slice(0, 400)))
  }
  const projectSources = new Map<string, UpkeepRef[]>()
  for (const [scope, { name, records }] of projectRecords(
    docs,
    sessions,
    tasks,
    projects,
    activity,
  )) {
    records.sort((a, b) => (b.days.at(-1) || '').localeCompare(a.days.at(-1) || ''))
    const decisions = records
      .filter((r) => r.decision)
      .sort((a, b) => (b.decisionAt || 0) - (a.decisionAt || 0))
    const latest = decisions[0]
    if (
      latest &&
      decisions.some((r) => r.decisionAt === latest.decisionAt && r.decision === 'stop')
    )
      continue
    const product = records.find((r) => r.product === 'package') || records.find((r) => r.product)
    const update = records.find((r) => r.changed)
    const launch = records.find((r) => r.released)
    const explicit = records.find((r) => r.explicit)
    const days = new Set(records.flatMap((r) => r.days))
    const releases = new Map<string, ProjectRecord>()
    for (const r of records) {
      for (const version of r.versions) {
        if (!releases.has(version)) releases.set(version, r)
      }
    }
    const repeated = days.size >= 2 && (update || releases.size >= 2)
    if (!latest && (!product || (!explicit && !repeated))) continue
    const activity = releases.size >= 2 ? '多个版本的发布' : '迭代或修复'
    const reason = latest
      ? '用户明确要求持续维护'
      : repeated
        ? '有 ' + days.size + ' 天的相关记录，涉及' + activity
        : '项目档案提到持续维护'
    const note =
      reason +
      '。' +
      (!product
        ? '来自原始请求。'
        : product.product === 'package'
          ? '记录中提到程序文件或交付包。'
          : '记录中提到软件开发。')
    const hint: Hint = { name, kind: 'project', note }
    projectSources.set(
      stable(JSON.stringify([scope, hint.kind, name.toLowerCase()])),
      records.map((r) => r.ref),
    )
    // Keep the decisive records visible even if a project has many updates.
    const session = records.find((r) => r.ref.kind === 'session')
    for (const r of [
      latest,
      explicit,
      product,
      update,
      launch,
      session,
      ...[...releases.values()].slice(0, 2),
      ...records,
    ]) {
      if (r) add(scope, name.toLowerCase(), hint, r.ref)
    }
    const candidate = hints.get(stable(JSON.stringify([scope, hint.kind, name.toLowerCase()])))
    if (latest && candidate) {
      candidate.inferred = true
      candidate.suggested = false
    }
  }
  const folders = new Map<string, Set<string>>()
  const jobScope = (j: Job) => unit(j.agent, j.workspace?.split(/[\\/]/).filter(Boolean).at(-1))
  for (const j of jobs) {
    if (!j.workspace) continue
    const root = jobScope(j)
    if (!folders.has(root)) folders.set(root, new Set())
    folders.get(root)!.add(j.workspace.toLowerCase().replaceAll('/', '\\').replace(/\\+$/, ''))
  }
  for (const j of jobs) {
    if (
      j.mode !== 'recurring' ||
      j.status === 'done' ||
      !/看护|维护|守护|定期检查|状态上报|健康检查|巡检|监控|备份|保活|网关|反代|自愈|心跳|到期|watchdog/i.test(
        j.name,
      )
    )
      continue
    const name = publicTitle(j.name)
    if (!name) continue
    const scope =
      (folders.get(jobScope(j))?.size || 0) > 1 ? unit(j.agent, j.workspace) : jobScope(j)
    const ref: UpkeepRef = { kind: 'job', id: j.id, agent: j.agent }
    const gateways = [...hints.values()].filter(
      (u) =>
        u.kind === 'service' &&
        u.title.endsWith('网关') &&
        u.agent === j.agent &&
        u.refs.some((r) => unit(r.agent, r.workspace) === scope),
    )
    if (/反代|网关/.test(name) && gateways.length === 1 && gateways[0].refs.length < 60) {
      gateways[0].refs.unshift(ref)
      continue
    }
    add(
      scope,
      'job:' + j.id,
      {
        name,
        kind: /状态上报|守护|保活|进程|watchdog/i.test(name) ? 'process' : 'service',
        note: '来自客户端周期计划，执行结果由来源报告。',
      },
      ref,
    )
  }
  for (const t of tasks) {
    if (
      t.status === 'done' ||
      !t.labels?.some((v) => ['长期维护', '持续维护', '日常运维'].includes(v)) ||
      !publicTitle(t.title)
    )
      continue
    const agent = t.driver_agent || ''
    add(
      unit(agent),
      'task:' + t.id,
      { name: publicTitle(t.title), kind: 'project', note: '来自带有维护标签的任务。' },
      { kind: 'task', id: t.id, agent },
    )
  }
  const proposals = [...hints.values()].filter(
    (h) =>
      !skip.has(h.id) &&
      !saved.some(
        (u) =>
          u.title === h.title &&
          (u.agent === h.agent || (u.kind === 'project' && h.kind === 'project')) &&
          u.kind === h.kind &&
          u.refs.some((r) => h.refs.some((v) => sameRef(v, r))),
      ) &&
      !(h.refs.length === 1 && h.refs[0].kind !== 'memory' && bound(h.refs[0])),
  )
  return [...saved, ...proposals].map((u) => {
    if (u.state !== 'active') return u
    const automatic: UpkeepRef[] = []
    const links = u.refs.slice()
    function attach(ref: UpkeepRef) {
      if (links.some((r) => sameRef(r, ref))) return
      automatic.push(ref)
      links.push(ref)
    }
    const project = u.kind === 'project'
    if (project && !u.suggested) {
      const match =
        hints.get(u.id) ||
        [...hints.values()].find(
          (h) =>
            h.kind === 'project' &&
            h.agent === u.agent &&
            h.title === u.title &&
            h.refs.some((r) => links.some((v) => sameRef(r, v))),
        )
      if (match) for (const r of projectSources.get(match.id) || []) attach(r)
    }
    const ids = new Set(links.filter((r) => r.kind === 'project').map((r) => r.id))
    const thread = (agent: string, id: string) => JSON.stringify([agent, id])
    const threads = new Set(
      links.filter((r) => r.kind === 'session').map((r) => thread(r.agent, r.id)),
    )
    const hasMemory = (r?: UpkeepRef) => !!r && links.some((v) => sameRef(v, r))
    const roots = new Set<string>()
    const sameName = new Set<string>()
    if (project) {
      for (const s of sessions) {
        if (!s.workspace || folderName(s.workspace).toLowerCase() !== u.title.toLowerCase())
          continue
        const root = unit(s.agent, rootPath(s.workspace))
        if (s.agent === u.agent) sameName.add(root)
        if (threads.has(thread(s.agent, s.id))) roots.add(root)
      }
      for (const ref of u.refs) {
        if (ref.kind !== 'memory' || !ref.workspace || ref.agent !== u.agent) continue
        if (rootPath(ref.workspace) === u.title.toLowerCase() && sameName.size === 1) {
          for (const root of sameName) roots.add(root)
        } else if (sameName.has(unit(ref.agent, rootPath(ref.workspace)))) {
          roots.add(unit(ref.agent, rootPath(ref.workspace)))
        }
      }
    }
    const named = (agent: string, title: string) =>
      project &&
      sameName.size < 2 &&
      !!u.agent &&
      u.agent === agent &&
      u.title.length >= 3 &&
      !!title &&
      (title.startsWith(u.title + ' · ') ||
        title.startsWith(u.title + '：') ||
        title.startsWith('【' + u.title + '】') ||
        title.startsWith('[' + u.title + ']') ||
        (title.startsWith(u.title) &&
          /^\s*(?:修复|升级|迭代|部署|发版|回归|打包|维护|上线)/.test(title.slice(u.title.length))))
    function attachSession(s: Session) {
      threads.add(thread(s.agent, s.id))
      attach({ kind: 'session', id: s.id, agent: s.agent })
    }
    for (const s of sessions) {
      if (housekeeping(s)) continue
      if (
        (s.workspace && roots.has(unit(s.agent, rootPath(s.workspace)))) ||
        named(s.agent, s.title)
      )
        attachSession(s)
    }
    const related = new Set(links.filter((r) => r.kind === 'task').map((r) => r.id))
    const work = tasks.map((t) => {
      const agent = t.driver_agent || ''
      const direct =
        related.has(t.id) ||
        ids.has(t.project_id) ||
        hasMemory(t.continuation?.memory) ||
        named(agent, t.title)
      const origin = taskSessions
        ? taskSessions(t)
        : sessions.filter((s) => s.agent === agent && s.id === t.session_ref)
      if (direct) for (const s of origin) attachSession(s)
      return { t, agent, direct, origin }
    })
    for (const { t, agent, direct, origin } of work) {
      if (!direct && !origin.some((s) => threads.has(thread(s.agent, s.id)))) continue
      related.add(t.id)
      if (t.continuation?.memory) attach(t.continuation.memory)
      if (!ids.has(t.project_id)) attach({ kind: 'task', id: t.id, agent })
    }
    for (const m of docs) {
      if (
        (m.task && related.has(m.task)) ||
        (m.session && threads.has(thread(m.source_id, m.session)))
      )
        attach(memoryRef(m))
    }
    return automatic.length ? { ...u, automatic } : u
  })
}

export type Evidence = {
  title: string
  caption: string
  at?: string
  issue?: boolean
  panel?: Panel
  ref: UpkeepRef
  missing?: boolean
  children?: Task[]
}
export function evidence(d: Desk, u: Upkeep): Evidence[] {
  return upkeepRefs(u).map((ref): Evidence => {
    const { id, kind, agent } = ref
    if (kind === 'memory') {
      const m = d.docs.find((m) => sameRef(memoryRef(m), ref))
      if (m)
        return {
          ref,
          title: publicTitle(m.title) || '维护记忆',
          caption: '记忆快照',
          at: m.captured_at,
          panel: { type: 'memory', id: m.id, ref },
        }
    } else if (kind === 'job') {
      const j = d.jobs.find((j) => j.agent === agent && j.id === id)
      if (j) {
        const status =
          (
            {
              running: '计划已启用',
              blocked: '计划受阻',
              paused: '计划暂停',
              done: '计划结束',
            } as Record<string, string>
          )[j.status] || '计划状态未知'
        return {
          ref,
          title: publicTitle(j.name) || '周期计划',
          caption:
            status +
            ' · ' +
            (j.last?.ok === false
              ? '上次失败'
              : j.last?.ok === true
                ? '上次成功'
                : '未报告执行结果'),
          issue: j.status === 'blocked' || j.last?.ok === false,
          at: j.last?.at || j.updated_at,
          panel: { type: 'job', id, agent },
        }
      }
    } else if (kind === 'task') {
      const t = d.recent.find((t) => t.id === id)
      if (t)
        return {
          ref,
          title: t.title,
          caption: t.blocked
            ? '任务受阻'
            : t.pause
              ? '已暂存'
              : (
                  { doing: '进行中', todo: '待办', done: '任务已完成', review: '待验收' } as Record<
                    string,
                    string
                  >
                )[t.status] || '任务待确认',
          issue: t.blocked,
          at: t.updated_at,
          panel: { type: 'task', id },
        }
    } else if (kind === 'session') {
      const s = d.sessions.find((s) => s.agent === agent && s.id === id)
      if (s)
        return {
          ref,
          title: s.topic || s.title,
          caption:
            (
              {
                failed: '会话失败',
                waiting: '待回复',
                done: '本轮结束',
                active: '执行中',
              } as Record<string, string>
            )[s.state] || '会话记录',
          issue: ['failed', 'waiting'].includes(s.state),
          at: s.updated_at,
          panel: { type: 'session', agent, sid: id },
        }
    } else if (kind === 'project') {
      const project = d.h.projects.find((p) => p.id === id)
      if (project) {
        const children = d.recent.filter((t) => t.project_id === id)
        const blocked = children.filter((t) => t.blocked).length
        return {
          ref,
          title: project.name,
          caption:
            children.filter((t) => t.status !== 'done').length +
            ' 项未完成' +
            (blocked ? ' · ' + blocked + ' 项受阻' : ''),
          issue: !!blocked,
          at: children[0]?.updated_at,
          children,
        }
      }
    }
    return {
      ref,
      title: sourceKinds[kind] + '暂不可用',
      caption: '原关联仍保留，请核对来源',
      missing: true,
    }
  })
}
export function assess(d: Desk, u: Upkeep) {
  const links = evidence(d, u),
    due = reviewDue(u)
  const late = !!due && due <= localDay()
  const issue = links.find((r) => r.issue)
  const latest = links.filter((l) => l.at).sort((a, b) => Date.parse(b.at!) - Date.parse(a.at!))[0]
  const missing = links.some((r) => r.missing)
  const flag = u.state === 'active' && (late || !!issue || missing)
  const status =
    u.state === 'ignored'
      ? '已忽略'
      : u.state === 'archived'
        ? '已归档'
        : u.state === 'paused'
          ? '已暂停'
          : late
            ? '复核到期'
            : issue
              ? issue.caption.split(' · ').find((s) => /受阻|失败/.test(s)) || issue.caption
              : missing
                ? '缺少来源'
                : u.suggested
                  ? '待确认'
                  : '跟进中'
  return { links, due, late, issue, latest, missing, flag, status }
}
