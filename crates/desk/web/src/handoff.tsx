import { WorkAction } from './workOrders'
import { guidance } from './workSignals'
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
import { waitLabel } from './waiting'
import { kinds as capabilityKinds, modes, suggestions } from './capabilityModel'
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

import {
  internal,
  recall,
  record,
  safe,
  sensitive,
  sharedThread,
  subject,
  trim,
  progressEvidence,
} from './recall'

function workspace(path?: string) {
  if (!path || /(?:^|[\\/])(?:\.ssh|\.env|credentials|secrets)(?:[\\/.]|$)|:\/\/|^\\\\/i.test(path))
    return ''
  const value = safe(path, 260, true)
  return value.endsWith('…') ? '' : value
}

// Prefer references tied to the exact (agent, session) pair. A workspace-level
// memory additionally needs a shared subject. Never use a sibling session's notes.
function related(d: Desk, session: Session | undefined, title: string, task?: Task) {
  const relevant = subject(title)
  const notes = recall(d, task, session, title)
    .slice(0, 2)
    .map(({ doc, snippet }) => {
      const heading = safe(doc.title, 40)
      return heading && !snippet.startsWith(heading) ? heading + ' · ' + snippet : snippet
    })
  if (!session) return { notes, siblings: [] }
  const siblings = d
    .sessionTasks(session)
    .filter(
      (t) =>
        t.id !== task?.id &&
        t.title !== title &&
        t.status !== 'unsure' &&
        d.taskAgent(t) === session.agent &&
        relevant(t.title) >= 2 &&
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
    : task.continuation?.review
      ? '历史复盘'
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
      task.waiting_on && safe(task.waiting_on) ? safe(waitLabel(task)) : '',
    ]
      .filter(Boolean)
      .join(' · '),
    next: safe(task.next_action, 200),
    summary: hub ? safe(task.summary, 260) : '',
    evidence: hub ? record(d, task) : progressEvidence(d, task),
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
  const shared = !!task && !!session && sharedThread(d, session)
  return {
    ...base,
    taskId: task?.id,
    restrictions: [
      ...(task?.constraints || []),
      ...(task?.work ? guidance(task.work) : []),
      ...(task?.conflict ? ['回执有冲突，核对完成与返工依据后再推进'] : []),
    ],
    session,
    notes,
    siblings,
    folder,
    agent: base.who ? safe(d.agentName(base.who), 40) : '',
    sessionTitle: '',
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
  capability?: string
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
  for (const constraint of f.restrictions || []) lines.push('当前约束　' + constraint)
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
        JSON.stringify({ task_id: f.mcp, ...(short ? { compact: true } : {}) }) +
        ')。先核对目标、前置条件、回报和已采纳决定，不自动认领、派发或改状态。',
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
    add('目标', f.title || '先查原任务和最近回报', 160)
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
          ? '先查原请求、最近回报和交付记录'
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
    if (missing.length) add('先自行核实', missing.join('、'))
  }
  const recommendation = safe(options.capability, 120)
  if (recommendation) lines.push('可选能力　' + recommendation + '。先核对当前会话是否可用。')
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
    lines.push(
      '先在授权范围内核对最新进展和已采纳决定，摘录仅作参考。先做不受阻的已授权步骤，完成后说明成果和待办。',
    )
  lines.push(
    '已有依据且仍适用的事项不重复问。仅将影响下一步且无法核实的选择、冲突或必要授权合并询问，附上建议。未答复不代表同意。',
  )
  return { text: lines.join('\n'), missing }
}

export function Handoff({ p }: { p: Panel }) {
  const d = useDesk()
  // Keep the preview stable across background refreshes while a user is editing.
  const [source] = useState(() => prepareHandoff(d, p))
  if (p.sid) {
    const s = d.sessions.find((v) => v.agent === p.agent && v.id === p.sid)
    if (!s) return <p>会话已变化，请重新选择。</p>
    const tasks = d.sessionTasks(s)
    return (
      <div className="dispatchSelect">
        <strong>选择要移交的任务</strong>
        <p>逐项核对范围和接手方。打开预览不会发送工单。</p>
        {!tasks.length && <p>还没有关联任务。可先关联已有任务或新建任务。</p>}
        {tasks.map((t) => (
          <button
            className="option"
            key={t.id}
            onClick={() => d.open({ type: 'handoff', id: t.id })}
          >
            <span className="grow">
              {t.title}
              <small>{t.blocked ? '阻塞' : lanes[t.status]}</small>
            </span>
            <b>派单 →</b>
          </button>
        ))}
        <div className="line">
          <button className="btn" onClick={() => d.open({ ...p, type: 'link' })}>
            关联已有任务
          </button>
          <button className="btn" onClick={() => d.open({ ...p, type: 'new' })}>
            新建任务
          </button>
        </div>
      </div>
    )
  }
  return source ? (
    <Composer source={source} initial={p.capability} />
  ) : (
    <p>找不到这项任务，请刷新后再试。</p>
  )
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

type TaskAccess = {
  version: string
  driver: string | null
  agent: string | null
  done: boolean
  claim: boolean
}
function Access({ id, target }: { id: string; target: string }) {
  const [access, setAccess] = useState<TaskAccess>()
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState(false)
  const { agentName } = useDesk()
  const label = (id: string) => agentName(id) || id
  const change = async (action: 'query' | 'read' | 'claim' | 'revoke') => {
    if (busy) return
    setBusy(true)
    try {
      setAccess(
        await request<TaskAccess>('mcp-access', {
          id,
          action,
          agent: target,
          version: access?.version,
        }),
      )
      setError(false)
    } catch {
      setError(true)
    } finally {
      setBusy(false)
    }
  }
  useEffect(() => {
    void change('query')
  }, [id])
  if (error)
    return (
      <div className="hoControls" role="alert">
        无法更新授权，任务可能有变化。
        <button className="btn" disabled={busy} onClick={() => change('query')}>
          重新读取
        </button>
      </div>
    )
  if (!access) return <p className="hoInfo">正在核对任务权限…</p>
  if (access.done) return <p className="hoInfo">任务已完成，重新打开后可授权。</p>
  const canGrant = target && supportsMcp(target) && access.driver !== target
  return (
    <>
      <p className="hoInfo" role="status">
        {access.driver ? '当前由 ' + label(access.driver) + ' 负责。' : ''}
        {access.agent
          ? label(access.agent) + (access.claim ? ' 可认领。' : ' 可查看。')
          : '暂无额外授权。'}
        {!target
          ? '请选择目标 Agent。'
          : canGrant && access.agent && access.agent !== target
            ? '授权给新接手方会替换现有授权。'
            : ''}
        复制文字不会改变权限。
      </p>
      {(canGrant || access.agent) && (
        <div className="hoControls">
          {canGrant && (
            <>
              <button
                className="btn"
                disabled={busy || (access.agent === target && !access.claim)}
                onClick={() => change('read')}
              >
                仅允许查看
              </button>
              {!access.driver && (
                <button
                  className="btn"
                  disabled={busy || (access.agent === target && access.claim)}
                  onClick={() => change('claim')}
                >
                  允许认领
                </button>
              )}
            </>
          )}
          {access.agent && (
            <button className="btn" disabled={busy} onClick={() => change('revoke')}>
              撤销授权
            </button>
          )}
        </div>
      )}
    </>
  )
}
function Composer({ source: f, initial }: { source: Facts; initial?: string }) {
  const d = useDesk()
  const [target, setTarget] = useState(initial ? d.capabilities.byId.get(initial)?.agent || '' : '')
  const [chosen, setChosen] = useState(initial || '')
  const task = f.taskId && d.recent.find((t) => t.id === f.taskId)
  const options = task && target && target !== ':custom' ? suggestions(d, task, target, true) : []
  const selected = options.find((r) => r.e.id === chosen)?.e
  const capability =
    selected && safe(selected.name, 70)
      ? [
          capabilityKinds[selected.kind],
          selected.name,
          selected.topics.slice(0, 2).join('、'),
          modes[selected.mode],
        ]
          .filter(Boolean)
          .join(' · ')
      : ''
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
        capability,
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
    [f, to, mcp, compact, extra, memory, linked, path, history, fragments, outputs, capability],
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
        {f.mcp && (!target || supportsMcp(target)) && (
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
      {task && (
        <div className="dispatchMethods">
          <span>移交给其他 Agent 可在下方选择接手方并预览工单。</span>
          <WorkAction t={task} />
        </div>
      )}
      <fieldset disabled={locked}>
        <div className="hoControls">
          <span>目标 Agent</span>
          <select
            aria-label="目标 Agent"
            value={target}
            onChange={(e) => {
              const id = e.target.value
              setTarget(id)
              setChosen('')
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
        </div>
        {mcp ? (
          <Access key={f.mcp} id={f.mcp} target={target} />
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
        {task && target && d.capabilities.inventory.length > 0 && (
          <div className="capFlex capOffer">
            {options.length ? (
              <>
                <span>可选能力</span>
                <select
                  aria-label="工单附带能力"
                  value={selected?.id || ''}
                  onChange={(ev) => setChosen(ev.target.value)}
                >
                  <option value="">不附带</option>
                  {options.map(({ e }) => (
                    <option key={e.id} value={e.id}>
                      {e.name} · {modes[e.mode]}
                    </option>
                  ))}
                </select>
                <small>仅附一行说明</small>
              </>
            ) : (
              <small>没有可核对的匹配项，接手方能力待确认。</small>
            )}
            {chosen && !capability && <span>原建议已失效，请重新核对工单。</span>}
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
