import { useEffect, useState } from 'react'
import { upkeepArtifacts, type Snapshot } from './artifacts'
import { ProjectCapabilities } from './capabilities'
import {
  Archive,
  ArrowRight,
  CalendarClock,
  ChevronRight,
  CircleCheck,
  Clock3,
  Cpu,
  FolderKanban,
  Globe,
  Layers3,
  Pause,
  Pencil,
  Play,
  Plus,
  Server,
  ShieldCheck,
  Wrench,
} from 'lucide-react'
import { AgentSelect, Empty, Filter, Logo, Section, Tabs, Title } from './common'
import { TaskStatus } from './taskStatus'
import { age, matches, request, time, type Panel, useDesk } from './store'
import {
  assess,
  upkeepRefs,
  credential,
  kinds,
  sourceKinds,
  sameRef,
  localDay,
  type Upkeep,
  type UpkeepRef,
  type Evidence,
} from './upkeepModel'
import './upkeep.css'

const icons = {
  server: Server,
  site: Globe,
  service: Layers3,
  process: Cpu,
  project: FolderKanban,
  other: Wrench,
}
function sortByAttention(a: ReturnType<typeof assess>, b: ReturnType<typeof assess>) {
  return (
    Number(b.flag) - Number(a.flag) ||
    Number(b.late) - Number(a.late) ||
    Number(!!b.issue) - Number(!!a.issue) ||
    (a.due || '9999').localeCompare(b.due || '9999')
  )
}
function Glyph({ u }: { u: Upkeep }) {
  const Icon = icons[u.kind]
  return (
    <span className={'upGlyph up-' + u.kind}>
      <Icon size={19} />
    </span>
  )
}
export function UpkeepOverview() {
  const d = useDesk()
  const rows = d.upkeep
    .filter((u) => u.state === 'active')
    .map((u) => ({ u, info: assess(d, u) }))
    .sort(
      (a, b) =>
        sortByAttention(a.info, b.info) || Number(!!a.u.suggested) - Number(!!b.u.suggested),
    )
  if (!rows.length) return null
  return (
    <section className="box upSummary">
      <Section title="长期维护" count={rows.length} action={() => d.go('upkeep')} />
      {rows.slice(0, 3).map(({ u, info }) => (
        <button key={u.id} onClick={() => d.open({ type: 'upkeep', id: u.id })}>
          <Glyph u={u} />
          <span className="grow ellipsis">{u.title}</span>
          <small className={info.flag ? 'upUrgent' : ''}>{info.status}</small>
          <ChevronRight size={14} />
        </button>
      ))}
    </section>
  )
}
export function UpkeepAction({ link }: { link: UpkeepRef }) {
  const d = useDesk()
  const entry = d.upkeep.find(
    (u) => u.state !== 'ignored' && upkeepRefs(u).some((r) => sameRef(r, link)),
  )
  return (
    <button
      className="btn"
      onClick={() =>
        d.open(entry ? { type: 'upkeep', id: entry.id } : { type: 'upkeepEdit', ref: link })
      }
    >
      <Wrench size={15} />
      {entry ? '查看维护项' : '纳入长期维护'}
    </button>
  )
}
function Badge({ u, info }: { u: Upkeep; info: ReturnType<typeof assess> }) {
  return (
    <span className={'upBadge ' + (info.flag ? 'urgent' : u.suggested ? 'hinted' : u.state)}>
      {info.status}
    </span>
  )
}
function Card({
  u,
  info,
  reset,
}: {
  u: Upkeep
  info: ReturnType<typeof assess>
  reset: () => void
}) {
  const d = useDesk()
  const { links, issue, latest, due, late, missing } = info
  const show = () => d.open({ type: 'upkeep', id: u.id })
  const hint = issue
    ? issue.title + ' · ' + issue.caption
    : missing
      ? '部分关联记录暂时不可用'
      : u.history[0]?.note || u.note || '还没有维护备注'
  return (
    <article className="box upCard">
      <div className="upLine">
        <Glyph u={u} />
        <span>{kinds[u.kind]}</span>
        <span className="spacer" />
        <Badge u={u} info={info} />
      </div>
      <button className="upTitle" onClick={show}>
        {u.title}
      </button>
      <div className="upBy">
        <Logo id={u.agent} size={16} />
        <span className="ellipsis">
          {[u.owner, u.agent ? d.agentName(u.agent) : ''].filter(Boolean).join(' · ') ||
            '负责人待定'}
        </span>
      </div>
      <p className={'upNote ' + (issue ? 'upUrgent' : '')} title={hint}>
        {hint}
      </p>
      {u.suggested ? (
        <div className="upWhen">
          <Clock3 size={14} />
          {latest?.at ? latest.caption.split(' · ')[0] + ' · ' + age(latest.at) : '待核对来源'}
        </div>
      ) : (
        <div className={'upWhen ' + (late ? 'upUrgent' : '')}>
          <CalendarClock size={14} />
          {u.state !== 'active'
            ? '提醒已关闭'
            : due
              ? u.last
                ? '下次复核 ' + due
                : '等待首次复核'
              : u.last
                ? '上次复核 ' + u.last
                : '未设复核周期'}
        </div>
      )}
      <div className="upBottom">
        {links.length ? (
          <button className="upRefs" onClick={show}>
            {links.length} 条关联
            <ChevronRight size={13} />
          </button>
        ) : (
          <button className="upRefs" onClick={() => d.open({ type: 'upkeepEdit', id: u.id })}>
            关联记录
            <ChevronRight size={13} />
          </button>
        )}
        <span className="spacer" />
        {u.suggested ? (
          <button className="textBtn" onClick={() => d.open({ type: 'upkeepEdit', id: u.id })}>
            纳入维护
          </button>
        ) : u.state === 'ignored' ? (
          <button
            className="textBtn"
            disabled={d.busy}
            onClick={() =>
              d.save(
                'upkeep',
                { action: 'restore', id: u.id, updated: u.updated },
                '已取消忽略',
                reset,
              )
            }
          >
            恢复建议
          </button>
        ) : (
          <button className="textBtn" onClick={show}>
            {late ? '去复核' : '查看详情'}
            <ArrowRight size={13} />
          </button>
        )}
      </div>
    </article>
  )
}

export function UpkeepPage() {
  const d = useDesk()
  const [q, setQ] = useState(''),
    [tab, setTab] = useState('open'),
    [kind, setKind] = useState('')
  const rows = d.upkeep
    .filter(
      (u) =>
        (!d.scope || u.agent === d.scope || upkeepRefs(u).some((r) => r.agent === d.scope)) &&
        (!kind || u.kind === kind),
    )
    .map((u) => ({ u, info: assess(d, u) }))
    .filter(({ u, info }) =>
      matches(
        q,
        u.title,
        u.owner,
        u.note,
        d.agentName(u.agent),
        kinds[u.kind],
        ...info.links.map((l) => l.title),
        ...u.history.map((l) => l.note),
      ),
    )
    .sort((a, b) => sortByAttention(a.info, b.info))
  const active = rows.filter((r) => r.u.state === 'active')
  const saved = active.filter((r) => !r.u.suggested),
    suggested = active.filter((r) => r.u.suggested)
  const urgent = active.filter((r) => r.info.flag)
  const paused = rows.filter((r) => r.u.state === 'paused'),
    archived = rows.filter((r) => r.u.state === 'archived'),
    ignored = rows.filter((r) => r.u.state === 'ignored')
  function reset() {
    setTab('open')
    setQ('')
    setKind('')
  }
  const group = (title: string, list: typeof rows) =>
    list.length ? (
      <section className="upGroup">
        <h2>
          {title}
          <small>{list.length}</small>
        </h2>
        <div className="upGrid">
          {list.map((r) => (
            <Card key={r.u.id} {...r} reset={reset} />
          ))}
        </div>
      </section>
    ) : null
  const list =
    tab === 'open'
      ? active
      : tab === 'flag'
        ? urgent
        : tab === 'paused'
          ? paused
          : tab === 'archive'
            ? archived
            : tab === 'ignore'
              ? ignored
              : saved
  return (
    <div className="upRoot">
      <Title
        title="长期维护"
        sub="按维护对象归集项目、会话、任务、计划和记忆。这里显示记录与复核提醒，不探测实时运行状态。"
      >
        <AgentSelect />
        <button
          className="btn primary"
          onClick={() => {
            reset()
            d.open({ type: 'upkeepEdit' })
          }}
        >
          <Plus size={15} />
          新增维护项
        </button>
      </Title>
      <div className="upFilters">
        <Tabs
          items={{
            open: '概览 ' + active.length,
            flag: '需关注 ' + urgent.length,
            paused: '已暂停 ' + paused.length,
            archive: '已归档 ' + archived.length,
            ...(ignored.length || tab === 'ignore' ? { ignore: '已忽略' } : {}),
          }}
          active={tab}
          set={setTab}
        />
        <div className="upFind">
          <select value={kind} aria-label="维护类型" onChange={(e) => setKind(e.target.value)}>
            <option value="">全部类型</option>
            {Object.entries(kinds).map(([v, t]) => (
              <option key={v} value={v}>
                {t}
              </option>
            ))}
          </select>
          <Filter q={q} set={setQ} placeholder="搜索名称、负责人或关联记录" />
        </div>
      </div>
      {tab === 'open' ? (
        <>
          {group('正在跟进', saved)}
          {group('待确认的维护建议', suggested)}
        </>
      ) : (
        group(
          (
            { flag: '需要关注', paused: '已暂停', archive: '已归档', ignore: '已忽略' } as Record<
              string,
              string
            >
          )[tab],
          list,
        )
      )}
      {!list.length && (
        <section className="box upEmpty">
          <Empty title={tab === 'flag' ? '当前没有需要关注的维护项' : '暂无匹配的维护项'}>
            {tab === 'open' && !q && !kind ? (
              '可从任务和会话详情纳入长期维护，或点击上方新增维护项。'
            ) : (
              <button className="textBtn" onClick={reset}>
                回到概览
              </button>
            )}
          </Empty>
        </section>
      )}
    </div>
  )
}

function LinkRow({ e }: { e: Evidence }) {
  const d = useDesk()
  const label = (
    <>
      <span className="upType">{sourceKinds[e.ref.kind]}</span>
      <span className="grow">
        <strong className="ellipsis">{e.title}</strong>
        <span className={'upCaption ' + (e.issue ? 'upUrgent' : '')}>
          {e.caption}
          {e.at ? ' · ' + time(e.at) : ''}
        </span>
      </span>
    </>
  )
  if (e.children)
    return (
      <details className="upProject">
        <summary className="upLink">
          {label}
          <ChevronRight size={14} />
        </summary>
        {e.children.map((t) => (
          <div key={t.id} className="upTask">
            <button className="option" onClick={() => d.open({ type: 'task', id: t.id })}>
              <span className="grow ellipsis">{t.title}</span>
              <ChevronRight size={14} />
            </button>
            <TaskStatus t={t} compact />
          </div>
        ))}
      </details>
    )
  const linked = e.panel?.type === 'task' && d.recent.find((t) => t.id === e.ref.id)
  const link = (
    <button
      className="upLink"
      data-kind={e.ref.kind}
      disabled={!e.panel}
      onClick={() => e.panel && d.open(e.panel)}
    >
      {label}
      {e.panel && <ChevronRight size={14} />}
    </button>
  )
  return linked ? (
    <div className="upTask">
      {link}
      <TaskStatus t={linked} compact />
    </div>
  ) : (
    link
  )
}
function UpkeepFiles({ u }: { u: Upkeep }) {
  const d = useDesk()
  const [snapshot, setSnapshot] = useState<Snapshot | null>()
  const refs = JSON.stringify(upkeepRefs(u).map((r) => [r.kind, r.id, r.agent]))
  useEffect(() => {
    let live = true
    request<Snapshot>('artifacts', {})
      .then((data) => {
        if (live) setSnapshot(Array.isArray(data.items) ? data : null)
      })
      .catch(() => {
        if (live) setSnapshot(null)
      })
    return () => {
      live = false
    }
  }, [u.id, refs, d.data.rev])
  const rows = snapshot && upkeepArtifacts(snapshot.items, d, u)
  return (
    <div className="group">
      <Section title="关联产物" count={rows?.length} />
      <p className="upFootnote">
        {rows
          ? rows.length
            ? rows
                .slice(0, 3)
                .map((r) => r.name)
                .join(' · ')
            : '暂未找到可核实的关联文件。'
          : snapshot === null
            ? '暂时无法核对文件。'
            : '正在核对关联记录中的文件…'}
      </p>
      {snapshot?.truncated && (
        <p className="upFootnote">部分记录达到读取上限，仅显示本次核实的文件。</p>
      )}
      <button className="textBtn" onClick={() => d.go('artifacts', '', { upkeep: u.id })}>
        查看关联产物
        <ChevronRight size={14} />
      </button>
    </div>
  )
}

export function UpkeepDetail({ p }: { p: Panel }) {
  const d = useDesk()
  const u = d.upkeep.find((u) => u.id === p.id)
  const [checking, setChecking] = useState(false)
  const [date, setDate] = useState(localDay()),
    [note, setNote] = useState('')
  if (!u) return <Empty title="维护项暂不可用" />
  const { id, updated } = u
  const info = assess(d, u)
  const change = (state: Upkeep['state'], msg: string) =>
    d.save(
      'upkeep',
      { ...u, automatic: undefined, action: 'save', state },
      msg,
      state === 'ignored' ? d.back : undefined,
    )
  const active = u.state === 'active',
    suggested = !!u.suggested
  const edit = () => d.open({ type: 'upkeepEdit', id })
  const invalid = !date || date > localDay() || !!(u.last && date < u.last)
  const privateNote = credential.test(note)
  return (
    <>
      <div className="upLine">
        <Glyph u={u} />
        {kinds[u.kind]}
        <span className="spacer" />
        <Badge u={u} info={info} />
      </div>
      <h3>{u.title}</h3>
      <p className="upFull">{u.note || '还没有维护备注'}</p>
      {active && !suggested && u.kind === 'project' && <ProjectCapabilities upkeep={u} />}
      <dl>
        <dt>负责人</dt>
        <dd>
          {u.owner || '待定'}
          {suggested && u.owner ? '（按记忆推测）' : ''}
        </dd>
        <dt>来源</dt>
        <dd>{u.agent ? d.agentName(u.agent) : '本机记录'}</dd>
        {!suggested && (
          <>
            <dt>上次复核</dt>
            <dd>{u.last || '未记录'}</dd>
            <dt>复核周期</dt>
            <dd>{u.days ? '每 ' + u.days + ' 天' : '不提醒'}</dd>
            {!!info.due && (
              <>
                <dt>下次复核</dt>
                <dd className={info.late ? 'upUrgent' : ''}>
                  {info.due}
                  {!u.last ? ' · 首次复核' : ''}
                </dd>
              </>
            )}
          </>
        )}
      </dl>
      {!!u.aliases?.length && <p>项目别名 · {u.aliases.join('、')}</p>}
      {u.inferred && (
        <div className="upInfo">
          <ShieldCheck size={16} />
          根据本人要求自动纳入。固定后可设置复核周期，也可以撤销本次判断。
        </div>
      )}
      {suggested && (
        <div className="upInfo">
          <ShieldCheck size={16} />
          这是从本机记录中识别的建议。请核对负责人和关联记录，保存后才会开启跟进。
        </div>
      )}
      {checking ? (
        <form
          className="upReview"
          onSubmit={(e) => {
            e.preventDefault()
            if (invalid || privateNote || d.busy) return
            d.save(
              'upkeep',
              { action: 'check', id, updated, date, note: note.trim() },
              '复核已记录',
              () => {
                setChecking(false)
                setNote('')
              },
            )
          }}
        >
          <label>
            复核日期
            <input
              type="date"
              value={date}
              min={u.last || undefined}
              max={localDay()}
              required
              onChange={(e) => setDate(e.target.value)}
            />
          </label>
          <label>
            复核记录
            <textarea
              aria-label="复核记录"
              placeholder="刚确认了什么？还需要后续跟进什么？"
              rows={3}
              maxLength={1200}
              value={note}
              onChange={(e) => setNote(e.target.value)}
            />
          </label>
          {privateNote && <small className="upUrgent">请移除可能的凭据。</small>}
          <div className="upLine">
            <button className="btn" type="button" onClick={() => setChecking(false)}>
              取消
            </button>
            <button className="btn primary" disabled={invalid || privateNote || d.busy}>
              <CircleCheck size={15} />
              确认复核
            </button>
          </div>
        </form>
      ) : (
        <div className="statusActions">
          {u.inferred ? (
            <>
              <button className="btn primary" onClick={edit}>
                固定并编辑
              </button>
              <button
                className="btn"
                disabled={d.busy}
                onClick={() => change('ignored', '自动归类已撤销，可在已忽略中恢复')}
              >
                撤销自动归类
              </button>
            </>
          ) : suggested ? (
            <>
              <button className="btn primary" onClick={edit}>
                纳入维护
              </button>
              <button
                className="btn"
                disabled={d.busy}
                onClick={() => change('ignored', '建议已忽略，可在已忽略中恢复')}
              >
                忽略
              </button>
            </>
          ) : u.state === 'ignored' ? (
            <button
              className="btn"
              onClick={() =>
                d.save('upkeep', { action: 'restore', id, updated }, '已取消忽略', d.back)
              }
            >
              恢复建议
            </button>
          ) : (
            <>
              {active ? (
                <button
                  className="btn primary"
                  onClick={() => {
                    setDate(localDay())
                    setChecking(true)
                  }}
                >
                  <CircleCheck size={15} />
                  记录复核
                </button>
              ) : (
                <button
                  className="btn primary"
                  disabled={d.busy}
                  onClick={() => change('active', '已恢复跟进')}
                >
                  <Play size={14} />
                  恢复跟进
                </button>
              )}
              <button className="btn" onClick={edit}>
                <Pencil size={14} />
                编辑
              </button>
              {active && (
                <button
                  className="btn"
                  disabled={d.busy}
                  onClick={() => change('paused', '已暂停提醒')}
                >
                  <Pause size={14} />
                  暂停跟进
                </button>
              )}
              {u.state !== 'archived' && (
                <button
                  className="btn"
                  disabled={d.busy}
                  onClick={() => change('archived', '已归档，可恢复跟进')}
                >
                  <Archive size={14} />
                  归档
                </button>
              )}
            </>
          )}
        </div>
      )}
      <p className="upFootnote">仅在 Trellis 本机记录。不会访问服务器、启停进程或修改原计划。</p>
      {active && u.refs.length > 0 && <UpkeepFiles u={u} />}
      <div className="group">
        <Section title="关联记录" count={u.refs.length} />
        {info.links.slice(0, u.refs.length).map((e, i) => (
          <LinkRow key={i} e={e} />
        ))}
        {!!u.automatic?.length && (
          <>
            <Section title="自动关联" count={u.automatic.length} />
            <p className="upFootnote">随本机记录更新，按项目、会话和任务的来源匹配。</p>
            {info.links
              .slice(u.refs.length)
              .sort((a, b) => (b.at || '').localeCompare(a.at || ''))
              .map((e, i) => (
                <LinkRow key={i} e={e} />
              ))}
          </>
        )}
        {!info.links.length && <p>编辑维护项可关联项目、任务、计划、会话和记忆。</p>}
      </div>
      {u.history.length > 0 && (
        <div className="group">
          <Section title="复核历史" count={u.history.length} />
          {u.history.map((v, i) => (
            <div key={i} className="upHistory">
              <time>{v.date}</time>
              <p>{v.note || '已人工复核'}</p>
            </div>
          ))}
        </div>
      )}
    </>
  )
}
