import type { Task, Data } from './store'
import type { Thread } from './projectLinks'
import { pathKey, sameDeliverable } from './evidence'

type Access = 'read' | 'snapshot' | 'write' | 'unknown'
type Use = { keys: Set<string>; access: Access }
export function resources(t: Task): Use {
  const text = [t.title, t.next_action, ...(t.labels || [])].filter(Boolean).join('\n')
  const keys = new Set<string>()
  // Compare complete absolute names, including spaces. A shared parent is
  // not evidence that two agents intend to overwrite the same file.
  for (const match of text.matchAll(
    /(?:[a-z]:[\\/]|(?<![:/])\/(?!\/))[^"“”'<>|\r\n，、；,;?*]+?\.[a-z0-9]{1,12}(?=$|[，。；、：:,;“”"'()\s）]|的|并|再)/gi,
  )) {
    if (!/(?:^|[\\/])\.\.?(?:[\\/]|$)/.test(match[0])) keys.add('file:' + pathKey(match[0]))
  }
  for (const m of text.matchAll(
    /(?:^|[\n\s，,])((?:目标)?设备|输出位置|工作簿|发布位置|发布目标|写入目标)[：:]\s*([^\n，,；;]{1,160})/g,
  ))
    keys.add(m[1].replace(/^目标/, '') + ':' + pathKey(m[2].trim()))
  const write =
    /更改|修改|修复|调整|写入|保存|更新|发布|重做|导出|替换|部署|安装|上传|生成|清理|删除|回滚|重命名|编辑|追加|移除/
  const read = /仅查看|只读|核对|对照|审阅|查阅|复核|检查|读取|查看/
  const snapshot = /(?:固定版本|冻结版本|只读快照|历史快照|固定快照|只读副本|原始副本)/
  const access = write.test(text)
    ? 'write'
    : read.test(text)
      ? snapshot.test(text)
        ? 'snapshot'
        : 'read'
      : 'unknown'
  return { keys, access }
}

export function conflictReason(a: Use, b: Use) {
  if (![...a.keys].some((k) => b.keys.has(k))) return ''
  if (
    a.access === 'snapshot' ||
    b.access === 'snapshot' ||
    (a.access === 'read' && b.access === 'read')
  )
    return ''
  if (a.access === 'read' || b.access === 'read')
    return '同一目标正在修改，可先核对固定快照，新版交付后再复测'
  if (a.access === 'unknown' || b.access === 'unknown')
    return '目标相同，读写范围还不明确，先核对操作范围'
  return '两项都要改动同一目标，建议先由一端写入，另一端准备校验规则'
}

export function independent(
  candidates: Task[],
  busy = new Set<string>(),
  active: Task[] = [],
  onePerAgent = true,
) {
  const selected: Task[] = [],
    occupied = active.map(resources)
  const conflicts = new Map<string, string>()
  const used = new Set(busy)
  for (const t of candidates) {
    const id = t.driver_agent
    if (onePerAgent && (!id || used.has(id))) continue
    const target = resources(t)
    const reason = occupied.map((x) => conflictReason(x, target)).find(Boolean)
    if (reason) {
      conflicts.set(t.id, reason)
      continue
    }
    selected.push(t)
    occupied.push(target)
    if (id) used.add(id)
  }
  return { selected, conflicts }
}

type Decision = { time: number; text: string; task?: string; agent?: string; session?: string }
const pauseRelease = /先别发|先不要发|暂停发布|暂不发布|不要发版|等我确认再发|先不发布|先不发版/
const resumeRelease = /允许发布|可以发布了|解除暂停|恢复发布/
function controlling(facts: Decision[], hold: RegExp, release: RegExp) {
  const close = facts.filter((x) => hold.test(x.text)).sort((a, b) => b.time - a.time)[0]
  if (!close) return
  if (
    facts.some(
      (x) =>
        x.time > close.time &&
        release.test(x.text) &&
        !hold.test(x.text) &&
        !/不允许|不能|暂时不|不可|还没/.test(x.text),
    )
  )
    return
  return close
}
function applies(fact: Decision, t: Task) {
  if (!/这次|这轮|这个版本|本轮|本次|当前版本|仅此|暂时先/.test(fact.text)) return true
  if (fact.task) return t.id === fact.task
  if (fact.agent !== t.driver_agent || fact.session !== t.session_ref) return false
  const requested = t.found?.topic_order || Date.parse(t.found?.updated_at || t.updated_at)
  return Number.isFinite(requested) && requested <= fact.time
}
export function projectConstraints(data: Data, projects: Iterable<Thread>) {
  const all = [...projects]
  const owners = new Map<string, Set<string>>()
  const key = (agent: string, id: string) => JSON.stringify([agent, id])
  for (const p of all)
    for (const s of p.sessions) {
      const id = key(s.agent, s.id)
      if (!owners.has(id)) owners.set(id, new Set())
      owners.get(id)!.add(p.id)
    }
  const bySession = new Map<string, Decision[]>()
  for (const e of data.activity?.events || []) {
    if (
      e.kind !== 'decision' ||
      e.role !== 'user' ||
      !e.session ||
      !e.agent ||
      !Number.isFinite(Date.parse(e.at)) ||
      Date.parse(e.at) > Date.parse(e.seen) + 60000
    )
      continue
    const id = key(e.agent, e.session)
    if (!bySession.has(id)) bySession.set(id, [])
    bySession
      .get(id)!
      .push({ time: Date.parse(e.at), text: e.text, agent: e.agent, session: e.session })
  }
  const policies = new Map<string, string[]>()
  for (const p of all) {
    const facts: Decision[] = []
    for (const s of p.sessions) {
      const id = key(s.agent, s.id)
      for (const fact of bySession.get(id) || []) {
        if (
          owners.get(id)?.size === 1 ||
          (!p.solo && p.name.length >= 3 && fact.text.includes(p.name))
        )
          facts.push(fact)
      }
    }
    const taskIds = new Set(p.tasks.map((t) => t.id))
    for (const note of data.local.notes)
      if (note.task && taskIds.has(note.task) && /^决定/.test(note.title)) {
        facts.push({ time: Date.parse(note.captured_at), text: note.content, task: note.task })
      }
    const known = facts.filter(
      (x) => !/[?？]|如果|例如|假设|考虑|是否|^>/.test(x.text) && Number.isFinite(x.time),
    )
    if (!known.length) continue
    const summary = new Set<string>()
    for (const task of p.tasks) {
      const local = known.filter((v) => applies(v, task))
      const hold = controlling(local, pauseRelease, resumeRelease)
      const disk = controlling(local, /避开系统盘|不要写系统盘/, /取消磁盘限制|可以使用系统盘/)
      if (!hold && !disk) continue
      const rules: string[] = []
      if (hold) rules.push('发布已暂停，可继续核对和测试，需本人明确解除后再发布')
      if (disk) rules.push('尽量避开系统盘，先核对构建缓存和临时目录')
      task.constraints = rules
      task.policySources = [hold, disk].flatMap((x) =>
        x
          ? [
              {
                at: new Date(x.time).toISOString(),
                agent: x.agent,
                session: x.session,
                task: x.task,
              },
            ]
          : [],
      )
      if (
        hold &&
        /发布|发版|上线|部署/.test(task.title + ' ' + (task.next_action || '')) &&
        (!/核对|验证|检查|说明|测试|评审|准备|草拟/.test(task.title) ||
          /再发布|后发布|并发布|同时发布|并上线|并部署/.test(task.title)) &&
        task.status !== 'done'
      )
        task.hold = rules[0]
      if (task.status !== 'done') for (const rule of rules) summary.add(rule)
    }
    // A pause alone must never turn into a request for a decision. Wake
    // exactly one held release only when the user explicitly asked us to.
    const releases = p.tasks.filter((t) => t.hold && !t.pause && !t.blocked)
    if (releases.length === 1) {
      const release = releases[0]
      const ask = controlling(
        known.filter((v) => applies(v, release)),
        /测完叫我确认|测完提醒我确认|测试通过后提醒我|测试后叫我确认|测试完通知我/,
        /不用提醒我|无需提醒我|不必提醒我/,
      )
      if (ask && !/不用|无需|不必|不要/.test(ask.text)) {
        const checks = p.tasks.filter(
          (t) =>
            t !== release &&
            /测试|实测|验证/.test(t.title) &&
            !/准备|方案|草拟|计划|待确认|说明/.test(t.title) &&
            sameDeliverable(release.title, t.title) &&
            sameDeliverable(ask.text, t.title) &&
            Date.parse(t.updated_at) > ask.time,
        )
        if (
          checks.length === 1 &&
          checks[0].status === 'done' &&
          !checks[0].conflict &&
          !checks[0].blocked
        ) {
          release.afterTest = {
            id: checks[0].id,
            at: Date.parse(checks[0].updated_at),
            requested: ask.time,
          }
        }
      }
    }
    if (summary.size) policies.set(p.id, [...summary])
  }
  return policies
}
