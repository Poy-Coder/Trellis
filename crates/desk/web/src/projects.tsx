import { PagedList } from './pagedList'
import { useState } from 'react'
import {
  ArrowRight,
  ChevronRight,
  FolderOpen,
  GitBranch,
  Link2,
  SlidersHorizontal,
} from 'lucide-react'
import { AlertRow, Empty, Filter, Logo, Section, Tabs, Title, EvidenceHints } from './common'
import {
  useDesk,
  age,
  time,
  matches,
  sessionKey,
  sessionPanel,
  itemTitle,
  lanes,
  type Session,
  type Task,
  type Panel,
  type Desk,
} from './store'
import { customId, defaultRule, watchId, type Thread, type Rule } from './projectLinks'
import type { FollowUp } from './projectModel'
import { safe } from './recall'
import './projects.css'
import { ProjectBrief, projectBrief } from './projectBrief'
import { ProjectCapabilities } from './capabilities'

const view = (d: Desk, p: Thread) => d.open({ type: 'thread', id: p.id })
const settings = (d: Desk, t: Task, w?: FollowUp) =>
  d.open({ type: 'track', id: w?.id || watchId(t), task: t.id })
const inspect = (d: Desk, t: Task) => d.open({ type: 'checkpoint', id: t.id })
const nameOf = (p: Thread) =>
  p.solo
    ? safe(p.tasks[0].title, 80) || '单独跟进'
    : [p.name, p.qualifier].filter(Boolean).join(' · ')
const lastDone = (p: Thread) => p.tasks.find((t) => t.status === 'done')
function visibleSignal(d: Desk, w: FollowUp) {
  const group = d.plan.byTask.get(w.task.id)
  if (group?.later) return
  return group?.alerts.find((a) => a.followUp === w.id || (!a.followUp && !w.note))
}

export function Acknowledge({ id, reason }: { id?: string; reason?: string }) {
  const d = useDesk()
  const w = id && d.projects.items.find((w) => w.id === id)
  const trigger = w && w.triggers.find((t) => !reason || t.reason === reason)
  if (!trigger) return null
  return (
    <button
      className="textBtn"
      disabled={d.busy}
      title="只收起这次变化，新的请求仍会提醒"
      onClick={() =>
        d.save(
          'project-sync',
          {
            action: 'ack',
            id: trigger.id,
            reason: trigger.reason,
            revision: d.projects.state.revision,
          },
          '已读，继续跟进',
        )
      }
    >
      已看过
    </button>
  )
}

export function TaskProject({ task, context = false }: { task: Task; context?: boolean }) {
  const d = useDesk()
  const p = d.projects.byTask.get(task.id)
  if (!p) return null
  const other = p.tasks.find(
    (t) =>
      t !== task &&
      t.status === 'done' &&
      (!task.session_ref ||
        task.session_ref !== t.session_ref ||
        task.driver_agent !== t.driver_agent),
  )
  const entries = (d.projects.groups.get(p.id) || []).filter((w) => w.task === task)
  const current = entries.find((w) => !w.note)
  const pending = entries.filter((w) => w.pending && visibleSignal(d, w))
  return (
    <div className="taskProject">
      <div className="projectTools">
        <button
          className="textBtn"
          title={d.projects.links.get(task.id)?.basis}
          onClick={() => view(d, p)}
        >
          <GitBranch size={15} />
          {p.solo ? '单独跟进' : nameOf(p)}
          {!p.solo && p.sessions.length > 1 ? ' · ' + p.sessions.length + ' 个会话' : ''}
          <ChevronRight size={14} />
        </button>
        <button className="textBtn" onClick={() => settings(d, task)}>
          <SlidersHorizontal size={14} />
          {current?.active ? '跟进设置' : current?.status || '调整关联'}
        </button>
      </div>
      {context && other && (
        <button className="projectAside" onClick={() => inspect(d, other)}>
          <span>同项目已完成</span>
          {safe(other.title, 80) || '查看任务'}
          <ArrowRight size={14} />
        </button>
      )}
      {pending.flatMap((w) =>
        w.triggers.map((trigger) => (
          <div key={trigger.id} className="projectTools">
            <b>{trigger.request}</b>
            {w.evidence && trigger.id === w.id ? (
              <button className="textBtn" onClick={() => inspect(d, w.evidence!)}>
                核对完成记录
              </button>
            ) : (
              <span>{safe(w.action, 96)}</span>
            )}
            <Acknowledge id={w.id} reason={trigger.reason} />
          </div>
        )),
      )}
    </div>
  )
}

export function SessionProjects({ session }: { session: Session }) {
  const d = useDesk()
  const list = d.projects.bySession.get(sessionKey(session))?.filter((p) => !p.solo) || []
  if (!list.length) return null
  return (
    <div className="projectTools">
      {list.map((p) => (
        <button key={p.id} className="textBtn" onClick={() => view(d, p)}>
          <GitBranch size={15} />
          {nameOf(p)} · {p.sessions.length} 个会话
          <ChevronRight size={14} />
        </button>
      ))}
    </div>
  )
}

function PromiseRow({ w }: { w: FollowUp }) {
  const d = useDesk(),
    t = w.task
  const signal = w.active && visibleSignal(d, w)
  const owner = d.taskAgent(t)
  const date = w.changed ? new Date(w.changed).toISOString() : w.note?.captured_at || t.updated_at
  return (
    <div className={'promiseRow' + (signal ? ' requires' : '')}>
      <div className="projectTools">
        <b>{signal ? signal.kind : w.status}</b>
        <Logo id={owner} size={16} />
        <span>{d.agentName(owner)}</span>
        <span title={time(date)}>
          {age(date)}
          {w.changed ? ' 有变化' : ''}
        </span>
        {w.rule.due && <span>复查 {w.rule.due}</span>}
      </div>
      <button className="promiseAction" onClick={() => inspect(d, t)}>
        {safe(w.action, 240) || '在原任务中核对内容'}
      </button>
      {t.title !== w.action && <div className="sub">{safe(t.title, 100)}</div>}
      <div className="projectTools">
        {w.note && (
          <button className="textBtn" onClick={() => d.open({ type: 'memory', id: w.note!.id })}>
            原决定
          </button>
        )}
        {w.evidence && (
          <button className="textBtn" onClick={() => inspect(d, w.evidence!)}>
            核对另一会话的记录
          </button>
        )}
        {signal && signal.followUp === w.id && <Acknowledge id={w.id} reason={signal.reasonKey} />}
        <button className="textBtn" onClick={() => inspect(d, t)}>
          接续简报
        </button>
        <button className="textBtn" onClick={() => settings(d, t, w)}>
          跟进设置
        </button>
      </div>
    </div>
  )
}

export function ProjectsPage() {
  const d = useDesk()
  const [q, set] = useState(''),
    [tab, setTab] = useState('active')
  const { items, threads, groups, active, state, byProject } = d.projects
  const list = [...threads.values()].filter((p) => {
    const all = groups.get(p.id) || []
    if (tab === 'active' && !all.some((w) => w.active) && !byProject.has(p.id)) return false
    if (tab === 'attention' && !byProject.has(p.id)) return false
    if (tab === 'archive' && !all.some((w) => !w.active)) return false
    if (tab === 'all' && p.solo && !all.length) return false
    return (
      !q.trim() ||
      matches(q, p.name, ...all.map((w) => w.action)) ||
      p.tasks.some((t) => d.taskMatch(t, q)) ||
      p.sessions.some((s) => matches(q, s.title, d.agentName(s.agent)))
    )
  })
  const rank = (p: Thread) => {
    const rows = groups.get(p.id) || []
    return (
      (byProject.has(p.id) ? 4 : 0) +
      (rows.some((w) => w.active) ? 2 : 0) +
      (p.sessions.length > 1 ? 1 : 0)
    )
  }
  list.sort(
    (a, b) =>
      rank(b) - rank(a) ||
      (groups.get(b.id)?.[0]?.changed || 0) - (groups.get(a.id)?.[0]?.changed || 0),
  )
  const linked = new Set(items.filter((w) => w.active && !w.project.solo).map((w) => w.project.id))
    .size
  const alone = items.filter((w) => w.active && w.project.solo).length
  return (
    <>
      <Title
        sub={
          <span
            className="projectSummary"
            title={
              state.since ? '开始跟进于 ' + time(new Date(state.since).toISOString()) : '首次同步中'
            }
          >
            {linked +
              ' 个项目' +
              (alone ? ' · ' + alone + ' 项单独跟进' : '') +
              ' · ' +
              active.size +
              ' 项跟进中'}
          </span>
        }
      >
        <button className="btn" onClick={() => d.go('attention')}>
          查看待处理 <ArrowRight size={15} />
        </button>
      </Title>
      <EvidenceHints project query={q} />
      {(!!d.data.errors.length || d.data.activity?.error || d.failure) && (
        <p role="status" className="warning">
          部分来源暂不可用，跟进结果可能不完整。
        </p>
      )}
      <div className="filters projectFilters">
        <Tabs
          active={tab}
          set={setTab}
          items={{
            active: '跟进中',
            attention: '需要我 ' + byProject.size,
            all: '全部项目',
            archive: '已收起',
          }}
        />
        <Filter q={q} set={set} placeholder="项目、约定或会话" />
      </div>
      <div className="projectList">
        <PagedList
          items={list}
          scope={JSON.stringify([tab, q])}
          initial={10}
          step={16}
          label="项目"
          unit="个"
        >
          {(p) => {
            const rows = (groups.get(p.id) || []).filter(
              (w) => tab === 'all' || (tab === 'archive' ? !w.active : w.active),
            )
            const notices = byProject.get(p.id) || []
            const count = tab === 'attention' ? notices.length : rows.length
            const label = { active: '跟进中', attention: '待处理', archive: '已收起', all: '约定' }[
              tab
            ]
            const done = lastDone(p)
            const summary = projectBrief(d, p)
            const first = rows.find((w) => w.active && visibleSignal(d, w)) || rows[0]
            const notice = tab === 'archive' ? undefined : notices[0]?.primary
            const owners = new Set(
              [...p.tasks.map(d.taskAgent), ...p.sessions.map((s) => s.agent)].filter(Boolean),
            )
            return (
              <article className={'box projectCard' + (notice ? ' needs' : '')} key={p.id}>
                <button className="projectHead" onClick={() => view(d, p)}>
                  <FolderOpen size={20} />
                  <div className="grow">
                    <strong>{nameOf(p)}</strong>
                    <div className="sub">
                      {p.solo
                        ? '单独跟进'
                        : p.sessions.length + ' 个会话 · ' + owners.size + ' 个来源'}{' '}
                      · {p.tasks.length} 项任务
                      {!!summary.changes.length && (
                        <b className="digestChanges"> · {summary.changes.length} 项变化</b>
                      )}
                    </div>
                  </div>
                  {count > 1 && (
                    <span>
                      {count} 项{label}
                    </span>
                  )}
                  <ChevronRight size={17} />
                </button>
                {(notice || first) && (
                  <button className="projectBrief" onClick={() => view(d, p)}>
                    <span>{notice ? notice.kind : first.status}</span>
                    <strong>
                      {safe(notice ? notice.why || notice.what : first.action, 120) ||
                        '请核对原任务'}
                    </strong>
                  </button>
                )}
                {done && (
                  <button className="projectBrief prior" onClick={() => inspect(d, done)}>
                    <span>已完成</span>
                    {safe(done.title, 80) || '查看原任务'}
                  </button>
                )}
                {!notice && !first && !done && p.sessions.length > 0 && (
                  <button
                    className="projectBrief"
                    onClick={() => d.open(sessionPanel(p.sessions[0]))}
                  >
                    <span>最近会话</span>
                    {safe(p.sessions[0].title, 96) || '查看原会话'}
                  </button>
                )}
                {!done && !first && <div className="sub">{[...p.bases].join(' · ')}</div>}
              </article>
            )
          }}
        </PagedList>
      </div>
      {!list.length && (
        <Empty
          success={!q}
          title={
            q
              ? '未找到对应的项目'
              : tab === 'attention'
                ? '跟进中的约定都无需你介入'
                : '这里暂时没有记录'
          }
        />
      )}
    </>
  )
}

export function ThreadView({ id }: { id: string }) {
  const d = useDesk(),
    p = d.projects.threads.get(id)
  const [q, set] = useState('')
  if (!p) return <Empty title="这组记录已变化">请返回项目跟进重新打开。</Empty>
  const rows = d.projects.groups.get(id) || []
  const separate =
    d.projects.byProject
      .get(id)
      ?.filter(
        (g) => !g.task || !rows.some((w) => w.active && visibleSignal(d, w) === g.primary),
      ) || []
  const active = rows.filter((w) => w.active),
    closed = rows.filter((w) => !w.active)
  const sessions = p.sessions.filter((s) => matches(q, s.title, itemTitle(s), d.agentName(s.agent)))
  const notes = p.tasks
    .flatMap((t) => d.projects.notes.get(t.id) || [])
    .filter((n) => /^决定/.test(n.title))
    .sort((a, b) => Date.parse(b.captured_at) - Date.parse(a.captured_at))
  return (
    <div className="projectDetail">
      <h3>{nameOf(p)}</h3>
      <div className="projectTools">
        <Link2 size={15} />
        {[...p.bases].join(' · ')}
      </div>
      <ProjectBrief key={p.id} project={p} />
      {!p.solo && <ProjectCapabilities id={id} />}
      {separate.map((g) => (
        <AlertRow key={g.id} a={g.primary} />
      ))}
      {!!active.length && <Section title="未落实" count={active.length} />}
      {active.map((w) => (
        <PromiseRow w={w} key={w.id} />
      ))}
      {closed.length > 0 && (
        <details>
          <summary>已收起 · {closed.length}</summary>
          {closed.map((w) => (
            <PromiseRow w={w} key={w.id} />
          ))}
        </details>
      )}
      {notes.length > 0 && (
        <>
          <Section title="此前决定" count={notes.length} />
          <PagedList items={notes} initial={6} step={12} label="决定" className="textBtn">
            {(n) => (
              <button
                key={n.id}
                className="projectHistory"
                onClick={() => d.open({ type: 'memory', id: n.id })}
              >
                <span>{time(n.captured_at)}</span>
                {safe(n.content, 120) || '查看原决定'}
              </button>
            )}
          </PagedList>
        </>
      )}
      {!!p.tasks.length && <Section title="任务脉络" count={p.tasks.length} />}
      <PagedList items={p.tasks} initial={8} step={20} label="任务" className="textBtn">
        {(t) => (
          <div className="historyRow" key={t.id}>
            <button className="projectHistory" onClick={() => inspect(d, t)}>
              <span>
                {lanes[t.status]} · {d.agentName(d.taskAgent(t))} · {time(t.updated_at)}
              </span>
              {safe(t.title, 116) || '查看任务'}
              <small>{d.projects.links.get(t.id)?.basis}</small>
            </button>
            <button className="ico" title="调整项目关联" onClick={() => settings(d, t)}>
              <SlidersHorizontal size={16} />
            </button>
          </div>
        )}
      </PagedList>
      {!!p.sessions.length && (
        <>
          <Section title="来源会话" count={p.sessions.length} />
          {p.sessions.length > 8 && <Filter q={q} set={set} placeholder="筛选会话或 Agent" />}
          <PagedList
            items={sessions}
            scope={q}
            initial={8}
            step={20}
            label="会话"
            className="textBtn"
          >
            {(s) => (
              <button
                key={sessionKey(s)}
                className="projectHistory"
                onClick={() => d.open(sessionPanel(s))}
              >
                <span>
                  {d.agentName(s.agent)} · {time(s.updated_at)}
                </span>
                {safe(
                  (d.projects.bySession.get(sessionKey(s))?.length || 0) > 1
                    ? s.title
                    : itemTitle(s),
                  116,
                ) || '打开会话'}
              </button>
            )}
          </PagedList>
        </>
      )}
    </div>
  )
}

export function TrackEditor({ p }: { p: Panel }) {
  const d = useDesk(),
    t = d.taskBy(p.task)
  const w = d.projects.items.find((w) => w.id === p.id)
  const original = d.projects.rules.get(p.id!) || defaultRule(p.id!)
  const [initial] = useState(original)
  const stale = JSON.stringify(initial) !== JSON.stringify(original)
  const [state, setState] = useState(original.state),
    [due, setDue] = useState(original.due)
  const [target, choose] = useState(original.target),
    [custom, setCustom] = useState('')
  const list = [...d.projects.threads.values()].filter((p) => !p.solo)
  if (!t || (!w && watchId(t) !== p.id))
    return <Empty title="跟进来源暂不可用">请返回核对原任务。</Empty>
  const current = d.projects.byTask.get(t.id)!
  const selected = list.find((p) => p.id === target)
  const name = target === 'new' ? custom.trim() : selected?.name || ''
  const valid = !name || safe(name, 80) === name
  const step = !!w?.note
  const submit = () => {
    const rule: Rule = {
      id: p.id!,
      state,
      target: target === 'new' ? customId(name) : target,
      name,
      due,
    }
    return d.save(
      'project-sync',
      { action: 'rule', revision: d.projects.state.revision, rule },
      '已更新本机跟进',
      d.back,
    )
  }
  return (
    <form
      onSubmit={(e) => {
        e.preventDefault()
        if (valid && !stale) void submit()
      }}
    >
      <strong>{safe(w?.action || t.title, 140) || '查看跟进设置'}</strong>
      {!step && (
        <label>
          归入项目
          <select aria-label="归入项目" value={target} onChange={(e) => choose(e.target.value)}>
            <option value="">自动判断</option>
            <option value="solo">单独跟进</option>
            {list.map((p) => (
              <option key={p.id} value={p.id}>
                {nameOf(p)} · {p.tasks.length} 项
              </option>
            ))}
            <option value="new">新建本地分组…</option>
          </select>
          <small>
            当前为{current.solo ? '单独跟进' : current.name} · {d.projects.links.get(t.id)?.basis}
          </small>
        </label>
      )}
      {target === 'new' && (
        <label>
          本地分组名
          <input
            value={custom}
            onChange={(e) => setCustom(e.target.value)}
            maxLength={80}
            required
          />
        </label>
      )}
      {w && (
        <>
          <label>
            跟进状态
            <select
              aria-label="跟进状态"
              value={state}
              onChange={(e) => setState(e.target.value as Rule['state'])}
            >
              <option value="auto">自动跟进</option>
              <option value="closed">这步已落实</option>
              <option value="muted">暂停跟进</option>
            </select>
          </label>
          {state === 'auto' && (
            <label>
              到时提醒我复查（可选）
              <input type="date" value={due} onChange={(e) => setDue(e.target.value)} />
            </label>
          )}
        </>
      )}
      <p className="sub">仅调整跟进，原任务和提醒保留。</p>
      {!valid && <p role="alert">请使用简短的项目名称，移除路径或敏感内容。</p>}
      {stale && <p role="alert">这项跟进的设置已改变，请返回重新打开。</p>}
      <div className="projectTools">
        <button
          className="btn primary"
          disabled={d.busy || stale || !valid || (target === 'new' && !name)}
        >
          保存跟进
        </button>
        <button type="button" className="btn" onClick={d.back}>
          取消
        </button>
      </div>
    </form>
  )
}
