import { WorkQueue } from './workOrders'
import { useState } from 'react'
import {
  ArrowUpRight,
  BookMarked,
  CalendarClock,
  FileSearch,
  FilePlus2,
  Pause,
  Play,
  Clipboard,
} from 'lucide-react'
import { useDesk, type Task, type Panel, age, time, lanes, matches, sessionPanel } from './store'
import { AgentSelect, Title, Logo, Tabs, Empty, Filter, MirrorLink } from './common'
import { TaskStatus } from './taskStatus'
import { groupRequests } from './attention'
import { canFold, guidance } from './workSignals'
import { Returns } from './focus'
import './resume.css'

function dateAfter(days: number) {
  const now = new Date()
  now.setDate(now.getDate() + days)
  return [
    now.getFullYear(),
    String(now.getMonth() + 1).padStart(2, '0'),
    String(now.getDate()).padStart(2, '0'),
  ].join('-')
}
const due = (t: Task) => !!t.pause?.resume && t.pause.resume <= dateAfter(0) && t.status !== 'done'
function fileFilter(t: Task) {
  return {
    task: t.id,
    memory: t.continuation?.memory?.id,
    agent: t.found?.agent,
    session: t.found?.session,
  }
}
export function FollowTools({ t }: { t: Task }) {
  const { open, go, taskAgent, taskSessions } = useDesk()
  const origin = taskSessions(t)
  const s =
    origin.find((s) => s.id === t.session_ref && s.agent === t.driver_agent) ||
    (origin.length === 1 ? origin[0] : undefined)
  return (
    <>
      <button className="btn" onClick={() => open({ type: 'checkpoint', id: t.id })}>
        接续简报
      </button>
      {(t.status !== 'done' || t.pause) && (
        <button className="btn" onClick={() => open({ type: 'pause', id: t.id })}>
          <BookMarked size={15} />
          {t.pause ? '接续记录' : '暂存进度'}
        </button>
      )}
      <button className="btn" onClick={() => go('artifacts', '', fileFilter(t))}>
        <FileSearch size={15} />
        找产物
      </button>
      {t.status === 'done' && (
        <button
          className="btn"
          onClick={() => go('artifacts', '', { ...fileFilter(t), versions: true })}
        >
          核对文档版本
        </button>
      )}
      <button
        className="btn"
        onClick={() =>
          open({ type: 'note', task: t.id, agent: s?.agent || taskAgent(t) || '本机', sid: s?.id })
        }
      >
        <FilePlus2 size={15} />
        记下产物
      </button>
    </>
  )
}
export function PausePanel({ p }: { p: Panel }) {
  const d = useDesk()
  const t = d.recent.find((t) => t.id === p.id) || d.paused.find((t) => t.id === p.id)
  const [resume, setResume] = useState(t?.pause?.resume ?? dateAfter(1))
  const [note, setNote] = useState(t?.pause?.note ?? t?.next_action ?? '')
  const [archive, setArchive] = useState(true)
  if (!t) return <Empty title="来源已发生变化" />
  const origins = d.taskSessions(t)
  const s = origins.find((s) => d.explicit(s, t)) || (origins.length === 1 ? origins[0] : undefined)
  const keep = archive && !!note.trim()
  const clear = () =>
    d.save(
      'pause',
      { id: t.id, clear: true, at: t.pause?.at, keep, note },
      keep ? '备注已保留在本机记忆库，提醒已移除' : '已移除暂存和提醒',
      d.back,
    )
  return (
    <>
      <div className="line">
        <Logo id={d.taskAgent(t)} size={22} />
        {d.agentName(d.taskAgent(t))} · {t.missing ? '原任务暂不可用' : lanes[t.status]}
      </div>
      <h3>{t.title}</h3>
      <p>记下写到哪一段、报表还差什么，或粘贴产物路径。暂存仅用于提醒，不会停止或启动 Agent。</p>
      <label>
        接续备注
        <textarea
          aria-label="接续备注"
          placeholder="例如：正文已完成，等周三拿到数据后补第三张表…"
          value={note}
          onChange={(e) => setNote(e.target.value)}
          rows={4}
          maxLength={1400}
        />
      </label>
      <label>
        计划继续日期
        <input
          type="date"
          aria-label="计划继续日期"
          value={resume}
          onChange={(e) => setResume(e.target.value)}
        />
      </label>
      <div className="resumeDates">
        {['今天', '明天', '三天后', '一周后', '暂不提醒'].map((l, i) => (
          <button key={l} onClick={() => setResume(i === 4 ? '' : dateAfter([0, 1, 3, 7][i]))}>
            {l}
          </button>
        ))}
      </div>
      <p>日期到达后显示在「待处理」。不设日期也可以在「继续工作」找回。</p>
      {t.pause && !!note.trim() && (
        <label className="resumeKeep">
          <input type="checkbox" checked={archive} onChange={(e) => setArchive(e.target.checked)} />
          {t.missing || t.status === 'done' ? '移除记录' : '恢复跟进'}
          时，将备注和文件路径存入本机记忆库
        </label>
      )}
      <div className="resumeFooter">
        {t.pause && (
          <button className="textBtn" disabled={d.busy} onClick={clear}>
            <Play size={14} />
            {t.missing || t.status === 'done' ? '移除记录' : '恢复跟进'}
          </button>
        )}
        <span className="spacer" />
        <button className="btn" onClick={d.back}>
          取消
        </button>
        <button
          className="btn primary"
          disabled={d.busy}
          onClick={() =>
            d.save(
              'pause',
              {
                id: t.id,
                title: t.title,
                note,
                resume,
                agent: s?.agent || d.taskAgent(t) || '',
                session: s?.id || t.session_ref || '',
              },
              '已加入继续工作',
              d.back,
            )
          }
        >
          保存暂存
        </button>
      </div>
    </>
  )
}

const codexSignals = new Set(['本轮执行中', '等待输入', '本轮中断', '本轮失败'])

function Entry({ t, related }: { t: Task; related?: Task[] }) {
  const d = useDesk(),
    id = d.taskAgent(t),
    origin = d.taskSessions(t),
    s = origin.length === 1 ? origin[0] : undefined
  const pause = t.pause
  const memory = t.continuation?.memory
  const context =
    t.summary && t.summary !== t.title ? (t.found && s?.topic ? '原会话 · ' : '') + t.summary : ''
  const summary =
    t.found?.agent === 'codex' && codexSignals.has(t.found.source)
      ? [!t.localState && t.found.source, context].filter(Boolean).join(' · ')
      : context || s?.detail
  return (
    <article className="resumeEntry">
      <div className="line">
        <Logo id={id} size={24} />
        <div className="resumeMeta grow">
          <strong className="ellipsis">{d.agentName(id)}</strong>
          <time title={time(t.updated_at)}>
            {pause
              ? '暂存于 ' + age(pause.at)
              : (!t.proof && t.continuation?.review?.day) || age(t.updated_at) + '更新'}
          </time>
        </div>
        <TaskStatus t={t} />
      </div>
      {t.hold && <small className="waitInput">{t.hold}</small>}
      {t.work && !t.hold && guidance(t.work).length > 0 && (
        <small className="waitInput">{guidance(t.work).join(' · ')}</small>
      )}
      {t.conflict && <small className="waitInput">回执冲突 · 查看依据</small>}
      <MirrorLink t={t} />
      {d.plan.awaiting.has(t.id) && <small className="waitInput">下一步需等待反馈</small>}
      <button
        className="resumeTitle"
        onClick={() => d.open({ type: t.missing ? 'pause' : 'task', id: t.id })}
      >
        {t.title}
      </button>
      {d.projects.byTask.get(t.id) && !d.projects.byTask.get(t.id)!.solo && (
        <button
          className="textBtn resumeBrief"
          onClick={() => d.open({ type: 'thread', id: d.projects.byTask.get(t.id)!.id })}
        >
          项目简报 · {d.projects.byTask.get(t.id)!.name}
          <ArrowUpRight size={13} />
        </button>
      )}
      <p className="resumeNote">
        {pause?.note ||
          t.blocked_reason ||
          t.next_action ||
          t.receipt ||
          summary ||
          '还没有接续备注'}
      </p>
      {related && (
        <details className="relatedRequests">
          <summary>同一会话另有 {related.length} 条未核实的请求</summary>
          {related.map((item) => (
            <div key={item.id} className="line">
              <button className="grow" onClick={() => d.open({ type: 'task', id: item.id })}>
                {item.title}
              </button>
              <TaskStatus t={item} />
            </div>
          ))}
        </details>
      )}
      {pause && !t.missing && (
        <div className="resumeDay">
          <span className={'resumeState ' + (due(t) ? 'now' : 'later')}>
            {due(t) ? '到期接续' : '已暂存'}
          </span>
          {pause.resume && t.status !== 'done' && (
            <>
              <CalendarClock size={14} />
              {pause.resume} 继续
            </>
          )}
        </div>
      )}
      <div className="resumeOps">
        {!t.missing && (
          <button className="textBtn" onClick={() => d.open({ type: 'checkpoint', id: t.id })}>
            接续简报
          </button>
        )}
        {(t.status !== 'done' || pause) && (
          <button className="textBtn" onClick={() => d.open({ type: 'pause', id: t.id })}>
            <Pause size={13} />
            {pause ? '接续记录' : '暂存进度'}
          </button>
        )}
        {s && (
          <button
            className="textBtn"
            onClick={() => d.open({ ...sessionPanel(s), type: 'locate' })}
          >
            原会话
            <ArrowUpRight size={13} />
          </button>
        )}
        {memory && (
          <button
            className="textBtn"
            onClick={() => d.open({ type: 'memory', id: memory.id, ref: memory })}
          >
            来源记忆
          </button>
        )}
        <button className="textBtn" onClick={() => d.go('artifacts', '', fileFilter(t))}>
          找产物
        </button>
        {!t.missing && (
          <button className="textBtn" onClick={() => d.open({ type: 'handoff', id: t.id })}>
            <Clipboard size={13} />
            工单
          </button>
        )}
      </div>
    </article>
  )
}

function Entries({ items, related }: { items: Task[]; related?: Map<string, Task[]> }) {
  const [limit, more] = useState(36)
  return (
    <div className="resumeGrid">
      {items.slice(0, limit).map((t) => (
        <Entry key={t.id} t={t} related={related?.get(t.id)} />
      ))}
      {limit < items.length && (
        <button className="textBtn" onClick={() => more(limit + 36)}>
          继续查看 · 还有 {items.length - limit} 项
        </button>
      )}
    </div>
  )
}

export function Resume() {
  const d = useDesk()
  const [tab, setTab] = useState('all'),
    [q, setQ] = useState(''),
    [showOlder, setShowOlder] = useState(false)
  const filter = (t: Task) =>
    d.inAgent(t, d.scope) && (d.taskMatch(t, q) || matches(q, t.pause?.note))
  const saved = d.paused.filter(filter)
  const open = (d.scope ? d.recent : d.overview).filter(
    (t) => !t.pause && t.status !== 'done' && filter(t),
  )
  const current = open.filter((t) => t.status !== 'unsure')
  const pending = open.filter((t) => t.status === 'unsure')
  const stale = current.filter((t) => Date.now() - Date.parse(t.updated_at) >= 3 * 86400000)
  const inferred = current.filter((t) => t.continuation)
  const reviewed = d.recent.filter((t) => t.continuation?.review && filter(t))
  const activity = d.data.activity
  const coverage = activity?.coverage
  const restricted = coverage?.summary_restricted || 0
  const missing = coverage?.summary_missing || 0
  const other = Math.max(0, (coverage?.partial || 0) - restricted - missing)
  const retired = d.retiredWork.filter(filter)
  const closures = d.memoryHistory.filter(
    (h) =>
      (!d.scope || h.step.agent === d.scope) && matches(q, h.step.title, h.step.next, h.reason),
  )
  const conflicts = d.recent.filter((t) => t.conflict && filter(t) && !t.continuation?.review)
  const receipts = d.recent.filter((t) => t.receipt && !t.continuation?.review && filter(t))
  const showReview =
    tab === 'review' &&
    (reviewed.length > 0 ||
      receipts.length > 0 ||
      closures.length > 0 ||
      conflicts.length > 0 ||
      retired.length > 0)
  const groups = [
    { name: '回执冲突', items: conflicts },
    { name: '需要推进', items: reviewed.filter((t) => !['done', 'unsure'].includes(t.status)) },
    { name: '待确认', items: reviewed.filter((t) => t.status === 'unsure') },
    { name: '已完成', items: reviewed.filter((t) => t.status === 'done') },
  ]
  const primary: Record<string, Task[]> = {
    all: [...saved, ...current],
    saved,
    current,
    stale,
    inferred,
  }
  const older = tab === 'all' && !q.trim() ? open.filter((t) => d.plan.older.has(t.id)) : []
  const visible = (t: Task) => !older.length || showOlder || !d.plan.older.has(t.id)
  const list = (primary[tab] || []).filter(visible)
  const checked = new Set(
    tab === 'all' && !q.trim()
      ? pending.filter((t) => visible(t) && canFold(t, d.data) && !d.plan.byTask.has(t.id))
      : [],
  )
  const requests = pending.filter((t) => visible(t) && !checked.has(t))
  const grouped = groupRequests(
    requests,
    tab === 'all' && !q.trim() ? d.plan.requestThreads : undefined,
  )
  const showPending = (tab === 'all' || tab === 'pending') && requests.length > 0
  return (
    <>
      <Title
        title="继续工作"
        sub="点状态切换进度，点标题查看依据。手动标记优先，随时可恢复自动判断。"
      >
        <AgentSelect />
      </Title>
      <WorkQueue kind="followup" />
      <div className="resumeFilter">
        <Tabs
          active={tab}
          set={setTab}
          items={{
            all: '全部 ' + (saved.length + open.length),
            saved: '已暂存 ' + saved.length,
            current: '跟进中 ' + current.length,
            stale: '3 天未更新 ' + stale.length,
            ...(inferred.length || tab === 'inferred'
              ? { inferred: '自动接续 ' + inferred.length }
              : {}),
            pending: '待确认 ' + pending.length,
            ...(activity || d.data.review?.items.length || tab === 'review'
              ? { review: '历史复盘 ' + reviewed.length }
              : {}),
          }}
        />
        <Filter q={q} set={setQ} placeholder="搜索标题或接续备注" />
      </div>
      {tab === 'all' && <Returns query={q} />}
      {older.length > 0 && (
        <button
          className="olderToggle"
          aria-expanded={showOlder}
          onClick={() => setShowOlder((v) => !v)}
        >
          <span>
            {showOlder ? '收起' : '展开'} {older.length} 条较早记录
          </span>
          <span>超过 30 天未更新 · 搜索仍包含全部记录</span>
        </button>
      )}
      {list.length > 0 && <Entries items={list} />}
      {tab === 'review' && activity && (
        <p className="reviewHint" role="status">
          {activity.error ||
            (activity.last
              ? '自动复盘已开启 · 最近检查 ' +
                time(activity.last) +
                ' · 本轮变化 ' +
                activity.changed +
                ' 处'
              : '正在建立复盘索引')}
          {activity.sweep && ' · 最近补查 ' + activity.sweep}
          {d.data.review?.checked_through &&
            ' · 上次上下文复核 ' + time(d.data.review.checked_through)}
        </p>
      )}
      {tab === 'review' && coverage && (
        <div className="reviewCoverage">
          <div>
            <strong>本机历史补查{d.scope ? ' · 全部来源' : ''}</strong>
            <p>
              已查会话 {coverage.checked} · 待补查 {coverage.pending} · 仅摘要 {coverage.partial} ·
              暂不可读 {coverage.unreadable}
            </p>
            {activity.indexed != null && (
              <details>
                <summary>本机复盘索引 · {activity.indexed} 条</summary>
                <p>
                  最多保留 8,192 条或 8 MiB，每个来源最多 256 条。收录超过 180 天的依据自动清理。
                </p>
                <small>只清理可重新读取的索引。原会话、任务、手动标记和记忆快照不受影响。</small>
              </details>
            )}
            {!!coverage.partial && (
              <details>
                <summary>哪些会话只有摘要？</summary>
                {!!restricted && (
                  <p>MyAgents 自动维护、自动化、收件箱或频道 {restricted} 条 · 不提取正文。</p>
                )}
                {!!missing && (
                  <p>MyAgents 缺少可读取的本机正文 {missing} 条 · 文件恢复后自动重查。</p>
                )}
                {!!other && <p>其他仅有摘要的会话 {other} 条 · 未提取到可用于判断的公开正文。</p>}
                <small>仅有摘要或暂不可读，都不会据此判定工作完成。</small>
              </details>
            )}
            <small>
              按本机来源分批核对，
              {coverage.total_unknown
                ? '部分来源离线，总量未知'
                : coverage.pending
                  ? '待补查包括长会话的剩余部分'
                  : '当前没有排队中的补查'}
              。保留原日期，不向客户端写入。
            </small>
          </div>
          <button className="btn" disabled={d.busy} onClick={() => d.save('review-rescan', {})}>
            继续补查
          </button>
        </div>
      )}
      {showReview && (
        <>
          <p className="reviewHint">
            {d.data.review?.as_of && '历史基准 ' + d.data.review.as_of + ' · '}
            按工作事项合并。点击标题查看依据，已完成只指所列阶段。
          </p>
          {groups.map(
            ({ name, items }) =>
              items.length > 0 && (
                <section className="reviewGroup" key={name}>
                  <div className="resumePendingHead">
                    <h2>
                      {name} <small>{items.length}</small>
                    </h2>
                  </div>
                  <Entries items={items} />
                </section>
              ),
          )}
          {retired.length > 0 && (
            <details className="reviewReceipts">
              <summary>已取消、停止或暂缓 {retired.length} 条</summary>
              {retired.map((t) => (
                <p key={t.id}>
                  {time(t.retired!.event.at)} · {t.retired!.reason} · {t.title}{' '}
                  <button className="textBtn" onClick={() => d.mark(t, 'todo')}>
                    恢复为待办
                  </button>
                </p>
              ))}
            </details>
          )}
          {closures.length > 0 && (
            <details className="reviewReceipts">
              <summary>记忆里已结束的步骤 {closures.length} 条</summary>
              {closures.map(({ step, date, reason }, i) => (
                <p key={i}>
                  {date} · {step.title} · {reason}
                  {step.memory && (
                    <button
                      className="textBtn"
                      onClick={() =>
                        d.open({ type: 'memory', id: step.memory!.id, ref: step.memory })
                      }
                    >
                      查看依据
                    </button>
                  )}
                </p>
              ))}
            </details>
          )}
          {receipts.length > 0 && (
            <details className="reviewReceipts">
              <summary>有完成回执的原始请求 {receipts.length} 条</summary>
              <p className="reviewHint">
                同一阶段可能对应多条请求或多个客户端的记录。这里按原始记录列出，未重复计入阶段数。
              </p>
              <Entries items={receipts} />
            </details>
          )}
        </>
      )}
      {checked.size > 0 && (
        <details className="reviewReceipts">
          <summary>已有对应交付和核验记录 · {checked.size} 条</summary>
          <p>同一轮的执行端报告了结果和核验。原任务状态保留，仍可查看或纠正。</p>
          <Entries items={[...checked]} />
        </details>
      )}
      {showPending && (
        <section className="resumePending" aria-labelledby="resumePendingTitle">
          <div className="resumePendingHead">
            <h2 id="resumePendingTitle">
              待确认 <small>{requests.length}</small>
            </h2>
            <span>这些请求缺少明确的进度记录，无需逐条确认。可随时更改状态或隐藏。</span>
          </div>
          <Entries items={grouped.heads} related={grouped.related} />
        </section>
      )}
      {!list.length && !showPending && !showReview && !older.length && !checked.size && (
        <section className="box">
          <Empty title="这里暂时没有匹配的事项">
            从任务详情暂存进度，或先查看待确认的会话请求。
          </Empty>
        </section>
      )}
    </>
  )
}
