import { mac } from './platform'
import { DesktopOptions } from './desktopOptions'
import { NextUp, Returns, SignalRow } from './focus'
import { clients, supportsMcp } from './clients'
import { useState } from 'react'
import { UpkeepAction, UpkeepOverview } from './upkeep'
import { TaskStatus } from './taskStatus'
import { useBoardDrag } from './boardDrag'
import {
  ArrowRight,
  ArrowUpRight,
  CalendarDays,
  Plus,
  RefreshCw,
  Link2,
  Clipboard,
  ChevronRight,
  TriangleAlert,
  FolderPlus,
  GripVertical,
} from 'lucide-react'
import {
  age,
  time,
  useDesk,
  copy,
  tasks,
  prio,
  stateNames,
  type Task,
  type Session,
  type Agent,
  type Page,
  jobMode,
  jobStatus,
  matches,
} from './store'
import {
  DocRow,
  AlertRow,
  TaskRow,
  Progress,
  Empty,
  Logo,
  Title,
  Section,
  Filter,
  AgentSelect,
  Sessions,
  Tabs,
  State,
} from './common'

function Trend({ items, agent, days }: { items: Session[]; agent: string; days: number }) {
  const now = new Date()
  const ticks = Array.from(
    { length: days },
    (_, i) => new Date(now.getFullYear(), now.getMonth(), now.getDate() - days + 1 + i),
  )
  const bins = ticks.map(
    (day) =>
      items.filter((s) => new Date(s.updated_at).toDateString() === day.toDateString()).length,
  )
  const max = Math.max(...bins, 1),
    step = 116 / (days - 1),
    ys = bins.map((v) => 39 - (34 * v) / max)
  let d = 'M2 ' + ys[0]
  for (let i = 1; i < days; i++) {
    const mid = 2 + (i - 0.5) * step
    d += ' C' + mid + ' ' + ys[i - 1] + ' ' + mid + ' ' + ys[i] + ' ' + (2 + step * i) + ' ' + ys[i]
  }
  return (
    <svg
      viewBox="0 0 122 48"
      className="spark"
      role="img"
      aria-label={'近 ' + days + ' 天会话最后更新时间分布'}
    >
      <title>
        {'按会话最后更新日期统计\n' +
          ticks
            .map((t, i) => t.getMonth() + 1 + '/' + t.getDate() + '　' + bins[i] + ' 个会话')
            .join('\n')}
      </title>
      <defs>
        <linearGradient id={'g' + agent} x1="0" y1="0" x2="0" y2="1">
          <stop offset="0%" stopColor="currentColor" stopOpacity=".26" />
          <stop offset="100%" stopColor="currentColor" stopOpacity=".015" />
        </linearGradient>
      </defs>
      <path d={d + ' L118 48 H2 Z'} fill={'url(#g' + agent + ')'} />
      <path d={d} stroke="currentColor" strokeWidth={2.25} fill="none" strokeLinecap="round" />
      <circle
        cx={118}
        cy={ys.at(-1)}
        r="3.3"
        fill="currentColor"
        stroke="white"
        strokeWidth="1.1"
      />
    </svg>
  )
}
function AgentCard({ a, days }: { a: Agent; days: number }) {
  const { sessions, docs, recent, go, inAgent, data } = useDesk()
  const items = sessions.filter((s) => s.agent === a.id),
    err = data.errors.find((e) => e.id === a.id)
  const counts: [Page, string, number][] = [
    ['sessions', '会话', items.length],
    [
      'tasks',
      '未完成任务',
      recent.filter((t) => inAgent(t, a.id) && t.status !== 'done' && t.status !== 'unsure').length,
    ],
    ['memory', '记忆', docs.filter((d) => d.source_id === a.id).length],
  ]
  return (
    <article className={'agentCard box ac-' + a.id}>
      <button className="agentHead" onClick={() => go('sessions', a.id)}>
        <Logo id={a.id} size={39} />
        <div className="grow">
          <h2 className="ellipsis">{a.name}</h2>
          <div className="sub ellipsis">
            {err ? '索引异常' : items.length ? age(items[0].updated_at) + '更新' : '暂无会话'}
          </div>
        </div>
        <Trend agent={a.id} days={days} items={items} />
      </button>
      <div className="metrics">
        {counts.map(([page, label, count]) => (
          <button key={page} onClick={() => go(page, a.id)}>
            <strong>{count}</strong>
            <span>{label}</span>
          </button>
        ))}
      </div>
    </article>
  )
}

export function Overview() {
  const { plan, go, data } = useDesk()
  const [days, setDays] = useState(7)
  const [expanded, setExpanded] = useState(0)
  const focusing = plan.current?.timer.at
  const quiet = focusing && expanded !== focusing
  return (
    <>
      <Title
        title={
          <>
            工作总览
            <span className="date">
              <CalendarDays size={15} />
              {time(new Date().toISOString(), true)}
            </span>
          </>
        }
      >
        {focusing && (
          <button className="textBtn" onClick={() => setExpanded(quiet ? focusing : 0)}>
            {quiet ? '展开全部动态' : '收起其他动态'}
          </button>
        )}
        {!quiet && (
          <label className="trendFilter">
            会话更新趋势
            <select aria-label="趋势范围" value={days} onChange={(e) => setDays(+e.target.value)}>
              <option value="7">近 7 天</option>
              <option value="14">近 14 天</option>
              <option value="30">近 30 天</option>
            </select>
          </label>
        )}
      </Title>
      {!quiet && <DesktopOptions prompt />}
      {data.errors.length > 0 && (
        <button className="warning" onClick={() => go('settings')}>
          <TriangleAlert size={16} />
          {data.errors.length} 个来源读取异常，查看接入设置
          <ChevronRight size={15} />
        </button>
      )}
      <NextUp />
      {quiet ? <Returns query="" /> : <OverviewDetails days={days} />}
    </>
  )
}

function OverviewDetails({ days }: { days: number }) {
  const { agents, plan, recent, sessions, pinned, go, docs, data, sessionTasks } = useDesk()
  const [tab, setTab] = useState('all')
  const alerts = plan.waiting.map((g) => g.primary)
  const activeAgents = agents.filter((a) =>
    !clients.has(a.id) || a.last_seen || sessions.some((s) => s.agent === a.id) ||
    docs.some((d) => d.source_id === a.id) || recent.some((t) => t.driver_agent === a.id) ||
    data.jobs.some((job) => job.agent === a.id) || data.errors.some((e) => e.id === a.id)
  )
  const items = sessions.filter(
    (s) =>
      tab === 'all' ||
      (tab === 'star' ? pinned(s) : tab === 'links' ? sessionTasks(s).length > 0 : s.state === tab),
  )
  const watching = recent
    .filter((t) => t.status !== 'done' && t.status !== 'unsure')
    .sort((a, b) => Number(b.status === 'doing') - Number(a.status === 'doing'))
  return (
    <>
      <div className="agentGrid">
        {(activeAgents.length ? activeAgents : agents).map((a) => (
          <AgentCard key={a.id} a={a} days={days} />
        ))}
      </div>
      <div className="columns">
        <section className="box sessionBox">
          <Section title="会话动态">
            <Tabs
              items={{ all: '最近更新', active: '执行中', links: '关联任务', star: '已关注' }}
              active={tab}
              set={setTab}
            />
          </Section>
          <div className="rows">
            <Sessions items={items.slice(0, 9)} />
          </div>
          {!items.length && (
            <Empty
              title={
                tab === 'star'
                  ? '还没有关注的会话'
                  : tab === 'active'
                    ? '暂无会话报告执行中'
                    : '暂无会话'
              }
            >
              {tab === 'star' ? '点击会话旁的星标即可关注' : null}
            </Empty>
          )}
          <button className="more" onClick={() => go('sessions')}>
            查看全部会话
            <ArrowRight size={15} />
          </button>
        </section>
        <aside className="rail">
          <section className="box attention">
            <Section title="待处理" count={alerts.length} action={() => go('attention')} />
            {alerts.slice(0, 3).map((a) => (
              <AlertRow compact a={a} key={a.key} />
            ))}
            {!alerts.length && (
              <Empty success title="当前没有待处理事项">
                阻塞、待回复和验收请求会出现在这里
              </Empty>
            )}
          </section>
          <UpkeepOverview />
          <section className="box">
            <Section title="任务进度" count={watching.length} action={() => go('tasks')} />
            {recent.some((t) => t.found) && (
              <button className="detectedTotals" onClick={() => go('tasks')}>
                自动识别 {recent.filter((t) => t.found && t.status !== 'unsure').length} 项
                <span>待确认 {recent.filter((t) => t.status === 'unsure').length} 条</span>
                <ChevronRight size={14} />
              </button>
            )}
            {watching.slice(0, 4).map((t) => (
              <TaskRow key={t.id} t={t} />
            ))}
            {!watching.length && <Empty title="没有未完成任务" />}
          </section>
          <section className="box">
            <Section title="最近记忆" action={() => go('memory')} />
            {docs.slice(0, 3).map((d) => (
              <DocRow key={d.id} d={d} compact />
            ))}
            {!docs.length && <Empty title="暂无记忆" />}
          </section>
        </aside>
      </div>
    </>
  )
}

function AgentNav() {
  const { scope, go, page } = useDesk()
  if (!scope) return null
  return (
    <div className="agentNav">
      {(['sessions', 'tasks', 'memory', 'upkeep'] as const).map((k, i) => (
        <button key={k} className={page === k ? 'active' : ''} onClick={() => go(k, scope)}>
          {['会话', '任务', '记忆', '长期维护'][i]}
        </button>
      ))}
    </div>
  )
}
export function AllSessions() {
  const { scope, sessions, pinned, sessionMatch, agentName } = useDesk()
  const [q, setQ] = useState(''),
    [state, setState] = useState('all'),
    [tab, setTab] = useState('all')
  const items = sessions.filter(
    (s) =>
      (!scope || s.agent === scope) &&
      (state === 'all' || s.state === state) &&
      (tab === 'all' || pinned(s)) &&
      sessionMatch(s, q),
  )
  return (
    <>
      <Title title={scope ? agentName(scope) : '全部会话'}>
        <AgentSelect />
      </Title>
      <AgentNav />
      <section className="box mainBox">
        <div className="filters">
          <Tabs active={tab} set={setTab} items={{ all: '全部会话', pinned: '已关注' }} />
          <small>{items.length} 个会话</small>
          <div className="spacer" />
          <Filter placeholder="搜索标题、工作区或任务" q={q} set={setQ} />
          <select aria-label="会话状态" value={state} onChange={(e) => setState(e.target.value)}>
            <option value="all">全部状态</option>
            {Object.entries(stateNames).map(([k, v]) => (
              <option key={k} value={k}>
                {v}
              </option>
            ))}
          </select>
        </div>
        <Sessions key={q + tab + state + scope} items={items} />
        {!items.length && <Empty title="没有符合条件的会话" />}
      </section>
    </>
  )
}
export function Attention() {
  const { scope, plan } = useDesk()
  const [tab, setTab] = useState('all')
  const deferred = plan.later.filter((g) => !scope || g.primary.agent === scope)
  const items = tab === 'later' ? deferred : plan.waiting.filter(
    (g) => (!scope || g.primary.agent === scope) && (tab === 'all' || g.alerts.some(a =>
      a.panel.type === tab || (tab === 'task' && ['job','pause'].includes(a.panel.type)))),
  )
  return (
    <>
      <Title title="待处理">
        <AgentSelect />
      </Title>
      <section className="box mainBox">
        <div className="filters">
          <Tabs
            active={tab}
            set={setTab}
            items={{
              all: '全部',
              task: '任务',
              session: '会话',
              upkeep: '维护复核',
              ...(tab==='capability'||plan.waiting.some(g=>g.primary.panel.type==='capability')?{capability:'能力复核'}:{}),
              inbox: 'Agent 建议',
              ...(deferred.length || tab === 'later' ? { later: '稍后 ' + deferred.length } : {}),
            }}
          />
          <small>{items.length} 项</small>
        </div>
        {items.map((g) => (
          <SignalRow key={g.id} group={g} tab={tab} />
        ))}
        {!items.length && (
          <Empty success title={tab === 'later' ? '没有推迟的提醒' : '当前没有待处理事项'}>
            {tab === 'later' ? '到时间或问题发生变化时，提醒会自动恢复。' :
                deferred.length ? '有 ' + deferred.length + ' 项已推迟，可在「稍后」恢复。' : '新问题、失败的执行、阻塞和需要验收的任务会自动汇总。'}
          </Empty>
        )}
      </section>
    </>
  )
}
function Card({ t, drag }: { t: Task; drag: ReturnType<typeof useBoardDrag> }) {
  const { open, agentName, taskAgent, taskSessions, projectName, busy, mark } = useDesk()
  const id = taskAgent(t),
    origins = taskSessions(t),
    n = origins.length
  const detail = () => open({ type: 'task', id: t.id })
  const jump = () =>
    n === 1 ? open({ type: 'locate', agent: origins[0].agent, sid: origins[0].id }) : detail()
  const handle = {
    draggable: !busy,
    onDragStart: (e: React.DragEvent<HTMLElement>) => drag.start(e, t),
    onDragEnd: drag.end,
  }
  return (
    <article
      className={'box card ' + (t.found ? 'fromSession' : '')}
      data-dragging={drag.source === t.id || undefined}
    >
      <div className="cardStatus">
        <span className="cardGrip" title="拖到其他列或顶部状态区，松开更改状态" {...handle}>
          <GripVertical size={17} />
        </span>
        <TaskStatus t={t} />
      </div>
      <button
        className="cardBody"
        {...handle}
        onClick={n === 1 ? jump : detail}
        title={n === 1 ? '前往来源会话' : '任务详情'}
      >
        <div className="line">
          {t.found ? (
            <span className={'priority ' + (t.blocked ? 'urgent' : 'discovered')}>
              {t.blocked ? '已阻塞' : t.found.source}
            </span>
          ) : (
            <span className={'priority ' + t.priority}>{prio[t.priority]}优先级</span>
          )}
          <span className="ellipsis">
            {t.found ? (t.localState ? '本地标记' : '') : projectName(t.project_id)}
          </span>
        </div>
        <strong>{t.title}</strong>
        {t.pause && (
          <span className="resumeState later">已暂存 · {t.pause.resume || '未设接续日期'}</span>
        )}
        {(t.labels.length > 0 || (t.found && t.priority !== 'medium')) && (
          <div className="taskBadges">
            {t.found && t.priority !== 'medium' && (
              <span className={'priority ' + t.priority}>{prio[t.priority]}优先级</span>
            )}
            {t.labels.map((l) => (
              <span className="priority discovered" key={l}>
                {l}
              </span>
            ))}
          </div>
        )}
        {(t.blocked_reason || t.next_action || (t.summary && t.summary !== t.title)) && (
          <p className={t.blocked ? 'dangerText' : ''}>
            {t.blocked ? '阻塞 · ' : ''}
            {t.blocked_reason || t.next_action || (t.found ? '原会话 · ' + t.summary : t.summary)}
          </p>
        )}
        {!t.found && <Progress t={t} />}
        <div className="line">
          <Logo id={id} size={20} />
          <span className="ellipsis">{agentName(id)}</span>
          <span className="spacer" />
          {n > 0 && (
            <>
              <Link2 size={13} />
              {n}
            </>
          )}
          <time>{age(t.updated_at)}</time>
        </div>
      </button>
      <div className="cardLinks">
        {n > 0 && (
          <button className="textBtn" onClick={jump}>
            {n === 1 ? '打开会话' : '选择会话'}
            <ArrowUpRight size={14} />
          </button>
        )}
        <button
          className="textBtn"
          title="生成交接工单"
          onClick={() => open({ type: 'handoff', id: t.id })}
        >
          <Clipboard size={13} />
          工单
        </button>
        <button className="textBtn" onClick={detail}>
          详情
        </button>
      </div>
      {t.status === 'unsure' && (
        <div className="quickClass">
          <button disabled={busy} onClick={() => mark(t, 'todo')}>
            加入待办
          </button>
          <button disabled={busy} onClick={() => mark(t, 'hidden')}>
            隐藏
          </button>
        </div>
      )}
    </article>
  )
}
export function Board() {
  const { scope, open, agentName, recent, h, inAgent, taskMatch, jobs, hidden, mark, busy } =
    useDesk()
  const [view, setView] = useState('all')
  const native = jobs.filter((j) => !scope || j.agent === scope)
  const [q, setQ] = useState(''),
    [project, setProject] = useState('')
  const matched = recent.filter((t) => inAgent(t, scope) && taskMatch(t, q))
  const plans = native.filter((j) => matches(q, j.name, j.workspace, j.id, agentName(j.agent)))
  const items = matched.filter(
    (t) =>
      (!project || t.project_id === project) &&
      (view === 'all' ||
        (view === 'extracted'
          ? t.found && !t.continuation?.memory && t.status !== 'unsure'
          : view === 'memory'
            ? !!t.continuation?.memory
            : view === 'hub'
              ? !t.found
              : view === 'unsure'
                ? t.status === 'unsure'
                : false)),
  )
  const choices = matched.filter((t) => t.status === 'unsure')
  const drag = useBoardDrag(items)
  const muted = hidden.filter((t) => inAgent(t, scope) && taskMatch(t, q))
  const hasTasks =
    recent.some((t) => t.found) || hidden.length > 0 || native.length > 0 || view !== 'all'
  return (
    <>
      <Title
        title={scope ? agentName(scope) : '任务看板'}
        sub={items.some((t) => tasks[t.status]) && '拖动卡片到目标列即可更改状态，按 Esc 取消。'}
      >
        <button className="btn" onClick={() => open({ type: 'project' })}>
          <FolderPlus size={16} />
          新建项目
        </button>
        <AgentSelect />
      </Title>
      <AgentNav />
      {hasTasks && (
        <div className="taskViews">
          <Tabs
            items={{
              all: '全部任务',
              extracted:
                '会话任务 ' +
                matched.filter((t) => t.found && !t.continuation?.memory && t.status !== 'unsure')
                  .length,
              ...(view === 'memory' || matched.some((t) => t.continuation?.memory)
                ? { memory: '记忆任务 ' + matched.filter((t) => t.continuation?.memory).length }
                : {}),
              hub: '中枢任务',
              ...(native.length || view === 'plans' ? { plans: '客户端任务 ' + plans.length } : {}),
              unsure: '待确认 ' + choices.length,
              ...(hidden.length ? { hidden: '已隐藏 ' + muted.length } : {}),
            }}
            active={view}
            set={(v) => {
              setProject('')
              setView(v)
            }}
          />
        </div>
      )}
      <div className="boardFilters">
        <Filter q={q} set={setQ} placeholder="搜索任务" />
        {['hub', 'all'].includes(view) && (
          <select value={project} aria-label="项目" onChange={(e) => setProject(e.target.value)}>
            <option value="">全部项目</option>
            {h.projects.map((p) => (
              <option key={p.id} value={p.id}>
                {p.name}
              </option>
            ))}
          </select>
        )}
        {project && <UpkeepAction link={{ kind: 'project', id: project, agent: '' }} />}
        {hasTasks && view === 'all' && !project && choices.length > 0 && (
          <button className="textBtn" onClick={() => setView('unsure')}>
            {choices.length} 条请求缺少明确状态，去确认 <ArrowRight size={14} />
          </button>
        )}
      </div>
      {drag.targets}
      {view === 'hidden' ? (
        <section className="box mainBox">
          {muted.map((t) => (
            <div className="option" key={t.id}>
              <Logo id={t.driver_agent} size={22} />
              <span className="grow ellipsis">{t.title}</span>
              <button
                className="btn"
                disabled={busy}
                onClick={() => mark(t, '', () => setView('all'))}
              >
                恢复
              </button>
            </div>
          ))}
          {!muted.length && <Empty title="没有隐藏的任务" />}
        </section>
      ) : view === 'unsure' ? (
        <>
          <p className="extractHint">
            拖动卡片到顶部状态区，或点状态标签归类。隐藏的事项可在「已隐藏」中恢复。
          </p>
          {items.length ? (
            <div className="board suggestions">
              {items.map((t) => (
                <Card t={t} key={t.id} drag={drag} />
              ))}
            </div>
          ) : (
            <Empty title="没有需要确认的请求" />
          )}
        </>
      ) : (
        view !== 'plans' &&
        (!scope ||
          !native.length ||
          items.some((t) => t.status !== 'unsure') ||
          !!project ||
          view !== 'all') && (
          <div className="board">
            {Object.entries(tasks).map(([k, v]) => {
              const list = items.filter((t) => t.status === k)
              return (
                <section key={k} className={'lane ' + k} {...drag.zone(k)}>
                  <div className="laneTitle">
                    <State state={k} label={v} />
                    <small>{list.length}</small>
                  </div>
                  {list.map((t) => (
                    <Card key={t.id} t={t} drag={drag} />
                  ))}
                  {list.length === 0 && (
                    <div className="noTasks">{drag.source ? '拖到此处' : '暂无任务'}</div>
                  )}
                </section>
              )
            })}
          </div>
        )
      )}
      {!project && (view === 'plans' || (view === 'all' && native.length > 0)) && (
        <section className="box mainBox jobs">
          <Section title="客户端任务" count={plans.length}>
            <small>只读同步</small>
          </Section>
          {plans.map((j) => (
            <button className="docRow" key={j.id} onClick={() => open({ type: 'job', id: j.id })}>
              <Logo id={j.agent} size={30} />
              <div className="grow">
                <strong className="ellipsis">{j.name}</strong>
                <div className="sub ellipsis">
                  {agentName(j.agent)} · {jobMode(j)} · 累计执行 {j.count ?? 0} 次
                  {j.last?.at
                    ? ' · 上次' + (j.last.ok ? '成功' : '失败') + ' ' + age(j.last.at)
                    : ''}
                </div>
              </div>
              <State
                state={
                  j.status === 'blocked' || j.last?.ok === false
                    ? 'failed'
                    : j.status === 'done'
                      ? 'done'
                      : 'idle'
                }
                label={jobStatus(j)}
              />
              <ChevronRight size={15} />
            </button>
          ))}
          {!plans.length && <Empty title="没有符合条件的客户端任务" />}
        </section>
      )}
    </>
  )
}
export function Library() {
  const { scope, docs, agentName, docMatch, open, h, busy, save } = useDesk()
  const [q, setQ] = useState(''),
    [tab, setTab] = useState('all'),
    [n, setN] = useState(30)
  const items = docs.filter(
    (d) =>
      (!scope || scope === d.source_id) &&
      (tab === 'all' || (tab === 'note' ? d.kind === 'note' : d.kind !== 'note')) &&
      docMatch(d, q),
  )
  return (
    <>
      <Title title={scope ? agentName(scope) : '记忆库'}>
        <AgentSelect />
        {!h.server.demo && (
          <button className="btn" disabled={busy} onClick={() => save('scan', {})}>
            <RefreshCw size={15} />
            采集快照
          </button>
        )}
        <button className="btn primary" onClick={() => open({ type: 'note', agent: scope })}>
          <Plus size={16} />
          写记忆
        </button>
      </Title>
      <AgentNav />
      <section className="box mainBox">
        <div className="filters">
          <Tabs
            active={tab}
            set={setTab}
            items={{ all: '全部记忆', source: '来源记录', note: '手写记忆' }}
          />
          <small>{items.length} 条</small>
          <div className="spacer" />
          <Filter placeholder="搜索记忆标题、正文或路径" q={q} set={setQ} />
        </div>
        {items.slice(0, n).map((d) => (
          <DocRow d={d} key={d.id} />
        ))}
        {items.length === 0 && <Empty title="没有符合条件的记忆" />}
        {items.length > n && (
          <button className="more" onClick={() => setN(n + 30)}>
            显示更多
          </button>
        )}
      </section>
    </>
  )
}
export function Settings() {
  const { agents, h, data, toast, open, sessions, docs } = useDesk()
  return (
    <>
      <Title title="接入设置">
        <button className="btn" onClick={() => open({ type: 'discover' })}>
          接入助手
        </button>
        <button className="btn primary" onClick={() => open({ type: 'connect' })}>
          <Plus size={16} />
          接入 Agent
        </button>
      </Title>
      <DesktopOptions />
      <section className="box config">
        <Section title="本地来源" />
        {agents.map((a) => {
          const error = data.errors.find((e) => e.id === a.id)
          const native = clients.get(a.id)
          const threads = sessions.filter((s) => s.agent === a.id).length
          const memories = docs.filter((d) => d.source_id === a.id).length
          const empty = native && !threads && !memories && !a.last_seen
          return (
            <div className="configRow" key={a.id}>
              <Logo id={a.id} size={34} />
              <div className="grow">
                <strong>{a.name}</strong>
                <p>
                  {error?.error || (a.kind === 'mapped' ? '自定义只读映射' :
                    a.kind === 'feed' ? '本地 JSON 文件' :
                    h.server.demo ? '演示数据' : native?.summary || '本地来源')}
                </p>
              </div>
              <span>{threads} 个会话</span>
              <span>{memories} 条记忆</span>
              <State state={error ? 'failed' : empty ? 'unknown' : 'done'}
                label={error ? '读取异常' : empty ? '暂无记录' : '可读取'} />
              {native && <button className="btn" aria-label={a.name + ' 接入说明'}
                onClick={() => open({type:'connect', agent:a.id})}>接入说明</button>}
            </div>
          )
        })}
        {data.errors
          .filter((e) => !agents.some((a) => a.id === e.id))
          .map((e) => (
            <p className="dangerText" key={e.id}>
              {e.error}
            </p>
          ))}
      </section>
      {!!data.mappings?.length && (
        <section className="box config">
          <Section title="自定义只读映射" />
          {data.mappings.map((m) => (
            <div key={m.id} className="configRow">
              <Logo id={m.agent} />
              <div className="grow">
                <strong>
                  {m.profile.name} · {m.profile.list}
                </strong>
                <p className="ellipsis" title={m.profile.path}>
                  {m.error || m.profile.path}
                </p>
              </div>
              <small>{m.count || 0} 条</small>
              <button className="btn" onClick={() => open({ type: 'discover', id: m.id })}>
                管理映射
              </button>
            </div>
          ))}
        </section>
      )}
      <section className="box config info">
        <Section title="任务与记忆同步" />
        <p>
          {mac
            ? '关闭窗口后工作台会继续运行。点击程序坞中的 Trellis 可重新打开窗口，按 ⌘ Q 退出。'
            : '点窗口关闭按钮可收起到系统托盘。双击桌面快捷方式或托盘图标可唤回工作台，右键托盘图标可退出。'}
        </p>
        <p>
          工作台每 15 秒刷新一次。{!mac && '窗口在后台时，新增待处理事项会通过任务栏提醒。'}
          会话状态来自本地索引和最新执行事件。“本轮结束”只表示一次执行已经结束，任务进度以 Hub
          收到的上报和手动操作为准。
        </p>
        <p>
          已配置 Trellis MCP 的 Agent 可通过 claim_task 和 report_progress 传入
          session_ref，把会话与任务关联。原始记忆由 Hub
          在启动或手动采集时读取，手写记忆仅保存在中枢。
        </p>
        <div className="codeLine">
          <code>{h.server.endpoint}</code>
          <button
            className="ico"
            title="复制 MCP 地址"
            onClick={() => copy(h.server.endpoint, toast)}
          >
            <Clipboard size={16} />
          </button>
        </div>
        {h.agents.filter((a) => supportsMcp(a.id)).map((a) => (
          <div className="line" key={a.id}>
            <span>{a.name}</span>
            <span>最近 MCP 连接　{time(a.last_seen)}</span>
          </div>
        ))}
      </section>
    </>
  )
}
