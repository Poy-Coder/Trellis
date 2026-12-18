import type { Desk, Doc, Job, Task, Panel } from './store'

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
  updated: string
  history: { date: string; note: string }[]
  suggested?: boolean
}
export const upkeepModel = (d: Desk): Upkeep[] => d.upkeep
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
function stable(s: string) {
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

export function collectUpkeep(saved: Upkeep[], docs: Doc[], jobs: Job[], tasks: Task[]): Upkeep[] {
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
    const scope = (folders.get(jobScope(j))?.size || 0) > 1 ? unit(j.agent, j.workspace) : jobScope(j)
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
          u.agent === h.agent &&
          u.kind === h.kind &&
          u.refs.some((r) => h.refs.some((v) => sameRef(v, r))),
      ) &&
      !(h.refs.length === 1 && h.refs[0].kind !== 'memory' && bound(h.refs[0])),
  )
  return [...saved, ...proposals]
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
  return u.refs.map((ref): Evidence => {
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
            (j.last?.ok === false ? '上次失败' : j.last?.ok === true ? '上次成功' : '未报告执行结果'),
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
              { failed: '会话失败', waiting: '待回复', done: '本轮结束', active: '执行中' } as Record<
                string,
                string
              >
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
