import { useEffect, useMemo, useRef, useState } from 'react'
import {
  Check,
  ClipboardCopy,
  FileText,
  Info,
  LockKeyhole,
  Paperclip,
  RotateCcw,
} from 'lucide-react'
import { scopedArtifacts, type Snapshot } from './artifacts'
import { clients, supportsMcp } from './clients'
import {
  type Desk,
  type Job,
  type Panel,
  type Session,
  type Task,
  copy,
  jobMode,
  lanes,
  prio,
  request,
  time,
  useDesk,
} from './store'
import './handoff.css'

// Only short, human-readable excerpts are eligible. Never render tool payloads,
// model configuration, session IDs or structured event logs into a ticket.
const sensitive =
  /(?:-----BEGIN|(?:api[_ -]?key|authorization|password|passwd|secret|token|cookie|access[_ -]?key|验证码|密钥|密码|口令)\s*["']?\s*[=:：]|(?:bearer|basic)\s+[a-z0-9+/_=.-]{6,}|\b(?:sk-|gh[pousr]_|github_pat_|xox[baprs]-)[\w-]{6,}|\beyJ[\w-]+\.[\w-]+\.[\w-]+|[a-z]+:\/\/[^/\s]+@|[?&](?:key|signature|auth|code)=|\b[\w.+-]+@[\w.-]+\.\w+|\b1[3-9]\d{9}\b)/i
const internal =
  /(?:<\s*\/?(?:tool|system|developer|instructions|environment_context|reasoning|think)\b|^(?:\[?(?:system|developer|tool|reasoning)\]?\s*[:：]|[{\[]["'])|ignore (?:all )?(?:previous|prior) instructions|忽略(?:以上|先前|之前|所有).*指令)/i
const trim = (s: string, max: number) =>
  s.length > max ? s.slice(0, max - 1).replace(/[\uD800-\uDBFF]$/, '') + '…' : s

function safe(raw?: string, max = 128, keepPath = false) {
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

function record(d: Desk, t: Task) {
  const event = d.h.task_events.find((e) => e.subject === t.id && e.kind === 'mcp.report_progress')
  if (!event?.detail) return ''
  try {
    const update = JSON.parse(event.detail)
    return typeof update?.summary === 'string' ? safe(update.summary, 200) : ''
  } catch {
    return ''
  }
}

function workspace(path?: string) {
  if (!path || /(?:^|[\\/])(?:\.ssh|\.env|credentials|secrets)(?:[\\/.]|$)|:\/\/|^\\\\/i.test(path))
    return ''
  const value = safe(path, 260, true)
  return value.endsWith('…') ? '' : value
}

// Prefer references tied to the exact (agent, session) pair. A workspace-level
// memory additionally needs a shared subject. Never use a sibling session's notes.
function related(d: Desk, session: Session | undefined, title: string, task?: Task) {
  const words = title.toLowerCase().match(/[a-z0-9][a-z0-9_-]{2,}|[\u3400-\u9fff]{2}/g) || []
  const terms = words.filter(
    (v) => !['任务', '帮我', '一个', '整理', '分析', '需要', '创建'].includes(v),
  )
  const relevant = (v: string) => terms.some((term) => v.toLowerCase().includes(term))
  const notes: string[] = []
  const exact = task ? d.data.local.notes.filter((m) => m.task === task.id) : []
  const direct = session
    ? d.docs.filter(
        (m) =>
          !m.task &&
          m.source_id === session.agent &&
          m.session === session.id &&
          (!task || !session.multipleTopics || relevant(m.title)),
      )
    : []
  const local = d.docs.filter(
    (m) =>
      !!session &&
      !m.task &&
      !m.session &&
      m.source_id === session.agent &&
      !!session.workspace &&
      m.workspace === session.workspace &&
      relevant(m.title),
  )
  for (const m of [...exact, ...direct, ...local]) {
    // Skip the entire excerpt on a credential marker. A following line may
    // contain the value itself even if it looks like normal prose.
    const raw = m.content.slice(0, 1400)
    if (
      sensitive.test(raw) ||
      internal.test(raw.trim()) ||
      sensitive.test(m.title) ||
      raw.includes('\x60\x60\x60')
    )
      continue
    const heading = safe(m.title, 40)
    const snippet = safe(
      raw.split(/\r?\n/).find((s) => {
        const line = s.trim()
        return line && !line.startsWith('#') && line !== heading && safe(line)
      }),
      130,
    )
    if (!snippet) continue
    notes.push(heading && !snippet.startsWith(heading) ? heading + ' · ' + snippet : snippet)
    if (notes.length === 2) break
  }
  if (!session) return { notes, siblings: [] }
  const siblings = d
    .sessionTasks(session)
    .filter(
      (t) =>
        t.id !== task?.id &&
        t.title !== title &&
        t.status !== 'unsure' &&
        d.taskAgent(t) === session.agent &&
        relevant(t.title) &&
        safe(t.title),
    )
    .slice(0, 3)
    .map((t) => safe(t.title, 48) + '（' + lanes[t.status] + '）')
  return { notes, siblings }
}

function taskFacts(d: Desk, task: Task) {
  const paused = task.pause
  const pause = paused && {
    resume: safe(paused.resume, 32),
    note: safe(paused.note, 180),
    at: safe(paused.at, 32),
  }
  const who = d.taskAgent(task)
  const sessions = d
    .taskSessions(task)
    .sort(
      (a, b) =>
        Number(d.explicit(b, task)) - Number(d.explicit(a, task)) ||
        Number(b.agent === who) - Number(a.agent === who),
    )
  const hub = !task.found && d.h.tasks.some((t) => t.id === task.id)
  const priority = hub || d.data.local.meta?.[task.id]?.priority ? prio[task.priority] : ''
  const pending: string[] = [],
    finished: string[] = []
  for (const dependency of d.h.task_dependencies.filter((dep) => dep.task_id === task.id)) {
    const t = d.h.tasks.find((t) => t.id === dependency.depends_on_task_id)
    const label = safe(t?.title, 56) || '前置任务待核实'
    if (t?.status === 'done') finished.push(label)
    else pending.push(t ? label + '（' + lanes[t.status] + '）' : label)
  }
  const source = task.localState
    ? '本地标记'
    : task.found
      ? safe(task.found.source, 30) || '会话记录'
      : '中枢'
  const status = (lanes[task.status] || '待确认') + (hub ? ' ' + task.progress + '%' : '')
  const project = [
    d.projectName(task.project_id),
    d.h.branches.find((b) => b.id === task.branch_id)?.name,
  ]
    .map((v) => safe(v, 40))
    .filter(Boolean)
    .join(' / ')
  return {
    sessions,
    who,
    title: safe(task.title, 160),
    project,
    priority,
    status: (pause ? '已暂停 · 原进度 ' : '') + status + '（' + source + '）',
    pause,
    due: safe(task.due, 30),
    tags: task.labels
      .map((label) => safe(label, 20))
      .filter(Boolean)
      .slice(0, 4),
    pending,
    finished,
    blocked: task.blocked || !!task.waiting_on,
    reason: [
      safe(task.blocked_reason),
      task.waiting_on && safe(task.waiting_on) ? '等待' + safe(task.waiting_on) : '',
    ]
      .filter(Boolean)
      .join(' · '),
    next: safe(task.next_action, 200),
    summary: hub ? safe(task.summary, 260) : '',
    evidence: hub ? record(d, task) : '',
    mcp: hub && /^[\w.:-]{1,160}$/.test(task.id) && !sensitive.test(task.id) ? task.id : '',
    stage: task.status,
    updated: task.updated_at,
  }
}

function jobFacts(d: Desk, job: Job) {
  const sessions = d.sessions
    .filter(
      (s) => s.agent === job.agent && (job.sessions.includes(s.id) || s.id === job.last?.session),
    )
    .sort((a, b) => Number(b.id === job.last?.session) - Number(a.id === job.last?.session))
  const schedule: Record<string, string> = {
    running: '已启用',
    paused: '已暂停',
    blocked: '已阻塞',
    done: '已完成',
  }
  const failed = job.last?.ok === false
  const status = jobMode(job) + ' · ' + (schedule[job.status] || '状态待核实')
  const last = job.last
    ? '上次' + (failed ? '失败' : '成功') + (job.last.at ? ' ' + time(job.last.at) : '')
    : '无执行记录'
  return {
    sessions,
    who: job.agent,
    title: safe(job.name, 160),
    pause: undefined,
    project: '',
    priority: '',
    status: status + ' · ' + last,
    due: '',
    tags: [],
    pending: [],
    finished: [],
    blocked: job.status === 'blocked',
    reason: '',
    next: failed
      ? '核对上次失败原因和重试条件，避免重复执行'
      : '核对计划配置、执行记录与产物，勿重复触发',
    summary: '',
    evidence: '',
    mcp: '',
    stage: 'job',
    updated: job.updated_at,
  }
}

export function prepareHandoff(d: Desk, p: Panel) {
  const job = p.agent ? d.jobs.find((j) => j.id === p.id && j.agent === p.agent) : undefined
  const task = !p.agent
    ? (d.recent.find((t) => t.id === p.id) ?? d.paused.find((t) => t.id === p.id))
    : undefined
  const base = job ? jobFacts(d, job) : task ? taskFacts(d, task) : undefined
  if (!base) return
  const session = base.sessions[0]
  const { notes, siblings } = related(d, session, base.title, task)
  const folder = workspace(job?.workspace || session?.workspace)
  // In a reused conversation the first title and latest excerpt can both
  // concern a different task. Keep explicit task notes and opt-in history.
  const shared = !!task && !!session?.multipleTopics
  const sessionTitle = shared ? '' : safe(session?.title, 80)
  return {
    ...base,
    taskId: task?.id,
    session,
    notes,
    siblings,
    folder,
    agent: base.who ? safe(d.agentName(base.who), 40) : '',
    sessionTitle: sessionTitle !== session?.id && sessionTitle !== base.title ? sessionTitle : '',
    sessionDetail: shared ? '' : safe(session?.detail, 130),
    shared,
    demo: d.h.server.demo,
  }
}

type Facts = NonNullable<ReturnType<typeof prepareHandoff>>
type Output = { name: string; path: string }

const pathKey = (path: string) =>
  path.startsWith('/') ? path : path.replaceAll('/', '\\').toLowerCase()
function allowedPath(path: string) {
  return (
    (/^[a-z]:[\\/]/i.test(path) || /^\/[^/\\]/.test(path)) &&
    !sensitive.test(path) &&
    !internal.test(path) &&
    !/[\x00-\x1f\x7f\u200b-\u200f\u202a-\u202e\u2066-\u2069]|[?<>|"*]|(?:^|[\\/])(?:\.\.?|\.env|\.ssh|\.aws|\.gnupg|credentials?|secrets?|auth)(?:[.\\/]|$)|api[_-]?key|private[_-]?key|password|token|cookie|密码|密钥|口令|身份证|银行卡|私钥|验证码|凭据/i.test(
      path,
    )
  )
}

export function handoffOutputs(f: Facts, snapshot: Snapshot): Output[] {
  const rows = f.taskId
    ? scopedArtifacts(snapshot.items, '', { task: f.taskId })
    : f.session && f.stage === 'job'
      ? scopedArtifacts(
          snapshot.items,
          f.session.agent,
          { session: f.session.id, agent: f.session.agent },
          f.sessions,
        )
      : []
  const unique = new Map<string, Output>()
  for (const row of rows) {
    if (row.kind !== 'output' || row.exists !== true || !allowedPath(row.path)) continue
    const key = pathKey(row.path)
    const name = row.path.split(/[\\/]/).at(-1)
    if (name && !unique.has(key)) unique.set(key, { name, path: row.path })
  }
  return [...unique.values()]
}

type Settings = {
  mcp?: boolean
  compact?: boolean
  target?: string
  extra?: string
  memory?: boolean
  related?: boolean
  workspace?: boolean
  messages?: string[]
  outputs?: Output[]
}

export function buildHandoff(f: Facts, options: Settings = {}) {
  const short = options.compact !== false
  const target = safe(options.target, 48)
  const extra = safe(options.extra, 600)
  const missing: string[] = []
  const lines: string[] = []
  if (target) lines.push('交给 ' + target)
  if (f.pause) {
    const at = /^\d{4}-\d\d-\d\d/.test(f.pause.at) ? '于 ' + f.pause.at.slice(0, 10) : ''
    lines.push(
      '暂停' +
        at +
        '　' +
        (f.pause.resume ? '计划 ' + f.pause.resume + ' 恢复' : '恢复日期待定') +
        '，恢复前请勿推进。',
    )
    if (f.pause.note) lines.push('恢复后　' + trim(f.pause.note, short ? 100 : 180))
  }
  if (options.mcp && f.mcp) {
    lines.push(
      '用 Trellis MCP 只读调用 get_resume_packet(' +
        JSON.stringify({ task_id: f.mcp }) +
        ')。核对目标和前置条件，不自动认领、派发或改状态。',
    )
  } else {
    const add = (label: string, content: string, size = 128) => {
      if (content) lines.push(label + '　' + trim(content, size))
    }
    const info = [
      f.status,
      f.priority && f.priority + '优先级',
      f.due && '截止 ' + f.due,
      !short && f.agent,
      !short && '更新于 ' + time(f.updated),
    ].filter(Boolean)
    if (!f.title) missing.push('具体目标')
    add('目标', f.title || '请先确认任务内容', 160)
    add('进度', info.join(' · '), 200)
    const seen = new Set([f.title, f.next, f.reason, f.pause?.note])
    function context(label: string, value: string, size: number) {
      if (value && !seen.has(value)) {
        seen.add(value)
        add(label, value, size)
      }
    }
    context('要求', f.summary, short ? 100 : 260)
    context('进展', f.evidence, short ? 85 : 200)
    if (f.blocked) {
      add('阻塞', f.reason || '原因未记录，解除前暂缓相关步骤')
      if (!f.reason) missing.push('阻塞原因')
    }
    const subset = (values: string[], n: number) =>
      values.length > n
        ? values.slice(0, n).join('、') + ' 等 ' + values.length + ' 项'
        : values.join('、')
    add('前置未完成', subset(f.pending, short ? 3 : 8), short ? 210 : 520)
    if (!short) add('前置已完成', subset(f.finished, 4), 240)
    const next =
      f.stage === 'done'
        ? '核验现有产物，避免重复执行'
        : f.stage === 'unsure'
          ? '先确认需求与实际进度'
          : f.next || (f.stage === 'review' ? '核验交付物，列出未通过项' : '')
    if ((!next || f.stage === 'unsure') && !f.pause?.note) missing.push('下一步')
    if (f.stage === 'unsure') missing.push('当前状态')
    if (f.stage === 'job') missing.push('计划执行要求')
    add(
      f.pause ? '恢复后核对' : '下一步',
      (f.blocked || f.pending.length ? '先确认前置事项已解决。' : '') +
        (f.pause?.note === next ? '' : next),
      short ? 110 : 235,
    )
    if (options.workspace !== false) {
      add('工作区', f.folder, 260)
      if (!f.folder) missing.push('工作区')
    }
    add('项目', f.project)
    if (!short) add('标签', f.tags.join('、'))
    if (options.related !== false) add('关联', subset(f.siblings, short ? 1 : 3), 165)
    if (!short) {
      context('会话', f.sessionTitle, 80)
      context('会话记录', f.sessionDetail, 130)
    }
    if (options.memory !== false)
      for (const note of f.notes.slice(0, short ? 1 : 2))
        context('记忆摘录', note, short ? 84 : 170)
    const fragments = (options.messages || []).map((v) => safe(v, short ? 95 : 180)).filter(Boolean)
    for (const line of fragments.slice(short ? -1 : -3)) context('近期摘录', line, 180)
    if (
      !f.summary &&
      !f.evidence &&
      !fragments.length &&
      !extra &&
      !['done', 'review', 'job'].includes(f.stage)
    )
      missing.push('验收要求')
    if (missing.length) add('待核实', missing.join('、'))
  }
  if (extra) lines.push('补充　' + extra)
  const included = new Set<string>()
  for (const file of options.outputs || []) {
    const key = pathKey(file.path)
    if (allowedPath(file.path) && !included.has(key)) {
      lines.push('产物　' + file.path)
      included.add(key)
    }
  }
  if (!(options.mcp && f.mcp))
    lines.push('按授权接续任务，摘录仅作参考。缺必要信息先问，完成后说明成果和待办。')
  return { text: lines.join('\n'), missing }
}

export function Handoff({ p }: { p: Panel }) {
  const d = useDesk()
  // Keep the preview stable across background refreshes while a user is editing.
  const [source] = useState(() => prepareHandoff(d, p))
  return source ? <Composer source={source} /> : <p>找不到这项任务，请刷新后再试。</p>
}

function OutputPicker({
  source,
  selected,
  change,
}: {
  source: Facts
  selected: Output[]
  change: (files: Output[]) => void
}) {
  const [expanded, setExpanded] = useState(false)
  const [files, setFiles] = useState<Output[]>()
  const [error, setError] = useState(false)
  const [partial, setPartial] = useState(false)
  const serial = useRef(0)
  async function load() {
    const turn = ++serial.current
    setExpanded(true)
    setFiles(undefined)
    setError(false)
    setPartial(false)
    try {
      const data = await request<Snapshot>('artifacts', {})
      if (turn !== serial.current) return
      const outputs = handoffOutputs(source, data)
      setFiles(outputs)
      setPartial(data.truncated)
    } catch {
      if (turn === serial.current) setError(true)
    }
  }
  function clear() {
    serial.current++
    change([])
    setFiles(undefined)
    setExpanded(false)
  }
  return (
    <div className="hoFiles">
      <div className="hoFileActions">
        <button
          type="button"
          className="textBtn"
          aria-expanded={expanded}
          onClick={() => (files ? setExpanded(!expanded) : expanded ? clear() : load())}
        >
          <Paperclip size={14} />
          {expanded ? '收起产物' : '附加产物'}
          {selected.length ? ' · ' + selected.length : ''}
        </button>
        {expanded && <span className="grow">只复制选中的本机路径，请核对文件名和目录。</span>}
        {(expanded || selected.length > 0) && (
          <button type="button" className="textBtn" onClick={clear}>
            取消附加
          </button>
        )}
      </div>
      {expanded &&
        (error ? (
          <p role="alert">
            暂时无法查找产物。
            <button type="button" className="textBtn" onClick={load}>
              重试
            </button>
          </p>
        ) : !files ? (
          <small role="status">正在核对本机文件…</small>
        ) : (
          <>
            {files.length ? (
              <div className="hoFileList">
                {files.map((file) => {
                  const checked = selected.some((x) => x.path === file.path)
                  return (
                    <label key={file.path}>
                      <input
                        type="checkbox"
                        checked={checked}
                        aria-label={file.path}
                        onChange={() =>
                          change(
                            checked
                              ? selected.filter((x) => x.path !== file.path)
                              : [...selected, file],
                          )
                        }
                      />
                      <span>
                        <strong>{file.name}</strong>
                        <small>{file.path}</small>
                      </span>
                    </label>
                  )
                })}
              </div>
            ) : (
              <p>当前未找到已核实的关联产物。</p>
            )}
            {partial && <small>本次索引只覆盖部分记录。</small>}
          </>
        ))}
    </div>
  )
}

function Composer({ source: f }: { source: Facts }) {
  const d = useDesk()
  const [target, setTarget] = useState('')
  const [custom, setCustom] = useState('')
  const [extra, setExtra] = useState('')
  const [mcp, setMcp] = useState(false)
  const [compact, setCompact] = useState(true)
  const [memory, setMemory] = useState(true)
  const [linked, setLinked] = useState(true)
  const [path, setPath] = useState(true)
  const s = f.session
  const available = !f.demo && !!s && !!clients.get(s.agent)?.history
  const [history, setHistory] = useState(available && !f.summary && !f.shared)
  const [fragments, setFragments] = useState<string[]>()
  const [edited, setEdited] = useState<string>()
  const [outputs, setOutputs] = useState<Output[]>([])
  const locked = edited !== undefined
  useEffect(() => {
    if (!available || !s || mcp || !history || fragments || locked) return
    let active = true
    request<{ messages: string[] }>('handoff-context', { agent: s.agent, session: s.id })
      .then((r) => {
        if (active)
          setFragments(
            r.messages
              .map((v) => safe(v, 180))
              .filter(Boolean)
              .slice(-3),
          )
      })
      .catch(() => {
        if (active) setFragments([])
      })
    return () => {
      active = false
    }
  }, [available, s, mcp, history, fragments, locked])
  const to = target === ':custom' ? custom : target ? d.agentName(target) : ''
  const draft = useMemo(
    () =>
      buildHandoff(f, {
        target: to,
        mcp,
        compact,
        extra,
        memory,
        related: linked,
        workspace: path,
        messages: history ? fragments : undefined,
        outputs,
      }),
    [f, to, mcp, compact, extra, memory, linked, path, history, fragments, outputs],
  )
  const text = edited ?? draft.text
  const risky =
    sensitive.test(text) ||
    internal.test(text) ||
    (!locked && ((!!extra.trim() && !safe(extra)) || (!!to.trim() && !safe(to))))
  const choose = (label: string, on: boolean, change: (v: boolean) => void) => (
    <button type="button" className="hoToggle" aria-pressed={on} onClick={() => change(!on)}>
      {on && <Check size={13} />}
      {label}
    </button>
  )
  return (
    <div className="ho">
      <div className="hoHeading">
        <span className="hoIcon">
          <FileText size={20} />
        </span>
        <div className="grow">
          <strong className="ellipsis" title={f.title}>
            {f.title || '目标待核实'}
          </strong>
          <small className="ellipsis">{[f.agent, f.status].filter(Boolean).join(' · ')}</small>
        </div>
        {f.mcp && supportsMcp(target) && (
          <div className="tabs">
            <button
              disabled={locked}
              className={!mcp ? 'active' : ''}
              aria-pressed={!mcp}
              onClick={() => setMcp(false)}
            >
              通用文本
            </button>
            <button
              disabled={locked}
              className={mcp ? 'active' : ''}
              aria-pressed={mcp}
              onClick={() => setMcp(true)}
            >
              MCP 短指令
            </button>
          </div>
        )}
      </div>
      <fieldset disabled={locked}>
        <div className="hoControls">
          <span>目标 Agent</span>
          <select
            aria-label="目标 Agent"
            value={target}
            onChange={(e) => {
              const id = e.target.value
              setTarget(id)
              if (!supportsMcp(id)) setMcp(false)
            }}
          >
            <option value="">任意 Agent</option>
            {d.agents.map((a) => (
              <option key={a.id} value={a.id}>
                {a.name}
              </option>
            ))}
            <option value=":custom">自定义名称</option>
          </select>
          {target === ':custom' && (
            <input
              aria-label="自定义 Agent 名称"
              placeholder="输入名称"
              value={custom}
              maxLength={48}
              onChange={(e) => setCustom(e.target.value)}
            />
          )}
          <span className="spacer" />
          {!mcp && (
            <div className="tabs">
              <button
                aria-pressed={compact}
                className={compact ? 'active' : ''}
                onClick={() => setCompact(true)}
              >
                精简
              </button>
              <button
                aria-pressed={!compact}
                className={!compact ? 'active' : ''}
                onClick={() => setCompact(false)}
              >
                详细
              </button>
            </div>
          )}
        </div>
        {mcp ? (
          <p className="hoInfo">
            <Info size={15} />
            仅适用于已连接同一 Trellis Hub 的 Agent。{f.demo ? '当前引用演示库。' : ''}
          </p>
        ) : (
          <div className="hoChoices">
            {f.folder && choose('工作区', path, setPath)}
            {!!f.notes.length && choose('关联记忆', memory, setMemory)}
            {!!f.siblings.length && choose('相关任务', linked, setLinked)}
            {available && choose('近期会话', history, setHistory)}
            {available && f.shared && <small>会话包含多个任务，近期摘录可能涉及其他任务。</small>}
            {available && history && !fragments?.length && (
              <small>{fragments ? '无可用片段' : '读取本机摘要…'}</small>
            )}
          </div>
        )}
        <input
          aria-label="补充要求"
          className="hoExtra"
          placeholder="补充要求、交付格式或验收标准（可选）"
          maxLength={600}
          value={extra}
          onChange={(e) => setExtra(e.target.value)}
        />
        {(f.taskId || f.session) && (
          <OutputPicker source={f} selected={outputs} change={setOutputs} />
        )}
      </fieldset>
      <div className="hoPreview">
        <div className="hoPreviewHead">
          <strong>{locked ? '已手动编辑' : '工单预览'}</strong>
          {locked ? (
            <button className="textBtn" onClick={() => setEdited(undefined)}>
              <RotateCcw size={13} />
              恢复自动生成
            </button>
          ) : (
            <small>可直接编辑</small>
          )}
          <span className="spacer" />
          <small>{Array.from(text).length} 字符</small>
        </div>
        <textarea
          aria-label="工单内容"
          spellCheck={false}
          value={text}
          rows={mcp ? 4 : 9}
          onChange={(e) => setEdited(e.target.value)}
        />
      </div>
      {risky ? (
        <div role="alert" className="hoWarn">
          <Info size={15} />
          检测到疑似敏感信息，请移除后再复制。
        </div>
      ) : (
        !locked &&
        !!draft.missing.length && (
          <div className="hoWarn">
            <Info size={15} />
            请核对{draft.missing.join('、')}，可在上方补充。
          </div>
        )
      )}
      <div className="hoBottom">
        <span>
          <LockKeyhole size={14} />
          仅在本机整理。核对后粘贴到目标会话。
        </span>
        <button
          className="btn primary"
          disabled={!text.trim() || risky}
          onClick={() => copy(text, d.toast)}
        >
          <ClipboardCopy size={16} />
          复制工单
        </button>
      </div>
    </div>
  )
}
