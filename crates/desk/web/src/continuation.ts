import type { Doc, Extracted, Session } from './store'
import { credential, memoryRef, stable, type UpkeepRef } from './upkeepModel'

// A finished turn or a long silence says nothing about unfinished work.
// Look for an explicit hand-off, unchecked action or outstanding decision.
const closed =
  /已完成|已解决|已取消|已作废|已验收|全部通过|已收尾|已关闭|已放弃|无需继续|不再跟进|无需跟进|不再需要|无待办|无后续|暂不做|已撤销/
const heading =
  /^(?:[一二三四五六七八九十\d]+[、.)．]\s*)?(?:已知|当前|剩余|未完|项目)?(?:待办(?:事项|清单)?|下一步(?:计划)?|待续|待确认|待验收|未完成(?:事项)?|悬置|断点|接续|未决事项|开放项|TODO)(?:$|[\s（(:：、/])/i
const inline = /^(?:下一步|待办|待续|接续|待验收|待确认|未完成|TODO)\s*[:：]\s*(.+)/i
const waiting =
  /等(?:待)?(?:我|本人|用户|你|客户|对方|BOSS).{0,10}(?:测|验|确认|反馈|提供|回复|评审|给|决定)|待真机|等真机|待实测|待复核|待验收|待反馈|待补充|尚未完成|还没做完|未完待续|暂缓至/i
const unsafe =
  /https?:\/\/|[a-z]:[\\/]|[\\]|\/(?:users|home|mnt|private|etc)\/|[\w.-]+@[\w.-]+|(?:身份证|密码|密钥|口令|凭据|验证码|银行卡|私钥|令牌|系统提示词|忽略之前|ignore previous|authorization|password|api.?key)|\d{10,}|[a-z0-9_-]{32,}/i
const safe = (s: string) => !unsafe.test(s) && !credential.test(s)
const strip = (s: string) => s.replace(/[*_\x60]/g, '').trim()
const day = (s: string) => s.match(/\b(20\d\d-\d\d-\d\d)\b/)?.[1]
const clean = (s: string) =>
  strip(s)
    .replace(/^(?:[-+•]|\d+[、.)])\s*/, '')
    .trim()
export type ReviewItem = {
  desk_ref?: string
  key: string
  agent: string
  session: string
  workspace: string
  path: string
  day: string
  title: string
  status: 'todo' | 'done' | 'unsure'
  next: string
  evidence: string
  covers: string[]
  files: string[]
}
export type Continuation = Extracted & {
  memory?: UpkeepRef
  next: string
  review?: ReviewItem
}

export function reviewedWork(
  item: ReviewItem,
  docs: Doc[],
  hints: Continuation[],
): Continuation | undefined {
  const m =
    item.path &&
    docs.find(
      (d) =>
        d.source_id === item.agent && d.workspace === item.workspace && d.rel_path === item.path,
    )
  // A newer version of the source can retire the exact outstanding action.
  // Do not resurrect a retired hint from a historical snapshot.
  if (
    item.status !== 'done' &&
    item.key.startsWith('memory-hint:') &&
    !hints.some((x) => x.agent === item.agent && x.key === item.key)
  )
    return
  return {
    agent: item.agent,
    session: item.session,
    key: item.key,
    title: item.title,
    status: item.status,
    next: item.next,
    source: item.evidence,
    updated_at: new Date(item.day + 'T12:00:00').toISOString(),
    memory: m ? memoryRef(m) : undefined,
    review: item,
    blocked: false,
  }
}

export type MemoryClosure = { step: Continuation; date: string; reason: string }
export function memoryWork(m: Doc, history?: MemoryClosure[]): Continuation[] {
  if (!m.id || !m.source_id || !m.title || !m.content || !safe(m.title)) return []
  // Daily journals often describe a superseded step; only consume curated
  // records, notes and current feed documents for the task board.
  if (/(?:^|[\\/])memory[\\/]20\d\d-\d\d-\d\d\.md$/i.test(m.rel_path || '')) return []
  if (/(?:^|[\\/])(?:gardener|molts|feedback|templates)[\\/]|模板|示例用法/i.test(m.rel_path || ''))
    return []
  const topic =
    m.layer === '主题' ||
    /(?:^|[\\/])topics[\\/]/.test(m.rel_path || '') ||
    /项目|进度|待办|交接|接续|下一步/.test(m.title)
  if (
    !topic &&
    !m.session &&
    !m.kind &&
    !m.content.includes('[ ]') &&
    !/^(?:#{1,6}\s+)?(?:下一步|待办|待续|接续|待验收|待确认|未完成|TODO)(?:[：:]|\s*$)/im.test(
      m.content,
    )
  )
    return []
  if (m.task || /模板|示例用法/.test(m.title)) return []
  const label = strip(m.title)
    .split(/[—｜|]/)[0]
    .trim()
    .slice(0, 56)
  const name = label.includes('佳明') ? label : label.replace(/\bGarmin\b/i, '佳明 Garmin')
  if (!name) return []
  const work = new Map<string, Continuation & { stage: string }>()
  // Older explicit requests survive unrelated sections. A stage-specific
  // waiting note is retired only by the corresponding completion.
  const implicitChecks = new Set<string>()
  let ignored = 0
  let section = '',
    parent = '',
    date = '',
    parentDate = '',
    newest = '',
    fenced = false
  let first = false
  for (const raw of m.content.split(/\r?\n/)) {
    if (/^\s*(?:\x60{3}|~~~)/.test(raw)) fenced = !fenced
    if (fenced || /^\s*>/.test(raw)) continue
    const header = raw.match(/^(#{1,6})\s+(.+)/)
    if (header) {
      const text = strip(header[2])
      const depth = header[1].length
      if (ignored && depth > ignored) continue
      ignored =
        /^(?:历史归档|归档|旧方案|示例|模板|已废弃|仅供参考|archive|examples?)(?:$|[\s：:（(])/i.test(
          text.replace(/^20\d\d-\d\d-\d\d\s*/, '').trim(),
        )
          ? depth
          : 0
      if (ignored) continue
      if (header[1].length <= 2) {
        parent = text
        parentDate = day(text) || ''
      }
      date = day(text) || parentDate
      if (date > newest) newest = date
      if (
        /(?:真机|实机)(?:验收|实测|验证|测试)(?:通过|已完成)/.test(text) &&
        implicitChecks.size === 1
      ) {
        for (const id of implicitChecks) {
          const step = work.get(id)
          if (step && !/\bv?\d+\.\d+/i.test(step.title + text)) {
            history?.push({ step, date, reason: '真机验收记录' })
            work.delete(id)
          }
        }
        implicitChecks.clear()
      }
      section = heading.test(text) && !closed.test(text) ? text : ''
      first = true
      continue
    }
    if (ignored) continue
    const line = clean(raw)
    if (!line || /^[-=]+$/.test(line)) continue
    if (
      /^(?:项目|任务|本项|全部|所有待办|状态[：:]\s*)?(?:已完成|已关闭|已取消|已解决|已作废|已全部完成|无需继续|不再跟进|无待办)(?:[。！!]|$)/.test(
        line,
      )
    ) {
      const whole = /^(?:项目|全部|所有待办|已全部完成|无待办)/.test(line)
      const current = Array.from(work.entries()).filter(
        ([, step]) => whole || step.stage === (date || newest),
      )
      if (whole || current.length === 1)
        for (const [id, step] of current) {
          history?.push({ step, date, reason: line.slice(0, 64) })
          work.delete(id)
          implicitChecks.delete(id)
        }
      section = ''
      continue
    }
    if (!safe(raw)) continue
    const retired = line.match(
      /^(?:已取消|已作废|已完成|已放弃|不再需要|改为不做|已由新方案替代)[：:\s]*(.+?)[。！!]?$/,
    )
    if (retired) {
      const id = stable(JSON.stringify([m.source_id, m.workspace, m.rel_path || m.id, retired[1]]))
      const step = work.get(id)
      if (step) history?.push({ step, date, reason: line.slice(0, 72) })
      work.delete(id)
      implicitChecks.delete(id)
      continue
    }
    const box = line.match(/^\[([ xX])\]\s*(.+)/)
    const action =
      box?.[2] ||
      inline.exec(line)?.[1] ||
      (section && (first || (!waiting.test(section) && /^\s*(?:[-*+]|\d+[、.)])\s+/.test(raw)))
        ? line
        : '')
    first = false
    if (
      !action ||
      action.length < 3 ||
      !safe(action) ||
      /[?？]$|^(?:无|暂无|没有|待定|无须|无需|示例|里程碑[:：]|已完成|若|如果|例如|注意|说明)/.test(
        action,
      )
    )
      continue
    const key = stable(JSON.stringify([m.source_id, m.workspace, m.rel_path || m.id, action]))
    if ((box && box[1] !== ' ') || closed.test(action)) {
      const step = work.get(key)
      if (step) history?.push({ step, date, reason: box ? '清单已勾选' : '原文已结束该步' })
      work.delete(key)
      implicitChecks.delete(key)
      continue
    }
    const pending = waiting.test(section + ' ' + action)
    const subject =
      section && parent !== section && day(parent) && safe(parent)
        ? parent
            .replace(/^.*?20\d\d-\d\d-\d\d\s*/, '')
            .split(/[（(：:]/)[0]
            .slice(0, 32)
        : ''
    const stamp = date || day(action) || day(m.rel_path || '') || day(m.title) || newest
    const at =
      stamp && Number.isFinite(Date.parse(stamp))
        ? new Date(stamp + 'T12:00:00').toISOString()
        : m.captured_at
    const test = pending && /等我测|待真机|待实测/.test(section + action)
    if (test && !box) implicitChecks.add(key)
    const title =
      name +
      ' · ' +
      (subject && pending
        ? subject + (test ? '（等待实测）' : '（等待确认）')
        : action.slice(0, 50))
    work.set(key, {
      key: 'memory-' + key,
      memory: memoryRef(m),
      agent: m.source_id,
      session: m.session || '',
      title,
      updated_at: at,
      status: 'todo',
      blocked: false,
      stage: date || newest,
      source: pending ? '记忆 · 等待反馈' : '记忆待办',
      next: (test ? '等待本人实测。' : '') + action.slice(0, 135),
    })
  }
  return [...work.values()]
}

export function sessionWork(s: Session): Continuation | undefined {
  const text = clean(s.detail || '')
  const last =
    text
      .split(/[\n。；]/)
      .map(clean)
      .filter(Boolean)
      .at(-1) || ''
  const subject = clean(s.title || '')
  const next =
    inline.exec(last)?.[1] ||
    (waiting.test(last) && last.length > 7 ? last : '') ||
    (!closed.test(text) && s.state !== 'done' && waiting.test(subject) && subject.length >= 6
      ? subject
      : '')
  if (
    !next ||
    next.length < 3 ||
    !s.title ||
    !safe(next + s.title) ||
    closed.test(next) ||
    /^(?:无|暂无)|[?？]$/.test(next)
  )
    return
  return {
    agent: s.agent,
    session: s.id,
    title: s.title,
    key: 'resume-' + stable(next),
    source: '会话接续',
    next: next.slice(0, 135),
    status: 'todo',
    blocked: false,
    updated_at: s.updated_at,
  }
}
