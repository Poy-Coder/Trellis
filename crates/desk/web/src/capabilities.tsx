import { useState } from 'react'
import {
  ArrowRight,
  Blocks,
  BookOpenText,
  Boxes,
  CalendarClock,
  ChevronRight,
  CircleAlert,
  Layers3,
  Link2,
  Pin,
  Plug,
  RefreshCw,
  ShieldCheck,
  Sparkles,
  Timer,
  Workflow,
  X,
} from 'lucide-react'
import { useDesk, age, time, copy, type Task, type Desk } from './store'
import { Logo, Empty, Filter, Title, Section, Tabs } from './common'
import { digest } from './projectLinks'
import { localDay, type Upkeep } from './upkeepModel'
import {
  kinds,
  modes,
  actions,
  suggestions,
  dismissPhase,
  feedbackFor,
  withFeedback,
  matchesCapability,
  type Capability,
  type Preference,
} from './capabilityModel'
import { SourceSettings } from './capabilitySettings'
import { Dispatch, OrderHistory } from './capabilityOrders'
import { ContextImpact, EventList } from './capabilityUsage'
import { WorkMethods } from './workMethods'
import './capabilities.css'

const icons = { skill: Layers3, plugin: Boxes, mcp: Plug, rule: BookOpenText, hook: Workflow }
const fields = { skill: '技能', plugin: '插件', mcp: 'MCP 服务', rule: '指令', hook: 'Hooks' }
const name = (d: Desk, id: string) =>
  d.projects.threads.get(id)?.name ||
  d.upkeep.find((u) => digest('maintained', u.id) === id)?.title ||
  '原项目'
const toggle = (list: string[] | undefined, id: string) =>
  list?.includes(id) ? list.filter((k) => k !== id) : [...(list || []), id]
const save = (d: Desk, e: Capability, update: Preference, msg = '已更新本机偏好') =>
  d.save('capability-rule', { id: e.id, expected: e.rule, rule: { ...e.rule, ...update } }, msg)
const show = (d: Desk, e: { id: string }, task?: string) =>
  d.open({ type: 'capability', id: e.id, task })

function Icon({ e }: { e: Capability }) {
  const Glyph = icons[e.kind]
  return (
    <span className={'capIcon ' + e.kind}>
      <Glyph size={18} />
    </span>
  )
}
function Status({ e }: { e: Capability }) {
  const label = e.stale
    ? '上次记录'
    : e.review
      ? e.problems[0]
      : e.mode === 'cache'
        ? '仅缓存'
        : e.rule.mute
          ? '已静音'
          : e.protected
            ? '已保留'
            : modes[e.mode]
  return (
    <span className={'capState ' + (e.review || e.stale ? 'review' : e.protected ? 'keep' : '')}>
      {label}
    </span>
  )
}

function MissingAlias({ rows, q, done }: { rows: Capability[]; q: string; done: () => void }) {
  const d = useDesk(),
    [id, setId] = useState('')
  const target = rows.find((e) => e.id === id)
  const alias = [target?.rule.aliases, q.trim()].filter(Boolean).join('、')
  return (
    <details className="capAlias">
      <summary>把这个叫法关联到已有能力</summary>
      <p className="capFoot">确认后，「{q.trim()}」会作为本机别名用于搜索和任务推荐。</p>
      <div className="capFlex">
        <select aria-label="别名对应的能力" value={id} onChange={(ev) => setId(ev.target.value)}>
          <option value="">选择一项能力…</option>
          {rows.map((e) => (
            <option key={e.id} value={e.id}>
              {d.agentName(e.agent)} · {e.name} · {e.origin}
            </option>
          ))}
        </select>
        <button
          disabled={d.busy || !target || alias.length > 180}
          className="btn"
          onClick={async () => {
            if (target && (await save(d, target, { aliases: alias }, '已在本机保存别名'))) done()
          }}
        >
          保存这个叫法
        </button>
      </div>
      {alias.length > 180 && <p>已有别名过长，可以在详情整理后再试。</p>}
    </details>
  )
}
function Listing({ agent }: { agent: string }) {
  const d = useDesk()
  const [q, setQ] = useState(''),
    [kind, setKind] = useState(''),
    [showing, setShowing] = useState('main'),
    [limit, setLimit] = useState(50)
  const list = d.capabilities.inventory.filter((e) => !agent || e.agent === agent)
  const visible = list.filter((e) => e.mode !== 'cache')
  const needs = visible.filter((e) => e.review)
  const saved = visible.filter((e) => e.protected)
  const caches = list.length - visible.length
  const options = [
    { value: 'main', count: visible.length, label: '能力清单', icon: Blocks },
    { value: 'review', count: needs.length, label: '需要复核', icon: CircleAlert },
    { value: 'keep', count: saved.length, label: '已保留', icon: ShieldCheck },
    {
      value: 'week',
      count: visible.filter((e) => e.fresh).length,
      label: '近 7 天变化',
      icon: CalendarClock,
    },
    { value: 'cache', count: caches, label: '仅缓存', icon: Boxes },
  ]
  const rows = (
    showing === 'cache'
      ? list.filter((e) => e.mode === 'cache')
      : showing === 'review'
        ? needs
        : showing === 'keep'
          ? saved
          : showing === 'week'
            ? visible.filter((e) => e.fresh)
            : visible
  )
    .filter((e) => (!kind || kind === e.kind) && matchesCapability(e, q))
    .sort(
      (a, b) =>
        Number(b.review) - Number(a.review) ||
        Number(!!b.fault) - Number(!!a.fault) ||
        Number(!!b.last) - Number(!!a.last) ||
        (b.last?.at || b.changed || '').localeCompare(a.last?.at || a.changed || '') ||
        a.name.localeCompare(b.name, 'zh-CN'),
    )
  return (
    <>
      <div className="capCounts">
        {options.map(({ value, count, label, icon: Glyph }) => (
          <button
            key={value}
            className={'box capCount ' + value}
            aria-pressed={showing === value}
            onClick={() => {
              setShowing(value)
              setLimit(50)
            }}
          >
            <Glyph size={17} />
            <span>{label}</span>
            <strong>{count}</strong>
          </button>
        ))}
      </div>
      <section className="box capList">
        <div className="filters">
          <Filter placeholder="按用途、名称、别名或来源找能力" q={q} set={setQ} />
          <select aria-label="能力类型" value={kind} onChange={(e) => setKind(e.target.value)}>
            <option value="">全部类型</option>
            {Object.entries(fields).map(([k, v]) => (
              <option value={k} key={k}>
                {v}
              </option>
            ))}
          </select>
          <span className="spacer" />
          <small>{rows.length} 项</small>
        </div>
        {showing !== 'main' && (
          <p className="capNote">
            {
              (
                {
                  cache: '缓存目录中的副本未确认已启用，默认不参与推荐。',
                  review: '同名项可在详情逐一比对。仅阻碍工作的已知故障和到期复核会进入待处理。',
                  keep: '手动保留、项目优先、任务依赖和定期工作使用的能力均受保护。',
                  week: '最近一周首次发现、版本更新、入口文件或开关变化的能力。',
                } as Record<string, string>
              )[showing]
            }
          </p>
        )}
        {rows.length > 0 && (
          <div className="capRow capHeader">
            <span>名称与用途</span>
            <span>客户端与范围</span>
            <span>最近调用</span>
            <span>状态</span>
            <span>交给原 Agent</span>
          </div>
        )}
        {rows.slice(0, limit).map((e) => (
          <div className="capRow" key={e.id}>
            <button className="capBrowse" onClick={() => show(d, e)}>
              <span className="capItem">
                <Icon e={e} />
                <span className="grow">
                  <strong className="ellipsis">{e.name}</strong>
                  <span className="ellipsis">
                    {kinds[e.kind]}
                    {e.version ? ' · ' + e.version : ''} · {e.description || e.origin}
                  </span>
                </span>
              </span>
              <span className="capOwner">
                <Logo id={e.agent} size={19} />
                <span className="grow">
                  <span className="ellipsis">{d.agentName(e.agent)}</span>
                  <small className="ellipsis">
                    {e.scope
                      ? name(d, e.scope)
                      : e.parent
                        ? d.capabilities.byId.get(e.parent)?.name
                        : '用户目录'}
                  </small>
                </span>
              </span>
              <span className="capUsage" title={e.last ? time(e.last.at) : ''}>
                {e.last ? age(e.last.at) : '未知'}
                <small>
                  {e.last
                    ? actions[e.last.action]
                    : e.read
                      ? '有读取记录'
                      : e.visible
                        ? '曾在开场列出'
                        : '缺少调用记录'}
                </small>
              </span>
              <Status e={e} />
            </button>
            <Dispatch compact e={e} />
          </div>
        ))}
        {limit < rows.length && (
          <button className="more" onClick={() => setLimit(limit + 50)}>
            再看 50 项
          </button>
        )}
        {!rows.length && (
          <Empty
            success={showing === 'review'}
            title={showing === 'review' ? '当前没有匹配的复核项' : '没有匹配的能力'}
          >
            {!list.length ? '等待盘点，或在读取来源中核对读取范围。' : '试试其他用途或范围。'}
          </Empty>
        )}
        {!rows.length &&
          showing === 'main' &&
          !!visible.length &&
          q.trim().length >= 2 &&
          q.length <= 60 && <MissingAlias rows={visible} q={q} done={() => setKind('')} />}
      </section>
      <p className="capFoot">
        按来源分别统计。同一插件与其包含的技能各有记录。未观察到调用时保留为未知。
      </p>
    </>
  )
}
export function CapabilitiesPage() {
  const d = useDesk(),
    [view, setView] = useState('list'),
    [agent, setAgent] = useState(d.scope)
  const sources = d.capabilities.sources
  const ids = [
    ...new Set([...sources.map((r) => r.agent), ...d.capabilities.inventory.map((e) => e.agent)]),
  ]
  const pending = [...d.capabilities.activeOrders.values()].filter(
    (o) => !agent || o.target.agent === agent,
  ).length
  const errors = sources.filter((s) => s.error)
  const at = sources
    .map((s) => s.at)
    .sort()
    .at(-1)
  return (
    <div className="capPage">
      <Title
        title="技能与插件"
        sub={
          view === 'methods'
            ? '工作方法 · 仅限接入本机中枢的 Agent'
            : at
              ? '上次核对 ' + time(at) + ' · 本机记录'
              : '正在等待首次本机盘点'
        }
      >
        {view !== 'methods' && (
          <>
            <select
              aria-label="按 Agent 查看能力"
              value={agent}
              onChange={(e) => setAgent(e.target.value)}
            >
              <option value="">全部 Agent</option>
              {ids.map((id) => (
                <option key={id} value={id}>
                  {d.agentName(id)}
                </option>
              ))}
            </select>
            <button
              className="btn"
              disabled={d.busy}
              onClick={() =>
                d.save(
                  'capability-scan',
                  {},
                  d.h.server.demo ? '演示数据已刷新' : '已重新核对本机来源',
                )
              }
            >
              <RefreshCw size={15} className={d.busy ? 'spin' : ''} />
              重新盘点
            </button>
          </>
        )}
      </Title>
      <div className="capViews">
        <Tabs
          items={{
            list: '能力清单',
            usage: '上下文影响',
            orders: '处理记录' + (pending ? ' · ' + pending : ''),
            methods: '工作方法 · 实验',
            settings: '读取来源',
          }}
          active={view}
          set={setView}
        />
        {view !== 'methods' && !!errors.length && (
          <button
            className="warning"
            onClick={() => {
              setAgent('')
              setView('settings')
            }}
          >
            <CircleAlert size={15} />
            {errors.length} 个来源暂不可读
          </button>
        )}
      </div>
      {view === 'list' ? (
        <Listing agent={agent} />
      ) : view === 'usage' ? (
        <ContextImpact key={agent} agent={agent} />
      ) : view === 'orders' ? (
        <OrderHistory agent={agent} />
      ) : view === 'methods' ? (
        <WorkMethods />
      ) : (
        <SourceSettings agent={agent} />
      )}
    </div>
  )
}
function Bindings({ e }: { e: Capability }) {
  const d = useDesk(),
    r = e.rule
  const projects = [...d.projects.threads.values()].filter(
    (p) => !p.solo && (!e.scope || e.scope === p.id),
  )
  const [query, setQuery] = useState('')
  const ids = [...new Set([...(r.projects || []), ...(r.excluded || []), ...e.contrary.keys()])]
  function prefer(id: string, off: boolean) {
    const field = off ? 'excluded' : 'projects',
      other = off ? 'projects' : 'excluded'
    void save(d, e, {
      [other]: (r[other] || []).filter((k) => k !== id),
      [field]: toggle(r[field], id),
    })
  }
  return (
    <div className="capBlock">
      <Section title="项目与任务依赖" />
      <p>设置优先或排除只影响本机建议。项目优先仍需符合任务用途。</p>
      {ids.map((id) => (
        <div className="capFlex" key={id}>
          <button className="textBtn" onClick={() => d.open({ type: 'thread', id })}>
            {name(d, id)}
          </button>
          {e.contrary.has(id) && (
            <button
              className="textBtn"
              onClick={() => d.open({ type: 'memory', id: e.contrary.get(id)!.id })}
            >
              查看停用决定
            </button>
          )}
          <span className="spacer" />
          <button
            className={'btn ' + (r.projects?.includes(id) ? 'primary' : '')}
            disabled={d.busy}
            onClick={() => prefer(id, false)}
          >
            优先
          </button>
          <button
            className={'btn ' + (r.excluded?.includes(id) ? 'primary' : '')}
            disabled={d.busy}
            onClick={() => prefer(id, true)}
          >
            排除
          </button>
        </div>
      ))}
      <div className="capFlex">
        <select
          aria-label="设为项目优先"
          disabled={d.busy}
          value=""
          onChange={(ev) => ev.target.value && prefer(ev.target.value, false)}
        >
          <option value="">选择优先使用的项目…</option>
          {projects
            .filter((p) => !r.projects?.includes(p.id))
            .map((p) => (
              <option value={p.id} key={p.id}>
                {p.name} {p.qualifier}
              </option>
            ))}
        </select>
      </div>
      {r.tasks?.map((id) => (
        <div className="capFlex" key={id}>
          <button className="textBtn" onClick={() => d.open({ type: 'task', id })}>
            {d.recent.find((t) => t.id === id)?.title || '原任务暂不可用'}
          </button>
          <button
            className="ico"
            title="解除依赖"
            onClick={() => save(d, e, { tasks: toggle(r.tasks, id) })}
          >
            <X size={14} />
          </button>
        </div>
      ))}
      {r.jobs?.map((id) => (
        <div className="capFlex" key={id}>
          <button className="textBtn" onClick={() => d.open({ type: 'job', agent: e.agent, id })}>
            {d.jobs.find((t) => t.id === id && t.agent === e.agent)?.name || '原计划暂不可用'}
          </button>
          <button
            className="ico"
            title="解除计划依赖"
            onClick={() => save(d, e, { jobs: toggle(r.jobs, id) })}
          >
            <X size={14} />
          </button>
        </div>
      ))}
      <details>
        <summary>关联具体任务或周期计划</summary>
        <input
          aria-label="查找依赖任务"
          placeholder="输入任务名称"
          value={query}
          onChange={(ev) => setQuery(ev.target.value)}
        />
        {d.recent
          .filter(
            (t) =>
              !r.tasks?.includes(t.id) &&
              ['doing', 'todo'].includes(t.status) &&
              (!d.taskAgent(t) || d.taskAgent(t) === e.agent) &&
              (!e.scope || d.projects.byTask.get(t.id)?.id === e.scope) &&
              d.taskMatch(t, query),
          )
          .slice(0, 10)
          .map((t) => (
            <button
              className="capLink"
              key={t.id}
              onClick={() => save(d, e, { tasks: toggle(r.tasks, t.id) })}
            >
              <Link2 size={14} />
              {t.title}
            </button>
          ))}
        {d.jobs
          .filter(
            (j) =>
              j.agent === e.agent &&
              j.mode === 'recurring' &&
              !r.jobs?.includes(j.id) &&
              j.name.includes(query),
          )
          .slice(0, 10)
          .map((j) => (
            <button
              className="capLink"
              key={j.id}
              onClick={() => save(d, e, { jobs: toggle(r.jobs, j.id) })}
            >
              <Timer size={14} />
              {j.name}
            </button>
          ))}
      </details>
    </div>
  )
}

export function CapabilityDetail({ id, task }: { id: string; task?: string }) {
  const d = useDesk(),
    e = d.capabilities.byId.get(id)
  const [aliases, setAliases] = useState<string>()
  if (!e)
    return (
      <div className="capDetail">
        <p>条目已离开当前范围，可核对处理记录。</p>
        <OrderHistory entry={id} />
      </div>
    )
  const r = e.rule
  const ignored = r.ignored === e.signature
  const later = r.until && r.until > localDay()
  const pause = () => {
    const due = new Date()
    due.setDate(due.getDate() + 7)
    void save(d, e, { until: localDay(due) })
  }
  const includes = (e.parent ? [d.capabilities.byId.get(e.parent)!] : e.children).filter(Boolean)
  const session = d.sessions.find((s) => s.id === e.last?.session && s.agent === e.agent)
  return (
    <div className="capDetail">
      <div className="capFlex">
        <Icon e={e} />
        {kinds[e.kind]} · {d.agentName(e.agent)}
        <span className="spacer" />
        <Status e={e} />
      </div>
      <h3>{e.name}</h3>
      <p>{e.description || '来源未提供可展示的用途说明。可添加本机别名。'}</p>
      {e.topics.length > 0 &&
        e.kind === 'skill' &&
        !e.stale &&
        !e.fault &&
        !['cache', 'disabled'].includes(e.mode) && (
          <button
            className="textBtn"
            onClick={() =>
              copy(
                '请先确认「' +
                  e.name +
                  '」适用于本次' +
                  e.topics.slice(0, 2).join('、') +
                  '工作，再按当前任务要求处理并核对结果。',
                d.toast,
              )
            }
          >
            复制使用示例
          </button>
        )}
      <div className="capFlex">
        <button
          className={'btn ' + (r.protect ? 'primary' : '')}
          aria-pressed={!!r.protect}
          disabled={d.busy}
          onClick={() => save(d, e, { protect: !r.protect })}
        >
          <Pin size={14} />
          {r.protect ? '取消保留' : '固定保留'}
        </button>
        <button className="btn" disabled={d.busy} onClick={() => save(d, e, { mute: !r.mute })}>
          {r.mute ? '恢复推荐' : '不再推荐'}
        </button>
        {task && (
          <button className="btn" onClick={() => save(d, e, { tasks: toggle(r.tasks, task) })}>
            {r.tasks?.includes(task) ? '解除任务依赖' : '设为任务依赖'}
          </button>
        )}
      </div>
      {e.stale && (
        <p className="capWarn">来源暂不可读，当前为上次记录。恢复读取前暂停推荐和调整。</p>
      )}
      {!!e.problems.length && (
        <div className="capWarn">
          <strong>{e.problems.join(' · ')}</strong>
          {e.idle && (
            <p>
              过去 60 天至少 10
              次适用会话列出，完整统计中未见调用或按需读取。可以考虑改成项目内启用或仅手动调用。
            </p>
          )}
          {!!e.duplicates.length && (
            <p>入口文件相同仍可能带有不同资源。请核对适用范围、依赖和实际选用的版本。</p>
          )}
          {!!e.fault && <p>已暂停推荐。请在客户端核对版本或依赖，之后重新盘点。</p>}
          <div className="capFlex">
            <button
              className="textBtn"
              onClick={() => save(d, e, { ignored: ignored ? '' : e.signature })}
            >
              {ignored ? '恢复本次提示' : '忽略本次提示'}
            </button>
            <button className="textBtn" onClick={later ? () => save(d, e, { until: '' }) : pause}>
              {later ? '取消推迟至 ' + r.until : '7 天后再看'}
            </button>
          </div>
        </div>
      )}
      <Dispatch key={e.id} e={e} />
      <dl>
        <dt>来源</dt>
        <dd>{e.origin}</dd>
        <dt>条目编号</dt>
        <dd>
          <button
            className="textBtn"
            onClick={() => copy(e.id, d.toast)}
            title="用于本机上报中的 ref_id"
          >
            {e.id.slice(0, 12)} · 复制编号
          </button>
        </dd>
        <dt>范围</dt>
        <dd>
          {e.scope ? name(d, e.scope) : '用户目录'} · {modes[e.mode]}
        </dd>
        {!!e.scoped.size && (
          <>
            <dt>项目开关</dt>
            <dd>
              {[...e.scoped].map(([k, v]) => (
                <div key={k}>
                  {name(d, k)} · {modes[v] || '待核对'}
                </div>
              ))}
            </dd>
          </>
        )}
        <dt>版本</dt>
        <dd>
          {e.version || '未声明'}
          {e.expires ? ' · 有效至 ' + e.expires : ''}
        </dd>
        {e.fingerprint && (
          <>
            <dt>入口指纹</dt>
            <dd>
              {e.fingerprint.slice(0, 12)}
              {e.bytes ? ' · ' + e.bytes.toLocaleString() + ' 字节' : ''}
            </dd>
          </>
        )}
        <dt>首次发现</dt>
        <dd>{time(e.first)}</dd>
        {e.changed && (
          <>
            <dt>最近变化</dt>
            <dd>
              {time(e.changed)} · {modes[e.previous] || e.previous}
            </dd>
          </>
        )}
        <dt>最近调用</dt>
        <dd>{e.last ? time(e.last.at) + ' · ' + actions[e.last.action] : '使用情况未知'}</dd>
        <dt>复核日期</dt>
        <dd>
          <input
            aria-label="能力复核日期"
            type="date"
            value={r.due || ''}
            onChange={(ev) => save(d, e, { due: ev.target.value, ignored: '' })}
          />
        </dd>
      </dl>
      {session && (
        <button
          className="capLink"
          onClick={() => d.open({ type: 'session', agent: e.agent, sid: session.id })}
        >
          <ArrowRight size={15} />
          {session.title}
        </button>
      )}
      <div className="capFlex">
        <input
          className="grow"
          aria-label="本机用途别名"
          value={aliases ?? r.aliases ?? ''}
          placeholder="用途别名，如 报送稿、正式通知"
          maxLength={180}
          onChange={(ev) => setAliases(ev.target.value)}
        />
        <button
          className="btn"
          disabled={d.busy || aliases === undefined}
          onClick={async () => {
            if (await save(d, e, { aliases })) setAliases(undefined)
          }}
        >
          保存别名
        </button>
      </div>
      {!!r.feedback?.length && (
        <div className="capBlock">
          <small>
            本机反馈 {r.feedback.length} 次 · 有用{' '}
            {r.feedback.filter((f) => f.signal === 'useful').length} 次 · 本次不适用{' '}
            {r.feedback.filter((f) => f.signal === 'skip').length} 次。反馈不计作实际调用。
          </small>
          {r.feedback.some((f) => f.signal === 'skip') && (
            <button
              className="textBtn"
              onClick={() =>
                save(d, e, { feedback: r.feedback!.filter((f) => f.signal !== 'skip') })
              }
            >
              恢复本次不适用的建议
            </button>
          )}
        </div>
      )}
      {r.dismissed?.length ? (
        <button className="textBtn" onClick={() => save(d, e, { dismissed: [] })}>
          恢复已略过的 {r.dismissed.length} 个任务阶段
        </button>
      ) : null}
      {!!e.siblings.length && (
        <div className="capBlock">
          <Section title="同名来源" count={e.siblings.length} />
          {e.siblings.map((s) => (
            <button className="capLink" key={s.id} onClick={() => show(d, s)}>
              <Logo id={s.agent} size={17} />
              <span className="grow">
                {d.agentName(s.agent)} · {s.version || modes[s.mode]} ·{' '}
                {s.fingerprint && e.fingerprint
                  ? s.fingerprint === e.fingerprint
                    ? '入口相同'
                    : '入口不同'
                  : '未比对'}
                <span className="capMeta">{s.origin}</span>
              </span>
              <ChevronRight size={15} />
            </button>
          ))}
        </div>
      )}
      {!!includes.length && (
        <div className="capBlock">
          <Section title={e.parent ? '所属插件' : '包含的能力'} count={includes.length} />
          {includes.map((s) => (
            <button key={s.id} className="capLink" onClick={() => show(d, s)}>
              {kinds[s.kind]} · {s.name}
              <ChevronRight size={14} />
            </button>
          ))}
        </div>
      )}
      {!!e.tools?.length && (
        <details>
          <summary>工具索引 · {e.tools.length}</summary>
          <p>{e.tools.join('、')}</p>
        </details>
      )}
      {!!e.events.length && (
        <details>
          <summary>查看使用依据 · {e.events.length}</summary>
          <EventList rows={e.events} />
        </details>
      )}
      {e.used.slice(0, 4).map((t) => (
        <div className="capFlex" key={t.id}>
          <button className="textBtn" onClick={() => d.open({ type: 'task', id: t.id })}>
            {t.title}
          </button>
          <button className="textBtn" onClick={() => d.go('artifacts', '', { task: t.id })}>
            核对产物
          </button>
        </div>
      ))}
      <Bindings e={e} />
      <OrderHistory entry={e.id} />
    </div>
  )
}

function Feedback({ e, t }: { e: Capability; t: Task }) {
  const d = useDesk(),
    p = d.projects.byTask.get(t.id)
  const project = p && !p.solo ? p.id : ''
  const current = feedbackFor(e, t, project)
  const mark = (value: 'useful' | 'skip' | 'keep') =>
    save(
      d,
      e,
      withFeedback(e, t, project, value),
      value === 'keep'
        ? '此项目已保留该能力'
        : value === 'skip'
          ? '仅本次建议已收起'
          : '已记录本次反馈，不计入实际调用次数',
    )
  return (
    <div className="capFlex">
      <button
        className="textBtn"
        disabled={d.busy || current?.signal === 'useful'}
        onClick={() => mark('useful')}
      >
        {current?.signal === 'useful' ? '已记为有用' : '这次有用'}
      </button>
      <button
        className="textBtn"
        disabled={d.busy || current?.signal === 'skip'}
        onClick={() => mark('skip')}
      >
        {current?.signal === 'skip' ? '已略过本次' : '这次不适用'}
      </button>
      {project && !e.rule.excluded?.includes(project) && !e.contrary.has(project) && (
        <button
          className="textBtn"
          disabled={d.busy || e.rule.projects?.includes(project)}
          onClick={() => mark('keep')}
        >
          {e.rule.projects?.includes(project) ? '项目已保留' : '此项目保留'}
        </button>
      )}
    </div>
  )
}
export function TaskCapabilities({ t }: { t: Task }) {
  const d = useDesk(),
    [more, setMore] = useState(false)
  const list = suggestions(d, t)
  const used = d.capabilities.inventory.filter(
    (e) =>
      (!d.scope || d.scope === e.agent) &&
      e.events.some(
        (v) =>
          ['read', 'invoke', 'ok', 'fail'].includes(v.action) &&
          d.capabilities.eventTask(v)?.id === t.id,
      ),
  )
  const blocked = d.capabilities.inventory.filter(
    (e) => e.dependencies.includes(t) && (e.fault || e.mode === 'disabled' || e.stale),
  )
  if (t.pause) return null
  if (t.status === 'done' || (!list.length && !blocked.length))
    return used.length ? (
      <div className="capSuggestion">
        {used.slice(0, 4).map((e) => (
          <div key={e.id}>
            <small>
              有读取或调用记录 · {e.name} · {d.agentName(e.agent)}
            </small>
            <Feedback e={e} t={t} />
          </div>
        ))}
      </div>
    ) : null
  return (
    <div className="capSuggestion">
      {blocked.map((e) => (
        <button key={e.id} className="capLink" onClick={() => show(d, e, t.id)}>
          <CircleAlert size={16} />
          任务依赖 · {e.name} · {e.fault || '需核对可用性'}
        </button>
      ))}
      {list.slice(0, more ? 3 : 1).map(({ e, why, old }) => (
        <div key={e.id}>
          <div className="capFlex">
            <Sparkles size={15} />
            <button className="textBtn" onClick={() => show(d, e, t.id)}>
              {e.name}
            </button>
            <small>
              {why} · {d.agentName(e.agent)} · {modes[e.mode]}
            </small>
            <span className="spacer" />
            <button
              className="ico"
              title="这次不需要"
              onClick={() =>
                save(
                  d,
                  e,
                  { dismissed: [...(e.rule.dismissed || []), dismissPhase(t)].slice(-100) },
                  '此阶段不再推荐',
                )
              }
            >
              <X size={14} />
            </button>
          </div>
          <div className="capFlex">
            {old && (
              <button className="textBtn" onClick={() => d.open({ type: 'task', id: old.id })}>
                上次任务
              </button>
            )}
            {old && (
              <button className="textBtn" onClick={() => d.go('artifacts', '', { task: old.id })}>
                上次产物
              </button>
            )}
            <button
              className="textBtn"
              onClick={() => d.open({ type: 'handoff', id: t.id, capability: e.id })}
            >
              加入交接工单
            </button>
          </div>
          <Feedback e={e} t={t} />
        </div>
      ))}
      {list.length > 1 && (
        <button className="textBtn" onClick={() => setMore(!more)}>
          {more ? '收起' : '另有 ' + (list.length - 1) + ' 项'}
        </button>
      )}
    </div>
  )
}

export function ProjectCapabilities({ id, upkeep }: { id?: string; upkeep?: Upkeep }) {
  const d = useDesk()
  const hub = upkeep?.refs.filter((r) => r.kind === 'project') || []
  const project =
    id || (hub.length === 1 ? digest('hub', hub[0].id) : digest('maintained', upkeep?.id))
  const list = d.capabilities.inventory.filter(
    (e) =>
      e.scope === project ||
      e.rule.projects?.includes(project) ||
      e.contrary.has(project) ||
      (e.scoped.has(project) && e.scoped.get(project) !== 'unverified'),
  )
  const [q, setQ] = useState('')
  return (
    <details className="capProject">
      <summary>项目能力 · {list.length}</summary>
      {list.map((e) => (
        <button className="capLink" key={e.id} onClick={() => show(d, e)}>
          <Logo id={e.agent} size={16} />
          {e.name}
          <span className="spacer" />
          {e.contrary.has(project)
            ? '有停用决定'
            : modes[e.scoped.get(project) || e.mode] || '待核对'}
        </button>
      ))}
      <Filter q={q} set={setQ} placeholder="按用途查找并设为项目优先" />
      {q.trim() &&
        d.capabilities.inventory
          .filter(
            (e) => !list.includes(e) && !e.scope && e.mode !== 'cache' && matchesCapability(e, q),
          )
          .slice(0, 8)
          .map((e) => (
            <button
              className="capLink"
              disabled={d.busy}
              key={e.id}
              onClick={() =>
                save(d, e, {
                  projects: toggle(e.rule.projects, project),
                  excluded: e.rule.excluded?.filter((k) => k !== project),
                })
              }
            >
              <Pin size={14} />
              {e.name} · {d.agentName(e.agent)}
            </button>
          ))}
    </details>
  )
}
