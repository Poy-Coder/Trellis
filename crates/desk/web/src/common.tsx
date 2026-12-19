import { PagedList } from './pagedList'
import { useState, type ReactNode } from 'react'
import { logoFor } from './clients'
import { TaskStatus } from './taskStatus'
import {
  Bot,
  Send,
  Star,
  Search,
  ChevronRight,
  ArrowUpRight,
  ArrowRight,
  FileText,
  NotebookPen,
  Link2,
  MessagesSquare,
  Inbox,
  AlertCircle,
  ClipboardCheck,
  Clock3,
  FilePlus2,
  CheckCheck,
  X,
} from 'lucide-react'
import {
  type Alert,
  type Session,
  type Doc,
  type Task,
  useDesk,
  age,
  folder,
  time,
  follow,
  sessionPanel,
  sessionKey,
  stateNames,
  pages,
  lanes,
  single,
  itemTitle,
  originalTitle,
} from './store'

export function Logo({ id, size = 28 }: { id?: string; size?: number }) {
  const desk = useDesk()
  const src = logoFor(id, id && desk?.agentName(id))
  const [failed, setFailed] = useState<string>()
  if (src && failed !== src)
    return (
      <img
        className="logo"
        alt=""
        src={src}
        width={size}
        height={size}
        draggable={false}
        onError={() => setFailed(src)}
      />
    )
  return (
    <span className="logo generic" style={{ width: size, height: size }}>
      <Bot size={size * 0.65} />
    </span>
  )
}
export function Empty({
  title,
  children,
  success = false,
}: {
  title: string
  children?: ReactNode
  success?: boolean
}) {
  return (
    <div className={'empty ' + (success ? 'success' : '')}>
      <span className="emptyIcon">{success ? <CheckCheck /> : <Inbox />}</span>
      <strong>{title}</strong>
      {children}
    </div>
  )
}
export function Title({
  title,
  children,
  sub,
}: {
  title?: ReactNode
  children?: ReactNode
  sub?: ReactNode
}) {
  const { page } = useDesk()
  return (
    <div className="heading">
      <div>
        <h1>{title ?? pages[page]}</h1>
        {sub && <div className="headingSub">{sub}</div>}
      </div>
      <div className="tools">{children}</div>
    </div>
  )
}
export function Section({
  title,
  count,
  action,
  children,
}: {
  title: string
  count?: number
  action?: () => void
  children?: ReactNode
}) {
  return (
    <div className="section">
      <h2>
        {title}
        {count !== undefined && <small>{count}</small>}
      </h2>
      {children}
      {action && (
        <button className="ico" title={'查看全部' + title} onClick={action}>
          <ArrowRight size={17} />
        </button>
      )}
    </div>
  )
}
export function Filter({
  q,
  set,
  placeholder,
}: {
  q: string
  set: (v: string) => void
  placeholder: string
}) {
  return (
    <label className="filter">
      <Search size={16} />
      <input
        type="text"
        value={q}
        onChange={(e) => set(e.target.value)}
        placeholder={placeholder}
      />
      {q && (
        <button className="ico" title="清空" onClick={() => set('')}>
          <X size={14} />
        </button>
      )}
    </label>
  )
}
const tabsByAgent = { sessions: '会话', tasks: '任务', memory: '记忆', upkeep: '长期维护' }
export function AgentNav() {
  const { scope, go, page } = useDesk()
  if (!scope) return null
  return (
    <div className="agentNav">
      {(Object.keys(tabsByAgent) as (keyof typeof tabsByAgent)[]).map((k) => (
        <button
          key={k}
          aria-current={page === k ? 'page' : undefined}
          className={page === k ? 'active' : ''}
          onClick={() => go(k, scope)}
        >
          {tabsByAgent[k]}
        </button>
      ))}
    </div>
  )
}
export function AgentOptions({
  all = '全部 Agent',
  missing,
}: {
  all?: string | null
  missing?: string
}) {
  const { agents } = useDesk()
  return (
    <>
      {all != null && <option value="">{all}</option>}
      {missing && !agents.some((a) => a.id === missing) && (
        <option value={missing}>{missing} · 来源暂不可用</option>
      )}
      {agents.map(({ id, name }) => (
        <option key={id} value={id}>
          {name}
        </option>
      ))}
    </>
  )
}
export function AgentSelect() {
  const { page, go, scope } = useDesk()
  return (
    <select aria-label="选择 Agent" value={scope} onChange={(e) => go(page, e.target.value)}>
      <AgentOptions />
    </select>
  )
}
export function State({ state, label }: { state: string; label?: string }) {
  return (
    <span className={'state ' + state}>
      <i />
      {label || stateNames[state] || lanes[state] || state}
    </span>
  )
}
export function DispatchButton({ s, linked }: { s: Session; linked: Task[] }) {
  const { open } = useDesk()
  return (
    <button
      className="dispatchBtn"
      title="派单或移交任务"
      onClick={() =>
        open(
          linked.length === 1
            ? { type: 'handoff', id: linked[0].id }
            : { type: 'handoff', agent: s.agent, sid: s.id },
        )
      }
    >
      <Send size={14} />
      派单
    </button>
  )
}
export function SessionRow({ s }: { s: Session }) {
  const { open, pinned, save, agentName, sessionTasks } = useDesk()
  const pin = pinned(s),
    linked = sessionTasks(s)
  const confirmed = linked.filter((x) => x.status !== 'unsure')
  const t =
    linked.find((t) => t.id === s.topicTask) ||
    confirmed.find((t) => t.blocked) ||
    confirmed.find((t) => t.status !== 'done') ||
    confirmed[0] ||
    linked[0]
  const showTask = t && s.state === 'unknown' && t.status !== 'unsure'
  const status = t ? (t.blocked ? '已阻塞' : lanes[t.status]) : ''
  const subject = itemTitle(s)
  const original = originalTitle(s)
  const sub =
    s.topicTask && t
      ? [
          linked.length > 1 ? linked.length + ' 项任务' : '',
          showTask ? '' : status,
          subject !== original ? '原会话 · ' + original : folder(s.workspace) || s.detail,
        ]
          .filter(Boolean)
          .join(' · ')
      : t?.found
        ? confirmed.length > 1
          ? '会话任务 ' +
            confirmed.filter((x) => x.status === 'done').length +
            '/' +
            confirmed.length +
            ' 已完成 · ' +
            t.title
          : [t.found.source, !showTask && status, t.title !== subject && t.title]
              .filter(Boolean)
              .join(' · ')
        : t
          ? [
              (showTask ? '' : status + ' ') + t.progress + '%',
              t.blocked_reason || t.next_action || t.summary || t.title,
            ]
              .filter(Boolean)
              .join(' · ')
          : s.state === 'waiting' ||
              s.state === 'failed' ||
              s.detail?.includes('已完成 ') ||
              s.detail?.includes('待办') ||
              !['codex', 'dsh', 'myagents'].includes(s.agent)
            ? s.detail
            : folder(s.workspace) || s.detail
  return (
    <div className="sessionRow">
      <button className="sMain" onClick={() => open(sessionPanel(s))}>
        <Logo size={32} id={s.agent} />
        <div className="grow">
          <div className="rowTitle">
            <strong className="ellipsis" title={subject}>
              {subject}
            </strong>
            {linked.length > 0 && <Link2 size={14} className="linkColor" />}
          </div>
          <div className="sub ellipsis" title={sub}>
            {agentName(s.agent)}
            {sub && (
              <>
                <b>·</b>
                {sub}
              </>
            )}
          </div>
        </div>
        {showTask ? (
          <span title="来自关联任务的进度，会话未提供独立状态">
            <State state={t.blocked ? 'failed' : t.status} label={status} />
          </span>
        ) : (
          <State state={s.state} />
        )}
        <time title={time(s.updated_at)}>{age(s.updated_at)}</time>
      </button>
      {!!linked.length && <DispatchButton s={s} linked={linked} />}
      <button
        className={'ico pin ' + (pin ? 'marked' : '')}
        onClick={() =>
          save('pin', follow(s, !pin), pin ? '已取消关注' : '已关注，收到结束记录后会提醒你')
        }
        title={pin ? '取消关注' : '关注会话'}
      >
        <Star size={16} fill={pin ? 'currentColor' : 'none'} />
      </button>
    </div>
  )
}
export function Sessions({ items, max = 40 }: { items: Session[]; max?: number }) {
  return (
    <PagedList items={items} step={max} unit="个" label="会话">
      {(s) => <SessionRow key={sessionKey(s)} s={s} />}
    </PagedList>
  )
}
export function Progress({ t }: { t: Task }) {
  if (t.found) return <small>{t.localState ? '本地标记' : t.found.source}</small>
  return (
    <div className={'progress ' + (t.blocked ? 'blocked' : t.status)}>
      <div>
        <i style={{ width: t.progress + '%' }} />
      </div>
      <span>{t.progress}%</span>
    </div>
  )
}
export function MirrorLink({ t }: { t: Task }) {
  const { counterparts, scope, agentName, open } = useDesk()
  const peer = scope ? undefined : counterparts.get(t.id)
  if (!peer?.session_ref) return null
  return (
    <button
      className="textBtn mirrorLink"
      title="两端记录了同一条请求。查看另一端的原会话"
      onClick={() => open({ type: 'session', agent: peer.driver_agent, sid: peer.session_ref })}
    >
      同一请求 · {agentName(peer.driver_agent)}
    </button>
  )
}
export function EvidenceHints({
  project = false,
  query = '',
}: {
  project?: boolean
  query?: string
}) {
  const { data, open } = useDesk()
  const list = (data.relations || []).flatMap((r) => {
    const prior = project ? r.project : r.follow
    if (
      !prior ||
      ![r.current, prior.text, r.project?.name].some((s) =>
        s?.toLowerCase().includes(query.trim().toLowerCase()),
      )
    )
      return []
    return [{ r, prior }]
  })
  if (!list.length) return null
  return (
    <details className="box relationHints">
      <summary>
        助手找到 {list.length} 条{project ? '项目归属线索' : '可能的任务补充'} · 仅供核对
      </summary>
      {list.map(({ r, prior }) => (
        <div key={r.sid + r.at}>
          <strong>{project ? '可能属于「' + r.project?.name + '」' : '可能延续此前任务'}</strong>
          <p>{r.current}</p>
          <button
            className="textBtn"
            onClick={() => open({ type: 'locate', agent: 'codex', sid: prior.sid })}
          >
            查看此前请求所在会话
          </button>
          <p>
            {new Date(prior.at).toLocaleDateString()} · {prior.text}
          </p>
        </div>
      ))}
    </details>
  )
}
export function TaskRow({ t, latest }: { t: Task; latest?: boolean }) {
  const { open, taskAgent, agentName, taskSessions } = useDesk()
  const origins = taskSessions(t)
  const origin = origins.length === 1 ? origins[0] : null
  const details = () => open({ type: 'task', id: t.id })
  const jump = () => origin && open({ type: 'locate', agent: origin.agent, sid: origin.id })
  return (
    <div className="taskEntry">
      <button
        className="taskRow"
        onClick={origin && t.found ? jump : details}
        title={origin && t.found ? '前往来源会话' : '任务详情'}
      >
        <div className="rowTitle">
          <Logo id={taskAgent(t)} size={21} />
          <strong className="ellipsis" title={t.title}>
            {t.title}
          </strong>
          {latest && <span className="latestTopic">最近任务</span>}
        </div>
        <div className="rowSub">
          <span>{agentName(taskAgent(t))}</span>
          <Progress t={t} />
        </div>
      </button>
      <TaskStatus t={t} compact />
      {origin &&
        (t.found ? (
          <button className="textBtn" onClick={details}>
            详情
          </button>
        ) : (
          <button className="ico" title="打开原会话" onClick={jump}>
            <ArrowUpRight size={15} />
          </button>
        ))}
    </div>
  )
}
export function DocRow({ d, compact = false }: { d: Doc; compact?: boolean }) {
  const { open, agentName } = useDesk()
  const icon = d.kind === 'note' ? <NotebookPen size={18} /> : <FileText size={18} />
  return (
    <button
      className={'docRow ' + (compact ? 'compact' : '')}
      onClick={() => open({ type: 'memory', id: d.id })}
    >
      <span className={'square ' + (d.kind || '')}>{icon}</span>
      <div className="grow">
        <strong className="ellipsis" title={d.title}>
          {d.flags?.length ? '待核对 · ' : ''}
          {d.layer === '全局指令' ? '规则 · ' : ''}
          {d.title || d.rel_path}
        </strong>
        {!compact && <div className="excerpt ellipsis">{single(d.content.slice(0, 300))}</div>}
        <div className="sub ellipsis">
          {agentName(d.source_id)}
          <b>·</b>
          {compact ? age(d.captured_at) : d.kind === 'note' ? '手写记忆' : d.rel_path || '外部记忆'}
        </div>
      </div>
      {!compact && (
        <>
          <time>{age(d.captured_at)}</time>
          <ChevronRight size={15} />
        </>
      )}
    </button>
  )
}
export function AlertRow({ a, compact = false }: { a: Alert; compact?: boolean }) {
  const { open, agentName } = useDesk()
  const Ic =
    a.rank === 4
      ? CheckCheck
      : a.rank === 0 || a.kind === '执行失败'
        ? AlertCircle
        : a.rank === 1
          ? MessagesSquare
          : a.rank === 2
            ? ClipboardCheck
            : a.kind === '记忆建议'
              ? FilePlus2
              : Clock3
  return (
    <button className={'alertRow ' + (compact ? 'compact' : '')} onClick={() => open(a.panel)}>
      <span className={'square rank' + (a.kind === '执行失败' ? 0 : a.rank)}>
        <Ic size={18} />
      </span>
      <div className="grow">
        <strong className="ellipsis" title={a.what}>
          {a.what}
        </strong>
        {!compact && a.why && <div className="excerpt ellipsis">{a.why}</div>}
        <div className="sub ellipsis">
          <em className={'rank' + a.rank}>{a.kind}</em>
          <b>·</b>
          {agentName(a.agent)}
          {compact && (
            <>
              <b>·</b>
              {age(a.date)}
            </>
          )}
        </div>
      </div>
      {!compact && <time>{age(a.date)}</time>}
      <ChevronRight size={16} />
    </button>
  )
}
export function Tabs({
  items,
  active,
  set,
}: {
  items: Record<string, string>
  active: string
  set: (key: string) => void
}) {
  return (
    <div className="tabs">
      {Object.entries(items).map(([k, v]) => (
        <button
          key={k}
          aria-pressed={active === k}
          className={active === k ? 'active' : ''}
          onClick={() => set(k)}
        >
          {v}
        </button>
      ))}
    </div>
  )
}
