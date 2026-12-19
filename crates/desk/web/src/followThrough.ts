import type { Session, Task } from './store'
import { roundLabel, type Round } from './workSignals'

const minute = 60000
export function watchRun(s: Session, r?: Round, now = Date.now()) {
  if (
    !r ||
    r.session !== s ||
    !r.turn ||
    !r.requests.length ||
    r.hold ||
    r.limited ||
    r.probe.length === r.requests.length ||
    r.evidence ||
    now - r.last > 1440 * minute ||
    now < r.last
  )
    return
  if (r.status === 'interrupted' && s.state === 'idle') {
    return {
      attention: true,
      kind: '执行中断',
      at: r.last,
      why: '恢复前先核对已写入的内容和未完成步骤，避免重复执行。',
    }
  }
  if (r.status !== 'open' || !['active', 'unknown'].includes(s.state)) return
  const at = Math.max(r.last, Date.parse(s.updated_at) || 0)
  if (now - at < 10 * minute) return
  return {
    attention: now - at >= 15 * minute,
    kind: '进度待核对',
    at,
    why: '已超过 10 分钟没有新记录，执行结果未知。先核对最后动作和前置条件。',
  }
}

const names = { private: '公开范围', backup: '备份', real: '真实任务验证', format: '原格式' }
export function reviewGaps(r: Round) {
  if (!r.turn || !r.intent || r.status !== 'end' || r.hold || r.limited || !r.requests.length)
    return []
  const a = r.evidence?.turn === r.turn ? r.evidence : undefined
  const gaps: string[] = []
  if (r.gate) gaps.push('有前置条件，需核对是否满足')
  if (!a || !a.flags.includes(r.intent)) gaps.push('未找到明确交付回报')
  else if (a.flags.includes('gap')) gaps.push('回报中有未解决事项')
  else if (!a.flags.includes('verified')) gaps.push('未找到验证结论')
  for (const k of r.check) if (!a?.flags.includes(k)) gaps.push('回报未提及' + names[k])
  return gaps
}
export function followText(r: Round) {
  const when = new Date(r.start).toISOString()
  const gaps = reviewGaps(r)
  return (
    '请只核对本会话 ' +
    when +
    ' 开始的「' +
    roundLabel(r) +
    '」。' +
    (gaps.length
      ? gaps.join('，') + '。'
      : r.status === 'interrupted'
        ? '执行曾中断，请确认哪些改动已生效。'
        : '请先确认执行是否仍在推进。') +
    '先查已有日志、交付物和后续回复，列出依据、未完成项及恢复点。仅把仍需我决定的取舍合并提出。不要重复执行、扩大授权或代为验收。'
  )
}

const lists: Record<string, string[]> = {
  myagents: ['会话任务', '执行计划', '会话目标'],
  dsh: ['会话待办', '团队任务', '会话目标'],
  'claude-code': ['Claude Code 任务'],
  workbuddy: ['WorkBuddy 任务'],
  doubao: ['工作清单'],
  codex: ['执行计划', '会话目标'],
  opencode: ['会话待办'],
  gemini: ['会话待办'],
}
export function reconcile(sessions: Session[], tasks: (s: Session) => Task[], scope = '') {
  const groups = []
  for (const s of sessions) {
    if (scope && scope !== s.agent) continue
    const rows = tasks(s).filter(
      (t) =>
        t.found?.session === s.id &&
        t.found.agent === s.agent &&
        Object.hasOwn(lists, s.agent) &&
        lists[s.agent].includes(t.found.source) &&
        !t.missing &&
        !t.pause &&
        !t.localState &&
        !t.continuation &&
        ['done', 'doing', 'todo', 'review'].includes(t.found.status),
    )
    if (!rows.length) continue
    const closed = rows.filter(
      (t) =>
        t.found?.status === 'done' && t.status === 'done' && !t.conflict && !t.blocked && !t.hold,
    )
    const open = rows.filter((t) => !closed.includes(t))
    const blocked = open.filter((t) => t.blocked || t.hold || t.conflict)
    const stamp = Math.max(...rows.map((t) => Date.parse(t.found!.updated_at) || 0))
    const kind = blocked.length
      ? '先查阻塞或冲突'
      : !open.length
        ? '清单已勾完'
        : s.state === 'done'
          ? '本轮结束，清单未结'
          : s.state === 'active'
            ? '执行中'
            : '仍有未结项'
    groups.push({ s, stamp, open, blocked, closed, kind })
  }
  return groups.sort(
    (a, b) =>
      Number(!!b.blocked.length) - Number(!!a.blocked.length) ||
      Number(!!b.open.length) - Number(!!a.open.length) ||
      b.stamp - a.stamp,
  )
}
export function checklistText(g: ReturnType<typeof reconcile>[number]) {
  const at = g.stamp ? new Date(g.stamp).toISOString() : '时间未知'
  return (
    '请在本会话核对清单（最近一项更新于 ' +
    at +
    '），只查仍未结清的 ' +
    g.open.length +
    ' 项' +
    (g.blocked.length ? '，先看 ' + g.blocked.length + ' 项阻塞、暂停或冲突' : '') +
    '。对照后续消息和交付记录，合并已解决项，逐项列出剩余差异及依据。只提出需要我取舍的事项，不执行、重试或代为验收。'
  )
}
