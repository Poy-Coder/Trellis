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
import { AgentSelect, Title, Logo, Tabs, Empty, Filter } from './common'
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
          {t.missing || t.status === 'done' ? '移除记录' : '恢复跟进'}时，将备注和文件路径存入本机记忆库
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

function Entry({ t }: { t: Task }) {
  const d = useDesk(),
    id = d.taskAgent(t),
    origin = d.taskSessions(t),
    s = origin.length === 1 ? origin[0] : undefined
  const pause = t.pause
  const context = t.summary && t.summary !== t.title
    ? (t.found && s?.topic ? '原会话 · ' : '') + t.summary
    : ''
  const summary =
    t.found?.agent === 'codex' && codexSignals.has(t.found.source)
      ? [!t.localState && t.found.source, context].filter(Boolean).join(' · ')
      : context || s?.detail
  return (
    <article className="resumeEntry">
      <div className="line">
        <Logo id={id} size={21} />
        <strong>{d.agentName(id)}</strong>
        <span className={'resumeState ' + (due(t) ? 'now' : pause ? 'later' : '')}>
          {t.missing
            ? '原任务暂不可用'
            : t.status === 'done'
              ? '已完成'
              : due(t)
                ? '到期接续'
                : pause
                  ? '已暂存'
                  : t.blocked
                    ? '受阻'
                    : lanes[t.status]}
        </span>
        <span className="spacer" />
        <time title={time(t.updated_at)}>
          {pause ? '暂存于 ' + age(pause.at) : age(t.updated_at) + '更新'}
        </time>
      </div>
      <button
        className="resumeTitle"
        onClick={() => d.open({ type: t.missing ? 'pause' : 'task', id: t.id })}
      >
        {t.title}
      </button>
      <p className="resumeNote">
        {pause?.note || t.blocked_reason || t.next_action || summary || '还没有接续备注'}
      </p>
      {pause?.resume && (
        <div className="resumeDay">
          <CalendarClock size={14} />
          {pause.resume} 继续
        </div>
      )}
      <div className="resumeOps">
        <button className="textBtn" onClick={() => d.open({ type: 'pause', id: t.id })}>
          <Pause size={13} />
          {pause ? '接续记录' : '暂存进度'}
        </button>
        {s && (
          <button className="textBtn" onClick={() => d.open({ ...sessionPanel(s), type: 'locate' })}>
            原会话
            <ArrowUpRight size={13} />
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

function Entries({ items }: { items: Task[] }) {
  return (
    <div className="resumeGrid">
      {items.map((t) => (
        <Entry key={t.id} t={t} />
      ))}
    </div>
  )
}

export function Resume() {
  const d = useDesk()
  const [tab, setTab] = useState('all'),
    [q, setQ] = useState('')
  const filter = (t: Task) => d.inAgent(t, d.scope) && (d.taskMatch(t, q) || matches(q, t.pause?.note))
  const saved = d.paused.filter(filter)
  const open = d.recent.filter((t) => !t.pause && t.status !== 'done' && filter(t))
  const current = open.filter((t) => t.status !== 'unsure')
  const pending = open.filter((t) => t.status === 'unsure')
  const stale = current.filter((t) => Date.now() - Date.parse(t.updated_at) >= 3 * 86400000)
  const primary: Record<string, Task[]> = { all: [...saved, ...current], saved, current, stale }
  const list = primary[tab] || []
  const showPending = (tab === 'all' || tab === 'pending') && pending.length > 0
  return (
    <>
      <Title title="继续工作" sub="跨会话找回文章、报表和未完工作。暂存后可记录下一步和提醒日期。">
        <AgentSelect />
      </Title>
      <div className="resumeFilter">
        <Tabs
          active={tab}
          set={setTab}
          items={{
            all: '全部 ' + (saved.length + open.length),
            saved: '已暂存 ' + saved.length,
            current: '跟进中 ' + current.length,
            stale: '3 天未更新 ' + stale.length,
            pending: '待确认 ' + pending.length,
          }}
        />
        <Filter q={q} set={setQ} placeholder="搜索标题或接续备注" />
      </div>
      {list.length > 0 && <Entries items={list} />}
      {showPending && (
        <section className="resumePending" aria-labelledby="resumePendingTitle">
          <div className="resumePendingHead">
            <h2 id="resumePendingTitle">
              待确认 <small>{pending.length}</small>
            </h2>
            <span>这些请求还没有明确进度，点击标题可以标记状态。</span>
          </div>
          <Entries items={pending} />
        </section>
      )}
      {!list.length && !showPending && (
        <section className="box">
          <Empty title="这里暂时没有匹配的事项">从任务详情暂存进度，或先查看待确认的会话请求。</Empty>
        </section>
      )}
    </>
  )
}
