import type { Desk, Doc, Session, Task } from './store'
import { memoryRef, sameRef } from './upkeepModel'

// Only short, human-readable excerpts are eligible. Never render tool payloads,
// model configuration, session IDs or structured event logs into a ticket.
export const sensitive =
  /(?:-----BEGIN|(?:api[_ -]?key|authorization|password|passwd|secret|token|cookie|access[_ -]?key|验证码|密钥|密码|口令)\s*["']?\s*[=:：]|(?:bearer|basic)\s+[a-z0-9+/_=.-]{6,}|\b(?:sk-|gh[pousr]_|github_pat_|xox[baprs]-)[\w-]{6,}|\beyJ[\w-]+\.[\w-]+\.[\w-]+|[a-z]+:\/\/[^/\s]+@|[?&](?:key|signature|auth|code)=|\b[\w.+-]+@[\w.-]+\.\w+|\b1[3-9]\d{9}\b)/i
export const internal =
  /(?:<\s*\/?(?:tool|system|developer|instructions|environment_context|reasoning|think)\b|^(?:\[?(?:system|developer|tool|reasoning)\]?\s*[:：]|[{\[]["'])|ignore (?:all )?(?:previous|prior) instructions|忽略(?:以上|先前|之前|所有).*指令)/i
export const trim = (s: string, max: number) =>
  s.length > max ? s.slice(0, max - 1).replace(/[\uD800-\uDBFF]$/, '') + '…' : s

export function safe(raw?: string, max = 128, keepPath = false) {
  if (!raw || sensitive.test(raw) || internal.test(raw.trim()) || raw.includes('\x60\x60\x60'))
    return ''
  // Paths in a source summary must not bypass the explicit file picker.
  if (!keepPath)
    raw = raw
      .replace(/(?:file:\/\/\/)?[a-z]:[\\/](?:[^\\/\r\n:，。；！？<>|"]+[\\/])*/gi, '')
      .replace(
        /(?:file:\/\/)?\/(?:Users|Volumes|private|home|tmp|var|opt|Applications|Library)\/(?:[^/\r\n:，。；！？<>|"]+\/)*/gi,
        '',
      )
  return trim(
    raw
      .replace(/\b[A-Z]:[\\/]Users[\\/][^\\/\r\n]+/gi, '%USERPROFILE%')
      .replace(/\/(?:Users|home)\/[^/\s]+/g, '~')
      .replace(/[\u0000-\u001f\u007f\u202a-\u202e\u2066-\u2069\s]+/g, ' ')
      .trim(),
    max,
  )
}

export function record(d: Desk, t: Task) {
  const event = d.h.task_events?.find((e) => e.subject === t.id && e.kind === 'mcp.report_progress')
  if (!event?.detail) return ''
  try {
    const update = JSON.parse(event.detail)
    return typeof update?.summary === 'string' ? safe(update.summary, 200) : ''
  } catch {
    return ''
  }
}

const ignored = new Set([
  '任务',
  '帮我',
  '一个',
  '整理',
  '分析',
  '需要',
  '创建',
  '进行',
  '下一',
  '项目',
  '更新',
  '测试',
  '确认',
  '目前',
  '继续',
  '完成',
  '处理',
  '工作',
  '相关',
  '最新',
  '报告',
  '记录',
  '计划',
  '我们',
  '一下',
  '检查',
  '需求',
  '修改',
  '问题',
  '使用',
  '文件',
  '文档',
  '撰写',
  '生成',
  '制作',
  '优化',
  '支持',
  '版本',
  '开发',
  '系统',
  'the',
  'for',
  'and',
  'with',
])
const norm = (s: string) => s.normalize('NFKC').toLowerCase()
function terms(s: string) {
  const words = new Set<string>()
  for (const token of norm(s).match(/[a-z][a-z0-9_-]{2,}|[\u3400-\u9fff]{2,}/g) || []) {
    if (/^[a-z]/.test(token)) words.add(token)
    else for (let i = 0; i < token.length - 1; i++) words.add(token.slice(i, i + 2))
  }
  return [...words].filter((w) => !ignored.has(w)).slice(0, 32)
}
export function subject(title: string) {
  const words = terms(title)
  return (s: string) => {
    const target = norm(s)
    return words.reduce((n, w) => n + (target.includes(w) ? (w.length >= 4 ? 2 : 1) : 0), 0)
  }
}

export function sharedThread(d: Desk, s: Session) {
  return (
    s.multipleTopics ||
    d.sessionTasks(s).filter((t) => t.driver_agent === s.agent && t.session_ref === s.id).length > 1
  )
}

export type Recall = { doc: Doc; reason: string; snippet: string; rank: number }
// The single-line hint beside a question needs stronger evidence than a
// related-memory list. Omit it if competing notes also look applicable.
export function questionClue(rows: Recall[], question: string) {
  const score = subject(question)
  const matches = rows.filter((m) => m.rank > 1 && score(m.snippet) >= 2)
  return matches.length === 1 ? matches[0] : undefined
}

export function recall(
  d: Desk,
  t: Task | undefined,
  s: Session | undefined,
  title: string,
  scope = '',
  decisionsOnly = false,
) {
  const score = subject(title)
  const ref = t?.continuation?.memory
  const shared = s && sharedThread(d, s)
  const seen = new Set<string>()
  const candidates: Recall[] = []
  // Desk supplies newest first. Retire previous versions BEFORE checking
  // relevance or safety, so a superseded fact cannot reappear as a fallback.
  for (const m of d.docs) {
    if (scope && m.source_id !== scope) continue
    if (decisionsOnly && !(m.task_ids?.length || (m.task && m.title.startsWith('决定 · '))))
      continue
    if (m.rel_path && !m.session && !m.task) {
      const key = JSON.stringify([m.source_id, m.workspace, m.rel_path])
      if (seen.has(key)) continue
      seen.add(key)
    }
    let reason = '',
      rank = 0
    if (m.task || m.task_ids?.length) {
      if (!t || (m.task !== t.id && !m.task_ids?.includes(t.id))) continue
      reason = m.task ? '任务笔记' : '已采纳记忆'
      rank = 4
    } else if (ref && sameRef(ref, memoryRef(m))) {
      reason = '来源记忆'
      rank = 3
    } else {
      if (
        !s ||
        m.source_id !== s.agent ||
        (m.workspace && s.workspace && m.workspace !== s.workspace)
      )
        continue
      if (m.session) {
        if (m.session !== s.id) continue
        // A feed may publish a rule for the whole checklist. Only accept
        // an explicit thread-wide heading, never another step's free text.
        const rule =
          m.kind === 'feed' &&
          !s.multipleTopics &&
          s.title.trim() &&
          m.title.startsWith(s.title) &&
          /^(?:通用)?(?:工作)?(?:要求|规则|约定)$/.test(m.title.slice(s.title.length).trim())
        if (shared && !rule) continue
        reason = rule ? '会话要求' : '同一会话'
        rank = 2
      } else {
        if (!s.workspace || m.workspace !== s.workspace || score(m.title) < 2) continue
        reason = '同工作区 · 标题相关'
        rank = 1
      }
    }
    if (
      !safe(m.title) ||
      !m.content ||
      sensitive.test(m.content) ||
      internal.test(m.content.trim()) ||
      m.content.includes('```')
    )
      continue
    const lines = m.content.slice(0, 6000).split(/\r?\n/)
    let best = -1,
      snippet = ''
    for (let i = 0; i < lines.length; i++) {
      const line = lines[i].trim()
      if (
        !line ||
        /^(?:#|---|来源[：:]|[\[{])/.test(line) ||
        (!m.task_ids?.length && line === m.title)
      )
        continue
      if (internal.test(line)) {
        snippet = ''
        break
      }
      const value = safe(line, 130)
      if (!value) continue
      const relevance =
        Math.min(score(value), 6) + (/决定|采用|改为|约定|口径|下一步|待确认/.test(value) ? 2 : 0)
      if (relevance > best) {
        best = relevance
        snippet = value
      }
      // Only the original summary is part of a confirmed MCP memory preview.
      if (m.task_ids?.length) break
    }
    if (snippet) candidates.push({ doc: m, reason, snippet, rank })
  }
  const snippets = new Set<string>()
  return candidates
    .sort((a, b) => b.rank - a.rank)
    .filter((m) => {
      if (snippets.has(m.snippet)) return false
      snippets.add(m.snippet)
      return true
    })
    .slice(0, decisionsOnly ? undefined : 3)
}

// A dated review belongs to the exact task. Prefer a newer receipt and
// avoid borrowing free text from a multi-topic conversation.
export function progressEvidence(d: Desk, t: Task, scope = '') {
  const review = t.continuation?.review
  return (
    (!scope || t.proof?.agent === scope ? safe(t.proof?.text) : '') ||
    safe(t.receipt) ||
    (!t.found && !scope && record(d, t)) ||
    (review && (!scope || scope === review.agent) && safe(review.evidence, 200)) ||
    (!t.found && safe(t.summary)) ||
    ''
  )
}

export function checkpoint(d: Desk, t: Task, scope = '') {
  const owner = d.taskAgent(t)
  const sessions = d
    .taskSessions(t)
    .filter((s) => (!scope || s.agent === scope) && (!owner || owner === s.agent))
  const s =
    sessions.find((s) => d.explicit(s, t)) || (sessions.length === 1 ? sessions[0] : undefined)
  const shared = !!s && sharedThread(d, s)
  const last = progressEvidence(d, t, scope) || (!shared && safe(s?.detail)) || ''
  const memory = recall(d, t, s, t.title, scope)
  const point = d.plan.history.find((p) => p.timer.id === t.id)
  return { s, shared, last, memory, point }
}
