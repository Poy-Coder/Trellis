import { WorkHistory } from './workPulse'
import { watchRun } from './followThrough'
import { DispatchButton } from './common'
import './connect.css'
import { guidance } from './workSignals'
import { OrderReview, WorkAction } from './workOrders'
import { useEffect, useRef, useState, type ReactNode } from 'react'
import { Handoff } from './handoff'
import { CapabilityDetail, TaskCapabilities } from './capabilities'
import { Checkpoint } from './focus'
import { ReplyDraft } from './reply'
import { clients, customMcp, manualLookup, resumeCommand } from './clients'
import { Discover } from './discover'
import { PausePanel, FollowTools } from './resume'
import { TaskProject, SessionProjects, ThreadView, TrackEditor } from './projects'
import { clearsHubState } from './taskStatus'
import { UpkeepDetail, UpkeepAction } from './upkeep'
import { UpkeepEditor } from './upkeepEditor'
import { memoryRef, sameRef } from './upkeepModel'
import Markdown from 'react-markdown'
import gfm from 'remark-gfm'
import {
  X,
  ArrowLeft,
  ArrowRight,
  ArrowUpRight,
  EyeOff,
  Copy,
  Plus,
  Star,
  Check,
  Pencil,
  Trash2,
  FolderOpen,
  History,
  Link2,
  Unlink,
  ChevronRight,
  Search,
  CornerDownLeft,
} from 'lucide-react'
import { waitLabel } from './waiting'
import {
  type Panel,
  type Task,
  lanes,
  type Session,
  type Doc,
  useDesk,
  stateNames,
  tasks,
  prio,
  inboxNames,
  refOf,
  follow,
  time,
  age,
  sessionPanel,
  sessionKey,
  request,
  copy,
  itemTitle,
  originalTitle,
  jobMode,
  jobStatus,
  matches,
} from './store'
import { Logo, DocRow, TaskRow, Progress, Empty, Filter, Section, State } from './common'

const headings = {
  capability: '能力详情',
  order: '原端工单',
  thread: '项目脉络',
  track: '跟进设置',
  checkpoint: '接续简报',
  reply: '拟回复',
  upkeep: '维护详情',
  upkeepEdit: '维护设置',
  handoff: '交接工单',
  discover: '接入助手',
  pause: '暂存与接续',
  locate: '定位原会话',
  job: '客户端任务',
  session: '会话详情',
  task: '任务详情',
  memory: '查看记忆',
  new: '新建任务',
  edit: '编辑任务',
  link: '关联任务',
  inbox: '处理建议',
  note: '写记忆',
  project: '新建项目',
  connect: '接入 Agent',
  search: '全局搜索',
}
export function PanelView({ p, canBack }: { p: Panel; canBack: boolean }) {
  const { close, back, busy } = useDesk()
  const drawer = [
    'session',
    'task',
    'memory',
    'inbox',
    'job',
    'upkeep',
    'checkpoint',
    'thread',
    'capability',
    'order',
  ].includes(p.type)
  const ref = useRef<HTMLDivElement>(null)
  const form = [
    'track',
    'reply',
    'new',
    'edit',
    'project',
    'note',
    'pause',
    'handoff',
    'discover',
    'upkeepEdit',
    'upkeep',
  ].includes(p.type)
  useEffect(() => {
    const prev = document.activeElement as HTMLElement
    if (!ref.current?.contains(prev)) ref.current?.focus()
    return () => prev?.focus?.()
  }, [])
  return (
    <div
      className={'shade ' + (drawer ? 'drawer' : 'modal')}
      onMouseDown={(e) => {
        if (!busy && e.target === e.currentTarget && !form) back()
      }}
      onKeyDown={(e) => {
        if (e.key === 'Tab') {
          const list = Array.from(
            ref.current!.querySelectorAll<HTMLElement>(
              'button:not([disabled]),input,select,textarea',
            ),
          )
          if (e.shiftKey && document.activeElement === list[0]) {
            list.at(-1)?.focus()
            e.preventDefault()
          }
          if (!e.shiftKey && document.activeElement === list.at(-1)) {
            list[0]?.focus()
            e.preventDefault()
          }
        }
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label={p.type === 'note' && p.decision ? '记下决定' : headings[p.type]}
        className={'sheet ' + p.type}
        ref={ref}
        tabIndex={-1}
      >
        {p.type !== 'search' && (
          <header>
            {canBack && (
              <button className="ico" disabled={busy} title="返回" onClick={back}>
                <ArrowLeft size={19} />
              </button>
            )}
            <h2>
              {p.type === 'note' && p.task
                ? p.decision
                  ? '记下决定'
                  : '记下产物'
                : p.type === 'note' && p.id
                  ? '编辑记忆'
                  : headings[p.type]}
            </h2>
            <span className="spacer" />
            <button className="ico" title="关闭" disabled={busy} onClick={close}>
              <X size={19} />
            </button>
          </header>
        )}
        <div className="sheetBody">
          {p.type === 'order' ? (
            <OrderReview id={p.id!} />
          ) : p.type === 'capability' ? (
            <CapabilityDetail id={p.id!} task={p.task} />
          ) : p.type === 'thread' ? (
            <ThreadView id={p.id!} />
          ) : p.type === 'track' ? (
            <TrackEditor p={p} />
          ) : p.type === 'upkeepEdit' ? (
            <UpkeepEditor p={p} />
          ) : p.type === 'upkeep' ? (
            <UpkeepDetail p={p} />
          ) : p.type === 'pause' ? (
            <PausePanel p={p} />
          ) : p.type === 'handoff' ? (
            <Handoff p={p} />
          ) : p.type === 'discover' ? (
            <Discover p={p} />
          ) : p.type === 'locate' ? (
            <Locate p={p} />
          ) : p.type === 'job' ? (
            <JobDetail p={p} />
          ) : p.type === 'session' ? (
            <SessionDetail p={p} />
          ) : p.type === 'task' ? (
            <TaskDetail p={p} />
          ) : p.type === 'checkpoint' ? (
            <Checkpoint id={p.id!} />
          ) : p.type === 'reply' ? (
            <ReplyDraft p={p} />
          ) : p.type === 'memory' ? (
            <Memory p={p} />
          ) : p.type === 'note' ? (
            <Note p={p} />
          ) : p.type === 'link' ? (
            <Link p={p} />
          ) : p.type === 'inbox' ? (
            <InboxDetail p={p} />
          ) : p.type === 'project' ? (
            <NewProject />
          ) : p.type === 'search' ? (
            <GlobalSearch />
          ) : p.type === 'connect' ? (
            <Connect initial={p.agent} removing={p.decision} />
          ) : (
            <EditTask p={p} />
          )}
        </div>
      </div>
    </div>
  )
}
function Actions({ children }: { children: ReactNode }) {
  const { busy, back } = useDesk()
  return (
    <footer>
      <button type="button" className="btn" disabled={busy} onClick={back}>
        取消
      </button>
      {children}
    </footer>
  )
}
function Code({ text }: { text: string }) {
  const { toast } = useDesk()
  return (
    <div className="codeLine">
      <code>{text}</code>
      <button title="复制" className="ico" onClick={() => copy(text, toast)}>
        <Copy size={15} />
      </button>
    </div>
  )
}
function Missing() {
  return <Empty title="当前来源中未找到这条记录" />
}
type JumpResult = { mode: string; message: string; term?: string; parent?: boolean }
// A panel can be revisited with Back. Only a fresh user click may start navigation.
const attempts = new WeakMap<Panel, Promise<JumpResult>>()
function Locate({ p }: { p: Panel }) {
  const { sessions, h, agentName, open } = useDesk()
  const s = sessions.find((s) => s.agent === p.agent && s.id === p.sid)
  const [result, set] = useState<JumpResult>()
  const ready = !!s
  useEffect(() => {
    if (!ready || !p.agent || !p.sid) return
    let active = true
    if (!attempts.has(p)) {
      const manual = h.server.demo
        ? '演示模式不会打开本机客户端。'
        : !clients.get(p.agent)?.locate
          ? '来源未提供桌面跳转，可复制会话 ID 在原客户端查找。'
          : ''
      attempts.set(
        p,
        manual
          ? Promise.resolve({ mode: 'manual', message: manual })
          : request<JumpResult>('navigate', { agent: p.agent, session: p.sid }).catch(
              (e: Error) => ({
                mode: 'manual',
                message: e.message,
              }),
            ),
      )
    }
    attempts.get(p)!.then((r) => {
      if (active) set(r)
    })
    return () => {
      active = false
    }
  }, [p, ready, h.server.demo])
  if (!s) return <Missing />
  const lookup = manualLookup(s, result)
  const command = !h.server.demo && resumeCommand(s)
  if (command)
    return (
      <>
        <div className="line">
          <Logo id={s.agent} />
          <strong>{agentName(s.agent)}</strong>
        </div>
        <h3>{originalTitle(s)}</h3>
        <p>在原项目目录打开终端，复制并运行下方命令，即可接续这段会话。Trellis 不会执行命令。</p>
        <Code text={command} />
        {s.workspace && (
          <>
            <h2>原项目目录</h2>
            <Code text={s.workspace} />
          </>
        )}
        <h2>会话编号</h2>
        <Code text={s.id} />
        <button className="btn" onClick={() => open(sessionPanel(s))}>
          会话详情
          <ArrowRight size={15} />
        </button>
      </>
    )
  return (
    <>
      <div className="line">
        <Logo id={s.agent} />
        <strong>{agentName(s.agent)}</strong>
        <State state={s.state} />
      </div>
      <h3>{originalTitle(s)}</h3>
      <p aria-live="polite">{result?.message || '正在请求客户端打开会话…'}</p>
      {lookup && (
        <div className="group">
          <p>{lookup.hint}</p>
          <Code text={lookup.term} />
          {s.workspace && <p className="pathHint">{s.workspace}</p>}
        </div>
      )}
      <div className="group">
        <button className="btn" onClick={() => open(sessionPanel(s))}>
          会话详情
          <ArrowRight size={15} />
        </button>
      </div>
    </>
  )
}
function OpenSession({ s, compact = false }: { s: Session; compact?: boolean }) {
  const { open } = useDesk()
  return (
    <button
      className={compact ? 'ico' : 'btn primary'}
      title="打开原会话"
      onClick={() => open({ ...sessionPanel(s), type: 'locate' })}
    >
      {!compact && '打开原会话'}
      <ArrowUpRight size={16} />
    </button>
  )
}
function JobDetail({ p }: { p: Panel }) {
  const { jobs, sessions, agentName, busy, save, jobSeen, open, toggleSeen } = useDesk()
  const j = jobs.find((j) => j.id === p.id && (!p.agent || p.agent === j.agent))
  if (!j) return <Missing />
  const issue = j.status === 'blocked' || j.last?.ok === false
  const rows = sessions.filter((s) => s.agent === j.agent && j.sessions.includes(s.id))
  const read = jobSeen(j)
  return (
    <>
      <div className="line">
        <Logo id={j.agent} />
        <strong>{agentName(j.agent)}</strong>
        <State
          state={issue ? 'failed' : j.status === 'done' ? 'done' : 'idle'}
          label={jobStatus(j)}
        />
      </div>
      <h3>{j.name}</h3>
      <div className="statusActions">
        <UpkeepAction link={{ kind: 'job', id: j.id, agent: j.agent }} />
        <button
          className="btn primary"
          onClick={() => open({ type: 'handoff', id: j.id, agent: j.agent })}
        >
          <Copy size={15} />
          生成交接工单
        </button>
      </div>
      <dl>
        <dt>任务类型</dt>
        <dd>{jobMode(j)}</dd>
        <dt>累计执行</dt>
        <dd>{j.count ?? 0} 次</dd>
        <dt>上次结果</dt>
        <dd>{j.last ? (j.last.ok ? '成功' : '失败') + ' · ' + time(j.last.at) : '暂未上报'}</dd>
        <dt>任务更新</dt>
        <dd>{time(j.updated_at)}</dd>
        {j.workspace && (
          <>
            <dt>工作区</dt>
            <dd>{j.workspace}</dd>
          </>
        )}
      </dl>
      {issue && (
        <button
          className="btn primary"
          disabled={busy}
          onClick={() =>
            save('seen', toggleSeen(j), read ? '已恢复到待处理' : '已看过，新记录仍会提醒你')
          }
        >
          <Check size={16} />
          {read ? '恢复到待处理' : '已看过，移出待处理'}
        </button>
      )}
      <div className="group">
        <Section title="执行会话" count={rows.length} />
        {rows.map((s) => (
          <SessionJump key={sessionKey(s)} s={s} />
        ))}
        {!rows.length && <p>来源没有提供可匹配的会话 ID。</p>}
      </div>
      <div className="group">
        <Section title="客户端任务 ID" />
        <Code text={j.id} />
        <p>只读同步。计划启用时仍可能未到执行时间。请在原客户端调整执行计划。</p>
      </div>
    </>
  )
}
function SessionDetail({ p }: { p: Panel }) {
  const { sessionJobs, go, toggleSeen, work } = useDesk()
  const { sessions, agentName, pinned, seen, save, open, docs, sessionTasks, explicit, busy } =
    useDesk()
  const s = sessions.find((s) => s.agent === p.agent && s.id === p.sid)
  if (!s) return <Missing />
  const ref = refOf(s),
    pin = pinned(s),
    read = seen(s)
  const memories = docs.filter((d) => d.source_id === s.agent && d.session === s.id)
  const list = sessionTasks(s)
  return (
    <>
      <div className="line">
        <Logo id={s.agent} size={30} />
        <strong>{agentName(s.agent)}</strong>
        <State state={s.state} />
        <span className="spacer" />
        <DispatchButton s={s} linked={list} />
        <button
          className={'btn ' + (pin ? 'marked' : '')}
          disabled={busy}
          onClick={() =>
            save('pin', follow(s, !pin), pin ? '已取消关注' : '已关注，收到结束记录后会提醒你')
          }
        >
          <Star size={15} fill={pin ? 'currentColor' : 'none'} />
          {pin ? '已关注' : '关注'}
        </button>
      </div>
      <h3>{itemTitle(s)}</h3>
      <WorkHistory session={s} />
      <SessionProjects session={s} />
      <div className="statusActions">
        <UpkeepAction link={{ kind: 'session', id: s.id, agent: s.agent }} />
        <OpenSession s={s} />
        <button
          className="btn"
          onClick={() => go('artifacts', '', { agent: s.agent, session: s.id })}
        >
          找产物
        </button>
      </div>
      <dl>
        {itemTitle(s) !== originalTitle(s) && (
          <>
            <dt>原会话名</dt>
            <dd>{originalTitle(s)}</dd>
          </>
        )}
        <dt>最后更新</dt>
        <dd>{time(s.updated_at)}</dd>
        {s.messages != null && (
          <>
            <dt>消息数</dt>
            <dd>{s.messages} 条</dd>
          </>
        )}
        {s.workspace && (
          <>
            <dt>工作区</dt>
            <dd>{s.workspace}</dd>
          </>
        )}
        <dt>最近记录</dt>
        <dd>{s.detail || stateNames[s.state]}</dd>
      </dl>
      {s.state === 'unknown' && (
        <p className="hint">来源未提供可确认的执行状态，保留最后更新时间。</p>
      )}
      {(s.state === 'waiting' ||
        s.state === 'failed' ||
        (pin && s.state === 'done') ||
        (s.agent === 'codex' && watchRun(s, work.latest.get(s.id)))) && (
        <button
          className="btn primary"
          disabled={busy}
          onClick={() =>
            save(
              'seen',
              toggleSeen(s),
              read ? '已恢复到待处理' : '已标记看过，新问题或新一轮执行仍会提醒',
            )
          }
        >
          <Check size={16} />
          {read ? '恢复到待处理' : '已看过，移出待处理'}
        </button>
      )}
      <div className="group">
        {sessionJobs(s).map((j) => (
          <button className="option" key={j.id} onClick={() => open({ type: 'job', id: j.id })}>
            <span className="grow ellipsis">客户端任务 · {j.name}</span>
            <ChevronRight size={16} />
          </button>
        ))}
        <Section title="关联任务" count={list.length}>
          <button className="textBtn" onClick={() => open({ ...p, type: 'link' })}>
            <Link2 size={14} />
            关联已有
          </button>
          <button className="textBtn" onClick={() => open({ ...p, type: 'new' })}>
            <Plus size={14} />
            新建
          </button>
        </Section>
        {list.map((t) => (
          <div key={t.id} className="linked">
            <TaskRow t={t} latest={s.topicTask === t.id} />
            <button className="dispatchBtn" onClick={() => open({ type: 'handoff', id: t.id })}>
              派单
            </button>
            {!explicit(s, t) && (
              <button
                className="ico"
                title="解除本地关联"
                onClick={() => save('unlink', { ...ref, task: t.id }, '已解除关联')}
              >
                <Unlink size={15} />
              </button>
            )}
          </div>
        ))}
        {!list.length && <p>尚未关联任务。关联后可以在这里查看进度和交接记录。</p>}
      </div>
      <div className="group">
        <Section title="会话记忆" count={memories.length}>
          <button className="textBtn" onClick={() => open({ ...p, type: 'note' })}>
            <Plus size={14} />
            写记忆
          </button>
        </Section>
        {memories.map((d) => (
          <DocRow d={d} key={d.id} compact />
        ))}
        {!memories.length && <p>可以在这里记录这次会话的决定、偏好或下一步。</p>}
      </div>
      <div className="group">
        <Section title="会话 ID" />
        <Code text={s.id} />
      </div>
    </>
  )
}
function Link({ p }: { p: Panel }) {
  const { sessions, recent, linked, taskMatch, save, back, busy } = useDesk()
  const [q, set] = useState('')
  const s = sessions.find((s) => s.agent === p.agent && s.id === p.sid)
  if (!s) return <Missing />
  const list = recent.filter((t) => !t.found && !linked(s, t) && taskMatch(t, q))
  return (
    <>
      <Filter placeholder="搜索已有任务" q={q} set={set} />
      <p>关联仅用于汇总进度，不会修改任务负责人或向 Agent 发送指令。</p>
      {list.slice(0, 60).map((t) => (
        <button
          disabled={busy}
          key={t.id}
          className="option"
          onClick={() => save('link', { ...refOf(s), task: t.id }, '任务已关联', back)}
        >
          <strong className="grow ellipsis">{t.title}</strong>
          <State
            state={t.blocked ? 'failed' : t.status}
            label={t.blocked ? '已阻塞' : tasks[t.status]}
          />
          <Plus size={15} />
        </button>
      ))}
      {!list.length && <Empty title="暂无可关联的任务" />}
    </>
  )
}
function SessionJump({ s }: { s: Session }) {
  const { agentName, open } = useDesk()
  return (
    <div className="linked">
      <button className="option" onClick={() => open(sessionPanel(s))}>
        <Logo id={s.agent} size={24} />
        <div className="grow">
          <strong className="ellipsis">{itemTitle(s)}</strong>
          <div className="sub">
            {agentName(s.agent)} · {age(s.updated_at)}
          </div>
        </div>
        <State state={s.state} />
        <ChevronRight size={16} />
      </button>
      <OpenSession compact s={s} />
    </div>
  )
}
function RecognizedDetail({ t }: { t: Task }) {
  const { data, agentName, taskSessions, open, mark, busy, back, scope } = useDesk()
  const origins = taskSessions(t).filter((s) => !scope || s.agent === scope)
  const s = origins.find((s) => s.agent === t.driver_agent && s.id === t.session_ref) || origins[0],
    x = t.continuation || t.found!
  const memory = t.continuation?.memory
  const review = t.continuation?.review
  if (!s && !memory && !review && !t.proof) return <Missing />
  return (
    <>
      <div className="line">
        <Logo id={x.agent} />
        <strong>{agentName(x.agent)}</strong>
        <State
          state={t.blocked ? 'failed' : t.status}
          label={t.blocked ? '已阻塞' : lanes[t.status]}
        />
        {t.localState && <small>本地标记</small>}
      </div>
      <h3>{t.title}</h3>
      {t.work &&
        guidance(t.work).map((line) => (
          <p className="waitInput" key={line}>
            {line}
          </p>
        ))}
      <TaskProject task={t} />
      <TaskCapabilities t={t} />
      <div className="group">
        <Section title="标记进度">
          {t.localState && (
            <button className="textBtn" disabled={busy} onClick={() => mark(t, '', back)}>
              恢复来源状态
            </button>
          )}
        </Section>
        <div className="statusActions classification">
          {Object.entries(tasks).map(([key, label]) => (
            <button
              disabled={busy || key === t.localState}
              className={'btn ' + (key === t.localState ? 'marked' : '')}
              key={key}
              onClick={() => mark(t, key, back)}
            >
              {label}
            </button>
          ))}
        </div>
        <p>手动标记仅在中枢生效，优先于客户端的后续更新。恢复来源状态后重新跟随同步。</p>
      </div>
      {t.conflict && (
        <div className="reviewConflict">
          <strong>这一步有相反的回报</strong>
          <p>先核对两个来源，再用上方状态确认。其他阶段保持原进度。</p>
          {t.conflict.map((e, i) => {
            if (scope && e.agent !== scope)
              return <p key={i}>另有其他客户端的依据，切换到全部范围可核对。</p>
            const origin = origins.find((s) => s.agent === e.agent && s.id === e.session)
            return (
              <div key={i}>
                <small>
                  {i ? '返工记录' : '完成记录'} · {agentName(e.agent)} · {time(e.at)}
                  {e.precision === 'session' ? '（会话时间）' : ''}
                </small>
                <p>{e.text}</p>
                {origin && (
                  <button className="textBtn" onClick={() => open(sessionPanel(origin))}>
                    查看来源会话
                  </button>
                )}
              </div>
            )
          })}
        </div>
      )}
      {t.continuation && !t.conflict && <p>{t.next_action}</p>}
      {origins.length > 1 && (
        <details>
          <summary>关联来源 · {origins.length} 个会话</summary>
          {origins.map((ref) => (
            <div key={JSON.stringify([ref.agent, ref.id])}>
              <button className="textBtn" onClick={() => open(sessionPanel(ref))}>
                {agentName(ref.agent)} · {ref.title}
              </button>
            </div>
          ))}
        </details>
      )}
      {t.found?.key.includes(':r') && <p>这是同名请求的新一轮，旧回执已单独保留。</p>}
      <div className="statusActions">
        {memory && (
          <button
            className="btn"
            onClick={() => open({ type: 'memory', id: memory.id, ref: memory })}
          >
            查看来源记忆
          </button>
        )}
        {s && <OpenSession s={s} />}
        <FollowTools t={t} />
        <WorkAction t={t} />
        <UpkeepAction link={{ kind: 'task', id: t.id, agent: x.agent }} />
        <button className="btn" onClick={() => open({ type: 'handoff', id: t.id })}>
          <Copy size={15} />
          生成交接工单
        </button>
        {s && (
          <button className="btn" onClick={() => open(sessionPanel(s))}>
            会话详情
          </button>
        )}
      </div>
      <dl>
        {s && (
          <>
            <dt>来源会话</dt>
            <dd>{originalTitle(s)}</dd>
          </>
        )}
        {review && (
          <>
            <dt>历史复盘</dt>
            <dd>
              {t.proof ? '自动更新于 ' + time(t.proof.at) : '最近依据 ' + review.day}
              {data.activity?.last && ' · 检查于 ' + time(data.activity.last)}
            </dd>
          </>
        )}
        {t.fileUpdate && (
          <>
            <dt>关联产物更新</dt>
            <dd>
              {t.fileUpdate.text} · {time(t.fileUpdate.at)}
            </dd>
          </>
        )}
        {t.proof && (
          <>
            <dt>适用范围</dt>
            <dd>
              {t.proof.kind === 'file'
                ? '仅核实指定文件已生成'
                : t.proof.role === 'user'
                  ? '用户反馈'
                  : t.proof.kind === 'checked'
                    ? '已勾选的步骤'
                    : '来源回报，仅对应这一步'}{' '}
              · {time(t.proof.at)}
              {t.proof.precision === 'session' ? '（会话更新时间）' : ''}
            </dd>
          </>
        )}
        <dt>识别依据</dt>
        <dd>
          {t.receipt || x.source} · {x.blocked ? '已阻塞' : lanes[x.status] || '无明确状态'}
        </dd>
        <dt>本地优先级</dt>
        <dd>{prio[t.priority]}</dd>
        {t.labels.length > 0 && (
          <>
            <dt>本地标签</dt>
            <dd>{t.labels.join('、')}</dd>
          </>
        )}
        <dt>最近更新</dt>
        <dd>{time(t.updated_at)}</dd>
        {s?.workspace && (
          <>
            <dt>工作区</dt>
            <dd>{s.workspace}</dd>
          </>
        )}
      </dl>
      <div className="group">
        <button className="textBtn" disabled={busy} onClick={() => mark(t, 'hidden', back)}>
          <EyeOff size={15} />
          隐藏此项
        </button>
      </div>
    </>
  )
}
function TaskDetail({ p }: { p: Panel }) {
  const { h, recent, taskSessions, agentName, open, save, busy, projectName, toast } = useDesk()
  const t = recent.find((t) => t.id === p.id)
  const [confirm, setConfirm] = useState(p.confirmStatus || '')
  if (!t) return <Missing />
  if (t.found) return <RecognizedDetail t={t} />
  const linked = taskSessions(t)
  const events = h.task_events.filter((e) => e.subject === t.id)
  const before = recent.filter((r) =>
    h.task_dependencies.some((d) => d.task_id === t.id && d.depends_on_task_id === r.id),
  )
  const action = (k: string) => {
    if ((k === 'release' || clearsHubState(t, k)) && confirm !== k) {
      setConfirm(k)
      return
    }
    save(
      k === 'release' ? 'release' : 'move',
      { id: t.id, status: k },
      k === 'release' ? '已释放执行者' : '已移至' + tasks[k],
      () => setConfirm(''),
    )
  }
  return (
    <>
      <div className="line">
        <State
          state={t.blocked ? 'failed' : t.status}
          label={t.blocked ? '已阻塞' : tasks[t.status]}
        />
        <span>{projectName(t.project_id)}</span>
        <span className="spacer" />
        {t.status !== 'done' && (
          <button
            className="btn"
            title="复制给已接入 Trellis MCP 的 Agent，不自动发送"
            onClick={() =>
              copy(
                '请通过 Trellis MCP 跟进任务 ' +
                  t.id +
                  '。先用 get_resume_packet 读取任务和依赖，确认可以接手后用 claim_task 认领。若已有其他执行者，请先告诉我。使用真实会话 ID 作为 session_ref，无法取得时留空。每个关键步骤后用 report_progress 上报进度、摘要和下一步，遇到阻塞请写明原因，完成后附验证结果并提交验收。',
                toast,
              )
            }
          >
            <Copy size={14} />
            复制接手指令
          </button>
        )}
        <button className="btn" onClick={() => open({ ...p, type: 'edit' })}>
          <Pencil size={14} />
          编辑
        </button>
      </div>
      <h3>{t.title}</h3>
      <TaskProject task={t} />
      <TaskCapabilities t={t} />
      <div className="statusActions">
        {Object.entries(tasks)
          .filter(([k]) => k !== t.status)
          .map(([k, v]) => (
            <button
              className={'btn ' + (k === 'done' ? 'primary' : '')}
              disabled={busy}
              key={k}
              onClick={() => action(k)}
            >
              {k === 'done' ? '确认完成' : '移至' + v}
            </button>
          ))}
        {t.driver_agent && t.status !== 'done' && (
          <button disabled={busy} className="btn" onClick={() => action('release')}>
            释放执行者
          </button>
        )}
      </div>
      {confirm && (
        <div className="confirm">
          <p>
            {confirm === 'release'
              ? '此操作会解除当前执行者与上报会话的绑定。'
              : confirm === 'todo'
                ? '移回待办会清空进度、执行者、上报会话和阻塞信息。'
                : '更改状态会清除阻塞和等待信息。'}
          </p>
          <button className="btn" onClick={() => setConfirm('')}>
            取消
          </button>{' '}
          <button disabled={busy} className="btn primary" onClick={() => action(confirm)}>
            确认{confirm === 'release' ? '释放' : '移至' + tasks[confirm]}
          </button>
        </div>
      )}
      <div className="statusActions">
        {linked.length === 1 && <OpenSession s={linked[0]} />}
        <FollowTools t={t} />
        <WorkAction t={t} />
        <UpkeepAction link={{ kind: 'task', id: t.id, agent: t.driver_agent || '' }} />
        <button className="btn" onClick={() => open({ type: 'handoff', id: t.id })}>
          <Copy size={15} />
          生成交接工单
        </button>
      </div>
      <Progress t={t} />
      {(t.blocked || t.waiting_on) && (
        <p className="warning">
          {[t.blocked_reason || (t.blocked && '执行受阻'), waitLabel(t)]
            .filter(Boolean)
            .join(' · ')}
        </p>
      )}
      <dl>
        <dt>负责人</dt>
        <dd>{agentName(t.driver_agent)}</dd>
        <dt>优先级</dt>
        <dd>{prio[t.priority]}</dd>
        {t.labels.length > 0 && (
          <>
            <dt>标签</dt>
            <dd>{t.labels.join('、')}</dd>
          </>
        )}
        {t.due && (
          <>
            <dt>截止日期</dt>
            <dd>{t.due}</dd>
          </>
        )}
        {t.summary && (
          <>
            <dt>工作摘要</dt>
            <dd>{t.summary}</dd>
          </>
        )}
        {t.next_action && (
          <>
            <dt>下一步</dt>
            <dd>{t.next_action}</dd>
          </>
        )}
        <dt>任务 ID</dt>
        <dd>
          <button className="textBtn" onClick={() => copy(t.id, toast)}>
            {t.id}
            <Copy size={13} />
          </button>
        </dd>
      </dl>
      {!!before.length && (
        <div className="group">
          <Section title="前置任务" />
          {before.map((r) => (
            <TaskRow key={r.id} t={r} />
          ))}
        </div>
      )}
      <div className="group">
        <Section title="关联会话" count={linked.length} />
        {linked.map((s) => (
          <SessionJump key={sessionKey(s)} s={s} />
        ))}
        {!linked.length && <p>打开会话详情，可将会话关联到此任务。</p>}
      </div>
      <div className="group">
        <Section title="进度记录" />
        {events.map((e, i) => (
          <div key={i} className="event">
            <div>{e.detail || e.kind}</div>
            <div className="sub">
              {e.actor === 'user' ? '我' : agentName(e.actor)} · {time(e.at)}
            </div>
          </div>
        ))}
        {!events.length && <p>暂无更新记录</p>}
      </div>
    </>
  )
}
function EditTask({ p }: { p: Panel }) {
  const { recent, h, sessions, scope, agentName, busy, save, back, open } = useDesk()
  const t = recent.find((t) => t.id === p.id)
  const [project, setProject] = useState(t?.project_id || h.projects[0]?.id || '')
  const [q, setQ] = useState('')
  const [selected, select] = useState(p.sid ? JSON.stringify([p.agent, p.sid]) : '')
  const chosen = sessions.find((s) => sessionKey(s) === selected)
  const items = sessions.filter(
    (s) =>
      (!scope || s.agent === scope) &&
      (itemTitle(s) + s.title + agentName(s.agent) + s.workspace)
        .toLowerCase()
        .includes(q.toLowerCase()),
  )
  if (p.type === 'edit' && !t) return <Missing />
  if (!t && !h.projects.length)
    return (
      <>
        <p>创建第一个项目前，暂时无法添加任务。</p>
        <button className="btn primary" onClick={() => open({ type: 'project' })}>
          新建项目
        </button>
      </>
    )
  return (
    <form
      onSubmit={(e) => {
        e.preventDefault()
        const form = Object.fromEntries(new FormData(e.currentTarget))
        save(
          t ? 'edit-task' : 'new-task',
          {
            ...form,
            id: t?.id,
            project_id: project || h.projects[0]?.id,
            link: chosen ? refOf(chosen) : null,
          },
          t ? '任务已保存' : '任务已创建',
          back,
        )
      }}
    >
      <label>
        任务标题
        <input
          autoFocus
          required
          name="title"
          defaultValue={t?.title || (chosen && itemTitle(chosen))}
          placeholder="需要完成什么？"
          maxLength={240}
        />
      </label>
      <div className="fields">
        {!t && (
          <label>
            所属项目
            <select
              value={project || h.projects[0]?.id}
              onChange={(e) => setProject(e.target.value)}
            >
              {h.projects.map((proj) => (
                <option key={proj.id} value={proj.id}>
                  {proj.name}
                </option>
              ))}
            </select>
          </label>
        )}
        <label>
          优先级
          <select name="priority" defaultValue={t?.priority || 'medium'}>
            {Object.entries(prio).map(([k, v]) => (
              <option value={k} key={k}>
                {v}
              </option>
            ))}
          </select>
        </label>
        {!t && (
          <label>
            状态
            <select name="status" defaultValue={chosen?.state === 'active' ? 'doing' : 'todo'}>
              {Object.entries(tasks).map(([k, v]) => (
                <option value={k} key={k}>
                  {v}
                </option>
              ))}
            </select>
          </label>
        )}
        {t && (
          <label>
            截止日期
            <input name="due" defaultValue={t.due || ''} placeholder="年-月-日" />
          </label>
        )}
      </div>
      <label>
        工作摘要
        <textarea
          name="summary"
          rows={3}
          defaultValue={t?.summary}
          placeholder="工作范围、交付物或当前进展"
        />
      </label>
      <label>
        下一步
        <input
          name="next_action"
          defaultValue={t?.next_action || ''}
          placeholder="下一步要做什么？"
        />
      </label>
      {!t && (
        <label>
          关联会话<span className="muted">可选，仅关联进度</span>
          {chosen ? (
            <div className="option chosen">
              <Logo id={chosen.agent} size={22} />
              <span className="grow ellipsis">{itemTitle(chosen)}</span>
              <button type="button" className="ico" title="取消关联" onClick={() => select('')}>
                <X size={16} />
              </button>
            </div>
          ) : (
            <>
              <input
                placeholder="输入会话名或 Agent 名查找"
                value={q}
                onChange={(e) => setQ(e.target.value)}
              />
              {q && (
                <div className="choices">
                  {items.slice(0, 12).map((s) => (
                    <button
                      key={sessionKey(s)}
                      type="button"
                      className="option"
                      onClick={() => {
                        select(sessionKey(s))
                        setQ('')
                      }}
                    >
                      <Logo id={s.agent} size={18} />
                      <span className="ellipsis">{itemTitle(s)}</span>
                    </button>
                  ))}
                  {!items.length && <p>没有匹配项</p>}
                </div>
              )}
            </>
          )}
        </label>
      )}
      <Actions>
        <button className="btn primary" disabled={busy}>
          {t ? '保存修改' : '创建任务'}
        </button>
      </Actions>
    </form>
  )
}
function NewProject() {
  const { save, busy, back } = useDesk()
  return (
    <form
      onSubmit={(e) => {
        e.preventDefault()
        save('new-project', Object.fromEntries(new FormData(e.currentTarget)), '项目已创建', back)
      }}
    >
      <label>
        项目名称
        <input name="name" required autoFocus maxLength={80} />
      </label>
      <label>
        项目说明
        <textarea name="description" rows={3} />
      </label>
      <Actions>
        <button className="btn primary" disabled={busy}>
          创建项目
        </button>
      </Actions>
    </form>
  )
}
function Note({ p }: { p: Panel }) {
  const { agents, docs, sessions, recent, save, busy, back } = useDesk()
  const task = p.task && recent.find((t) => t.id === p.task)
  const d = docs.find((d) => d.id === p.id)
  const [id, setId] = useState(d?.source_id || p.agent || agents[0]?.id)
  const sid = d?.session || p.sid
  const s = sessions.find((s) => s.agent === id && s.id === sid)
  if (p.id && !d) return <Missing />
  return (
    <form
      onSubmit={(e) => {
        e.preventDefault()
        const form = new FormData(e.currentTarget)
        const step = String(form.get('promise') || '').trim()
        if (step) form.set('content', String(form.get('content')).trimEnd() + '\n\n下一步：' + step)
        form.delete('promise')
        save(
          'note',
          {
            ...Object.fromEntries(form),
            id: d?.id,
            agent: id,
            session: sid,
            task: p.task,
          },
          '记忆已保存在本机',
          back,
        )
      }}
    >
      <label>
        所属 Agent
        <select
          disabled={!!sid || !!d || !!p.task}
          value={id}
          onChange={(e) => setId(e.target.value)}
        >
          {id && !agents.some((a) => a.id === id) && <option value={id}>{id}</option>}
          {agents.map((a) => (
            <option key={a.id} value={a.id}>
              {a.name}
            </option>
          ))}
        </select>
      </label>
      {sid && <div className="hint ellipsis">关联会话 · {s ? itemTitle(s) : sid}</div>}
      <label>
        标题
        <input
          required
          autoFocus={!p.task}
          name="title"
          maxLength={160}
          defaultValue={
            d?.title ||
            (task ? ((p.decision ? '决定 · ' : '产物 · ') + task.title).slice(0, 160) : '')
          }
          placeholder="例如，周报中的数据口径"
        />
      </label>
      <label>
        {p.decision ? '决定和依据' : p.task ? '文件路径与说明' : '内容'}
        <textarea
          required
          autoFocus={!!p.task}
          rows={8}
          name="content"
          maxLength={p.decision ? 49700 : 50000}
          defaultValue={d?.content}
          placeholder={
            p.task && !p.decision
              ? '粘贴本机文件完整路径，每行一条。可以另起一行注明版本或用途。'
              : '写下可以复用的决定、偏好或上下文'
          }
        />
      </label>
      {p.task && p.decision && (
        <label>
          下一步（可选，自动加入项目跟进）
          <input
            name="promise"
            minLength={3}
            maxLength={240}
            placeholder="例如，核对报价后提交最终清单"
          />
        </label>
      )}
      <p>仅保存在 Trellis 本机记忆库，不写回 Agent 文件。</p>
      <Actions>
        <button className="btn primary" disabled={busy}>
          保存记忆
        </button>
      </Actions>
    </form>
  )
}
function Memory({ p }: { p: Panel }) {
  const { docs: memories,data, recent, agentName, sessions, toast, save, open, busy, back } = useDesk()
  const docs = [...(data.rule_docs??[]),...memories]
  const [history, setHistory] = useState<Doc[]>([]),
    [v, setV] = useState(0),
    [del, setDel] = useState(false)
  const [loading, setLoading] = useState(false)
  const cur = docs.find((d) => (p.ref ? sameRef(memoryRef(d), p.ref) : d.id === p.id))
  if (!cur) return <Missing />
  const d = history[v] || cur
  const s = sessions.find((s) => s.agent === d.source_id && s.id === d.session)
  return (
    <>
      <div className="line">
        <Logo id={d.source_id} size={27} />
        {agentName(d.source_id)}
        <span className="spacer" />
        <button className="btn" onClick={() => copy(d.content, toast)}>
          <Copy size={14} />
          复制正文
        </button>
        {d.kind === 'note' ? (
          <>
            <button className="btn" onClick={() => open({ type: 'note', id: d.id })}>
              <Pencil size={14} />
              编辑
            </button>
            <button className="ico dangerText" title="删除手写记忆" onClick={() => setDel(true)}>
              <Trash2 size={16} />
            </button>
          </>
        ) : (
          !d.kind && (
            <button
              className="btn"
              disabled={loading}
              onClick={async () => {
                if (history.length) {
                  setHistory([])
                  setV(0)
                  return
                }
                try {
                  setLoading(true)
                  setHistory(await request<Doc[]>('history', { id: d.id }))
                } catch (e) {
                  toast((e as Error).message)
                } finally {
                  setLoading(false)
                }
              }}
            >
              <History size={15} />
              {history.length ? '收起历史' : '版本历史'}
            </button>
          )
        )}
      </div>
      {del && (
        <div className="confirm">
          <p>删除这条手写记忆后无法恢复。</p>
          <button className="btn" onClick={() => setDel(false)}>
            取消
          </button>{' '}
          <button
            className="btn red"
            disabled={busy}
            onClick={() =>
              save(
                'remove-note',
                { id: d.id, agent: d.source_id, session: d.session },
                '记忆已删除',
                back,
              )
            }
          >
            确认删除
          </button>
        </div>
      )}
      <h3>{d.title || d.rel_path}</h3>
      {d.layer !== '全局指令' && <UpkeepAction link={memoryRef(d)} />}
      <p>
        {d.kind === 'note'
          ? '手写记忆'
          : d.kind === 'feed'
            ? '外部记忆'
            : d.snapshot_label || '只读快照'}{' '}
        · {time(d.captured_at)}
      </p>
      {d.rel_path && (
        <p>
          {d.workspace} / {d.rel_path}
        </p>
      )}
      {!!history.length && (
        <select aria-label="历史版本" value={v} onChange={(e) => setV(+e.target.value)}>
          {history.map((r, i) => (
            <option value={i} key={r.id}>
              {r.snapshot_label} · {time(r.captured_at)}
            </option>
          ))}
        </select>
      )}
      {s && <SessionJump s={s} />}
      {recent
        .filter((t) => cur.task === t.id || cur.task_ids?.includes(t.id))
        .map((t) => (
          <button
            key={t.id}
            className="textBtn"
            onClick={() => open({ type: 'checkpoint', id: t.id })}
          >
            相关任务 · {t.title}
            <ArrowRight size={14} />
          </button>
        ))}
      {!!d.flags?.length && <div className="box wmBlock">
        <strong>待核对 · 只读提示</strong>
        {d.flags.map(({line,reason},i)=><div key={i}><b>第 {line} 行 · {reason}</b><p style={{overflowWrap:'anywhere'}}>{d.content.split('\n')[line-1]}</p></div>)}
      </div>}
      <div className="bodyText prose">
        <Markdown
          remarkPlugins={[gfm]}
          skipHtml
          components={{
            a: ({ children }) => <span>{children}</span>,
            img: ({ alt }) => <span>{alt}</span>,
          }}
        >
          {d.content}
        </Markdown>
      </div>
    </>
  )
}
function memorySuggestion(detail?: string) {
  if (!detail) return
  try {
    const info = JSON.parse(detail)
    if (!info || typeof info.agent !== 'string' || !('decisions' in info)) return
    const list = (values: unknown) =>
      Array.isArray(values) ? values.filter((v): v is string => typeof v === 'string') : []
    return {
      ids: list(info.additional_task_ids),
      lines: [
        ...list(info.decisions).map((v) => '决定 · ' + v),
        ...list(info.open_questions).map((v) => '待确认 · ' + v),
        ...list(info.suggested_tasks).map((v) => '建议 · ' + v),
      ],
    }
  } catch {
    return
  }
}
function InboxDetail({ p }: { p: Panel }) {
  const { h, agentName, busy, save, back, open } = useDesk()
  const m = h.inbox.find((m) => m.id === p.id)
  if (!m) return <Missing />
  const suggestion = m.kind === 'memory' ? memorySuggestion(m.detail) : undefined
  const related = new Set([m.task_id, ...(suggestion?.ids || [])])
  return (
    <>
      <div className="line">
        <Logo id={m.agent_id} />
        {agentName(m.agent_id)} · {inboxNames[m.kind]}
      </div>
      <h3>{m.title}</h3>
      <p>{m.summary}</p>
      {suggestion
        ? suggestion.lines.map((line, i) => <p key={i}>{line}</p>)
        : m.detail && <div className="bodyText">{m.detail}</div>}
      {m.evidence.length > 0 && <p>依据 · {m.evidence.join('、')}</p>}
      {h.tasks
        .filter((t) => related.has(t.id))
        .map((t) => (
          <button key={t.id} className="textBtn" onClick={() => open({ type: 'task', id: t.id })}>
            查看相关任务 · {t.title}
            <ArrowRight size={14} />
          </button>
        ))}
      <footer>
        {[false, true].map((accepted) => (
          <button
            className={'btn ' + (accepted ? 'primary' : '')}
            disabled={busy}
            key={String(accepted)}
            onClick={() =>
              save(
                'resolve',
                { id: m.id, accepted, project_id: h.projects[0]?.id },
                accepted ? '已采纳' : '已忽略',
                back,
              )
            }
          >
            {!accepted
              ? '忽略'
              : m.kind === 'memory'
                ? '采纳到记忆库'
                : m.kind === 'proposal'
                  ? '采纳为任务'
                  : '确认收到'}
          </button>
        ))}
      </footer>
    </>
  )
}
function Connect({ initial, removing }: { initial?: string; removing?: boolean }) {
  const { h, data, toast, open, sync, sessions, scope, go } = useDesk()
  const registered = h.agents.filter((a) => customMcp(a.id))
  const [id, setId] = useState(initial || 'codex')
  const [copying, setCopying] = useState(false)
  const [name, setName] = useState('')
  const [error, setError] = useState('')
  const custom = registered.find((a) => a.id === id)
  const client: NonNullable<ReturnType<typeof clients.get>> = clients.get(id) || {
    summary: '',
    location: '',
    logo: '',
    name: custom?.name || id,
    setup: '选择 Streamable HTTP，将配置中的 URL 和 Authorization 请求头填入本机客户端。',
  }
  const register = async () => {
    if (!name.trim() || copying) return
    setCopying(true)
    setError('')
    try {
      const created = await request<{ id: string }>('agent-register', {
        name: name.trim(),
      })
      setConfirmSetup(undefined)
      setName('')
      setId(created.id)
      await sync()
      toast('已注册，请复制该 Agent 的私密 MCP 配置')
    } catch (e) {
      setError((e as Error).message || '注册失败，请检查 Hub 版本')
    } finally {
      setCopying(false)
    }
  }
  const hasSetup = !!client.setup && !h.server.demo && h.agents.some((a) => a.id === id)
  const [confirmSetup, setConfirmSetup] = useState<
    'rotate' | 'revoke' | 'remove_registration' | undefined
  >(removing ? 'remove_registration' : undefined)
  const copySetup = async (action: 'issue' | 'rotate' | 'revoke' | 'remove_registration') => {
    if (!hasSetup || copying || (action === 'remove_registration' && !custom)) return
    setError('')
    setCopying(true)
    let issued = false
    try {
      const cfg = await request<{
        snippet?: string
        requires_rotation?: boolean
        revoked?: boolean
        removed?: boolean
      }>('agent-setup', { id, action })
      if (cfg.requires_rotation) {
        setConfirmSetup('rotate')
        return
      }
      setConfirmSetup(undefined)
      if (cfg.removed) {
        setId('codex')
        await sync()
        if (scope === id) go('settings')
        toast('已删除自定义 Agent，可重新使用该名称')
        return
      }
      if (cfg.revoked) {
        await sync()
        toast('已撤销 ' + client.name + ' 的接入和待交接授权')
        return
      }
      if (!cfg.snippet) throw Error()
      issued = true
      await navigator.clipboard.writeText(cfg.snippet)
      toast('已复制 ' + client.name + ' 的私密配置，请勿分享')
    } catch (err) {
      setConfirmSetup(undefined)
      setError(
        issued
          ? '新凭据已生效，剪贴板写入失败。请检查权限后重新生成。'
          : (err as Error).message || '请在桌面应用内检查 Hub 版本和接入状态',
      )
    } finally {
      setCopying(false)
    }
  }
  const cmd =
    'python scripts/trellis_feed.py ' +
    (h.server.demo ? '--demo ' : '') +
    '--agent writer --name "写作助手" --session s-1 --title "整理产品周报" --state waiting --detail "请确认是否附上原始数据"'
  const select = (value: string) => {
    setId(value)
    setError('')
    setConfirmSetup(undefined)
  }
  const total = sessions.filter((s) => s.agent === id).length
  const problem = data.errors.find((e) => e.id === id)
  const last = h.agents.find((a) => a.id === id)?.last_seen
  return (
    <div className="connectGrid">
      <nav aria-label="选择客户端">
        <div className="connectLabel">本机客户端</div>
        <div className="connectClients">
          {[...clients, ...registered.map((a) => [a.id, a] as const)].map(([key, entry]) => (
            <button
              key={key}
              disabled={copying}
              aria-pressed={id === key}
              onClick={() => select(key)}
            >
              <Logo id={key} size={22} />
              <span className="ellipsis">{entry.name}</span>
              {key === id && <Check size={15} />}
            </button>
          ))}
        </div>
        <button className="textBtn" onClick={() => open({ type: 'discover' })}>
          <Search size={14} />
          识别其他本机来源
        </button>
      </nav>
      <div className="connectMain">
        <div className="connectHead">
          <Logo id={id} size={40} />
          <div className="grow">
            <strong>{client.name}</strong>
            <p>{custom ? '自定义 MCP 客户端' : client.summary}</p>
          </div>
          <span className={problem ? 'warn' : (custom ? last : total) ? 'ok' : ''}>
            {problem
              ? '读取异常'
              : custom
                ? last
                  ? '曾连接'
                  : '等待连接'
                : total
                  ? total + ' 个会话'
                  : '暂无会话'}
          </span>
        </div>
        {problem && <p className="dangerText">{problem.error}</p>}
        {error && (
          <p role="alert" className="dangerText">
            {error}
          </p>
        )}
        {!customMcp(id) && (
          <div className="clientSetup">
            <strong>本地自动识别</strong>
            <p>开始一次会话后回到 Trellis 同步。只读本机记录，无需配置模型。</p>
            <code>{client.location}</code>
            {client.alternateLocation && <code>{client.alternateLocation}</code>}
            {client.scanHint && <p>{client.scanHint}</p>}
            {client.locate?.guide && <p>{client.locate.guide}</p>}
            {client.resume && <p>在会话详情点「打开原会话」可复制恢复命令。</p>}
          </div>
        )}
        {client.setup ? (
          <div className="clientSetup connectMcp">
            <strong>接入 MCP {custom ? '' : '· 可选'}</strong>
            <p>{client.setup}</p>
            {last && <small>上次连接 · {time(last)}</small>}
            {custom && <code>{id}</code>}
            {hasSetup ? (
              <>
                <p>凭据仅显示一次，请勿分享。接入后可读本客户端记忆，任务权限在派单时单独授予。</p>
                {confirmSetup ? (
                  <div className="connectConfirm">
                    <p role="alert">
                      {confirmSetup === 'rotate'
                        ? '重新生成会立即停用旧凭据，请同步更新客户端配置。'
                        : confirmSetup === 'revoke'
                          ? '撤销后将停用凭据和待交接授权，保留注册与历史。'
                          : '确定删除「' +
                            client.name +
                            '」的注册？凭据和未认领授权将失效，原客户端文件不受影响。已有工作记录的身份会保留。'}
                    </p>
                    <div className="line">
                      <button
                        className="btn primary"
                        disabled={copying}
                        onClick={() => copySetup(confirmSetup)}
                      >
                        {confirmSetup === 'rotate'
                          ? '重新生成并复制'
                          : confirmSetup === 'revoke'
                            ? '确认撤销接入'
                            : '确认删除'}
                      </button>
                      <button
                        className="btn"
                        disabled={copying}
                        onClick={() => setConfirmSetup(undefined)}
                      >
                        取消
                      </button>
                    </div>
                  </div>
                ) : (
                  <div className="line">
                    <button
                      className="btn primary"
                      disabled={copying}
                      onClick={() => copySetup('issue')}
                    >
                      <Copy size={15} />
                      复制私密 MCP 配置
                    </button>
                    <button
                      className="btn"
                      disabled={copying}
                      onClick={() => setConfirmSetup('revoke')}
                    >
                      撤销接入
                    </button>
                    {custom && (
                      <button
                        className="textBtn dangerText"
                        disabled={copying}
                        onClick={() => setConfirmSetup('remove_registration')}
                      >
                        <Trash2 size={14} />
                        删除注册
                      </button>
                    )}
                  </div>
                )}
              </>
            ) : (
              <p>{h.server.demo ? '演示模式不读取真实配置。' : '重启新版 Hub 后可复制配置。'}</p>
            )}
            <details>
              <summary>长任务如何保持在线</summary>
              <p>
                每 5 分钟调用 report_session，传入同一 session_ref 和 active 状态。15
                分钟无新信号后保活失效。
              </p>
            </details>
          </div>
        ) : (
          <p className="hint">支持只读接入。移交时可通过派单生成通用文本。</p>
        )}
        {!h.server.demo && (
          <form
            className="connectNew"
            onSubmit={(e) => {
              e.preventDefault()
              void register()
            }}
          >
            <strong>添加自定义 Agent</strong>
            <p>适用于支持 Streamable HTTP 和自定义请求头的客户端。</p>
            <div className="line">
              <input
                aria-label="新 Agent 名称"
                placeholder="输入新 Agent 名称"
                value={name}
                maxLength={48}
                disabled={copying}
                onChange={(e) => {
                  setName(e.target.value)
                  setError('')
                }}
              />
              <button className="btn" disabled={copying || !name.trim()}>
                <Plus size={15} />
                注册 Agent
              </button>
            </div>
          </form>
        )}
        <details className="connectMore">
          <summary>高级接入 · 本地 JSON 与回调</summary>
          <p>每 15 秒读取一次。示例见 docs/SESSION_FEED.md。不要传入凭据或完整对话。</p>
          <Code text={data.directory} />
          <button
            className="btn"
            onClick={() => request('open-feeds').catch((e) => toast(e.message))}
          >
            <FolderOpen size={15} />
            打开目录
          </button>
          <p>在项目根目录运行示例，保持 Agent 和会话 ID 一致。</p>
          <Code text={cmd} />
          <p>
            支持 active、waiting、failed、done、idle、unknown。也可用 --memory-id、--memory-title 和
            --memory 提交会话记忆。
          </p>
        </details>
      </div>
    </div>
  )
}
function GlobalSearch() {
  const {
    close,
    open,
    sessions,
    recent,
    docs,
    sessionMatch,
    taskMatch,
    docMatch,
    agentName,
    jobs,
    upkeep,
  } = useDesk()
  const [q, setQ] = useState(''),
    [current, setCurrent] = useState(0)
  const rows = [
    ...upkeep
      .filter((u) => q.trim() && u.state !== 'ignored' && matches(q, u.title, u.owner, u.note))
      .slice(0, 5)
      .map((u) => ({
        p: { type: 'upkeep', id: u.id } as Panel,
        title: u.title,
        agent: u.agent,
        label: '长期维护',
      })),
    ...sessions
      .filter((s) => sessionMatch(s, q))
      .slice(0, 6)
      .map((s) => ({ p: sessionPanel(s), title: itemTitle(s), agent: s.agent, label: '会话' })),
    ...recent
      .filter((t) => taskMatch(t, q))
      .slice(0, 6)
      .map((t) => ({
        p: { type: 'task', id: t.id } as Panel,
        title: t.title,
        agent: t.driver_agent,
        label: '任务',
      })),
    ...jobs
      .filter((j) => matches(q, j.name, j.workspace, j.id))
      .slice(0, 6)
      .map((j) => ({
        p: { type: 'job', id: j.id } as Panel,
        title: j.name,
        agent: j.agent,
        label: '客户端任务',
      })),
    ...docs
      .filter((d) => docMatch(d, q))
      .slice(0, 6)
      .map((d) => ({
        p: { type: 'memory', id: d.id } as Panel,
        title: d.title,
        agent: d.source_id,
        label: '记忆',
      })),
  ]
  return (
    <>
      <div className="global">
        <Search size={20} />
        <input
          autoFocus
          placeholder="搜索全部会话、任务、记忆正文…"
          value={q}
          onChange={(e) => {
            setQ(e.target.value)
            setCurrent(0)
          }}
          onKeyDown={(e) => {
            if (e.nativeEvent.isComposing || !rows.length) return
            if (e.key === 'Enter' && rows[current]) open(rows[current].p)
            if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
              e.preventDefault()
              const n = (current + (e.key === 'ArrowDown' ? 1 : -1) + rows.length) % rows.length
              setCurrent(n)
              document.getElementById('result' + n)?.scrollIntoView({ block: 'nearest' })
            }
          }}
        />
        <button className="ico" onClick={close} title="关闭搜索">
          <X size={17} />
        </button>
      </div>
      <div className="results">
        {rows.map((r, i) => (
          <button
            id={'result' + i}
            key={i}
            className={'option ' + (current === i ? 'focused' : '')}
            onClick={() => open(r.p)}
          >
            <Logo id={r.agent} size={23} />
            <span className="grow ellipsis">{r.title}</span>
            <small>
              {agentName(r.agent)} · {r.label}
            </small>
            {current === i && <CornerDownLeft size={14} />}
          </button>
        ))}
        {!rows.length && <Empty title="没有找到相关内容" />}
      </div>
    </>
  )
}
