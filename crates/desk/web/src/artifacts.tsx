import { useEffect, useMemo, useState } from 'react'
import {
  Archive,
  ArrowUpRight,
  ChevronDown,
  Clock3,
  CodeXml,
  Copy,
  File,
  FileArchive,
  FileImage,
  Files,
  FileSpreadsheet,
  FileText,
  Film,
  FolderOpen,
  History,
  Info,
  Logs,
  RefreshCw,
  ShieldCheck,
  TriangleAlert,
  X,
} from 'lucide-react'
import { AgentSelect, Empty, Filter, Logo, Title } from './common'
import {
  age,
  type ArtifactFilter,
  copy,
  matches,
  type Panel,
  type Desk,
  request,
  time,
  useDesk,
} from './store'
import { evidence, type Upkeep } from './upkeepModel'
import './artifacts.css'

type Source = {
  kind: 'memory' | 'session' | 'task' | 'event'
  id: string
  title: string
  agent: string
  session: string
  task: string
}
type Artifact = {
  id: string
  path: string
  name: string
  kind: 'output' | 'script' | 'log' | 'temp' | 'other'
  exists: boolean
  size: number | null
  modified_at: string | null
  candidate: boolean
  reason: string
  sources: Source[]
}
export type Snapshot = { items: Artifact[]; truncated: boolean; partial?: string[]; checked?: number }
const kinds = {
  output: '工作产物',
  script: '脚本',
  log: '日志',
  temp: '临时文件',
  other: '其他文件',
}
const origins = { memory: '记忆', session: '会话', task: '任务', event: '任务事件' }
const cards = [
  { id: 'all', title: '全部文件', icon: Files, hint: '已在本机核实存在的文件，同一路径只计一次。' },
  {
    id: 'output',
    title: '工作产物',
    icon: FileText,
    hint: '根据文件类型识别产物，请结合引用来源核对用途。',
  },
  {
    id: 'script',
    title: '脚本',
    icon: CodeXml,
    hint: '脚本可能仍被任务调用，请在原工作区核对依赖关系。',
  },
  {
    id: 'candidate',
    title: '清理候选',
    icon: Archive,
    hint: '仅列出符合条件的日志和临时文件，清理前请核对是否仍在使用。',
  },
  {
    id: 'old',
    title: '旧产物复核',
    icon: Clock3,
    hint: '至少 90 天未修改的工作产物。长期存档也会入选，请手动核对。',
  },
  {
    id: 'old-script',
    title: '旧脚本复核',
    icon: History,
    hint: '至少 90 天未修改的脚本。修改时间不能说明是否仍在运行，请手动核对依赖。',
  },
] as const
type Group = (typeof cards)[number]['id']

function bytes(n: number | null) {
  if (n === null) return '大小未知'
  const units = ['B', 'KB', 'MB', 'GB', 'TB']
  let i = 0
  while (n >= 1024 && i < units.length - 1) {
    n /= 1024
    i++
  }
  return Number(n.toFixed(n >= 100 || i === 0 ? 0 : 1)) + ' ' + units[i]
}
function sizeOf(rows: Artifact[]) {
  const known = rows.filter((r) => r.size !== null)
  if (!known.length && rows.length) return '大小未知'
  return (known.length < rows.length ? '≥ ' : '') + bytes(known.reduce((n, r) => n + (r.size || 0), 0))
}
const stamp = (row: Artifact) => (row.modified_at ? Date.parse(row.modified_at) : NaN)
const toReview = (row: Artifact) => row.candidate && (row.kind === 'log' || row.kind === 'temp')
function reviewGroup(row: Artifact, now: number) {
  const modified = stamp(row)
  if (!Number.isFinite(modified) || now - modified < 90 * 86400000) return
  if (row.kind === 'script') return 'old-script'
  if (row.kind === 'output') return 'old'
}
function fits(row: Artifact, group: Group, now: number) {
  if (group === 'candidate') return toReview(row)
  if (group === 'old' || group === 'old-script') return reviewGroup(row, now) === group
  return group === 'all' || row.kind === group
}
const taskId = (s: Source) => s.task || (s.kind === 'task' ? s.id : '')
const sessionId = (s: Source) => s.session || (s.kind === 'session' ? s.id : '')

// Use the same current snapshot IDs as the maintenance detail. Never accept a
// filename substring or an unrelated source attached to the same physical file.
export function upkeepArtifacts(rows: Artifact[], d: Desk, u: Upkeep) {
  const tasks = new Set<string>(), sessions = new Set<string>(), memories = new Set<string>()
  const key = (agent:string,id:string) => JSON.stringify([agent,id])
  for (const {ref, panel, children} of evidence(d,u)) {
    if (ref.kind === 'memory' && panel?.id) memories.add(key(ref.agent,panel.id))
    if (ref.kind === 'session') sessions.add(key(ref.agent,ref.id))
    if (ref.kind === 'task') tasks.add(ref.id)
    for (const t of children || []) tasks.add(t.id)
    if (ref.kind === 'job') {
      const job = d.jobs.find(j => j.id === ref.id && j.agent === ref.agent)
      for (const id of job?.sessions || []) sessions.add(key(ref.agent,id))
    }
  }
  return rows.flatMap(row => {
    if (!row.exists) return []
    const sources = row.sources.filter(s => tasks.has(taskId(s)) ||
      (s.kind === 'memory' && memories.has(key(s.agent,s.id))) ||
      sessions.has(key(s.agent,sessionId(s))))
    return sources.length ? [{...row,sources}] : []
  })
}

// Keep the agent and the session on the same source. A matching title or a
// reused session ID in a different client does not establish a relationship.
export function scopedArtifacts(
  rows: Artifact[],
  scope: string,
  filter: ArtifactFilter = {},
  related: { agent: string; id: string }[] = [],
) {
  return rows.flatMap((row) => {
    if (!row.exists) return []
    if (!scope && !filter.agent && !filter.task && !filter.session && !filter.memory) return [row]
    const sources = row.sources.filter((s) => {
      if ((scope && scope !== s.agent) || (filter.agent && filter.agent !== s.agent)) return false
      if (
        filter.memory &&
        s.kind === 'memory' &&
        s.id === filter.memory &&
        filter.agent === s.agent
      )
        return true
      if (!filter.task && !filter.session) return !filter.memory
      if (filter.task && taskId(s)) return taskId(s) === filter.task
      const sid = sessionId(s)
      return (
        !!sid &&
        ((!!(filter.agent || scope) && filter.session === sid) ||
          related.some((v) => v.agent === s.agent && v.id === sid))
      )
    })
    return sources.length ? [{ ...row, sources }] : []
  })
}

export function artifactResults(
  rows: Artifact[],
  group: Group,
  kind: string,
  sort: string,
  now: number,
) {
  const stats = cards.map((c) => {
    const found = rows.filter((r) => fits(r, c.id, now))
    return { ...c, count: found.length, size: sizeOf(found) }
  })
  const list = rows.filter((r) => fits(r, group, now) && (!kind || r.kind === kind))
  list.sort((a, b) => {
    const az = stamp(a),
      bz = stamp(b)
    const byDate =
      Number.isFinite(az) && Number.isFinite(bz)
        ? sort === 'oldest'
          ? az - bz
          : bz - az
        : Number(Number.isFinite(bz)) - Number(Number.isFinite(az))
    return (
      (sort === 'largest' ? (b.size ?? -1) - (a.size ?? -1) : 0) ||
      byDate ||
      a.name.localeCompare(b.name, 'zh-CN')
    )
  })
  return { stats, list, total: sizeOf(list) }
}

function fileIcon(row: Artifact) {
  if (row.kind === 'script') return CodeXml
  if (row.kind === 'log') return Logs
  if (/\.(xls[xm]?|csv|tsv|ods)$/i.test(row.name)) return FileSpreadsheet
  if (/\.(jpe?g|png|gif|svg|webp|bmp)$/i.test(row.name)) return FileImage
  if (/\.(mp4|mov|mkv|webm|avi)$/i.test(row.name)) return Film
  if (/\.(zip|rar|7z|tar|gz)$/i.test(row.name)) return FileArchive
  return row.kind === 'output' ? FileText : File
}

function SourceLinks({ source: s }: { source: Source }) {
  const d = useDesk()
  const sid = sessionId(s)
  const ses = d.sessions.find((x) => x.agent === s.agent && x.id === sid)
  const task = d.recent.find((x) => x.id === taskId(s))
  const doc =
    s.kind === 'memory' && d.docs.find((x) => x.id === s.id && (!s.agent || x.source_id === s.agent))
  const links: { text: string; panel: Panel }[] = []
  if (doc) links.push({ text: doc.title || '打开记忆', panel: { type: 'memory', id: doc.id } })
  if (task) links.push({ text: task.title, panel: { type: 'task', id: task.id } })
  if (ses)
    links.push({
      text: ses.title || ses.id,
      panel: { type: 'session', sid: ses.id, agent: ses.agent },
    })
  return (
    <div className="afSource">
      <span>
        <Logo size={17} id={s.agent} />
        {d.agentName(s.agent)} · {origins[s.kind]}
      </span>
      <div className="afLinks">
        {s.title && !links.some((l) => l.text === s.title) && <span>{s.title}</span>}
        {links.map(({ text, panel }) => (
          <button key={panel.type} onClick={() => d.open(panel)}>
            <span>{panel.type === 'task' ? '任务' : panel.type === 'session' ? '会话' : '记忆'}</span>
            {text}
            <ArrowUpRight size={14} />
          </button>
        ))}
        {!s.title && !links.length && <span>来源详情暂不可用</span>}
      </div>
    </div>
  )
}

function FileRow({
  row,
  expanded,
  toggle,
  reveal,
  revealing,
  now,
}: {
  row: Artifact
  expanded: boolean
  toggle: () => void
  reveal: () => void
  revealing: string
  now: number
}) {
  const { toast, agentName } = useDesk()
  const Icon = fileIcon(row)
  const s = row.sources[0]
  const review = toReview(row)
  const old = reviewGroup(row, now)
  const badge = review
    ? '清理候选'
    : old
      ? old === 'old-script'
        ? '旧脚本复核'
        : '旧产物复核'
      : row.kind === 'script' || row.kind === 'other'
        ? '手动复核'
        : kinds[row.kind]
  return (
    <article className={'afEntry' + (expanded ? ' afOpen' : '')}>
      <div className="afLine">
        <button
          className="afMeta"
          aria-expanded={expanded}
          onClick={toggle}
          title={expanded ? '收起详情' : '查看路径与引用来源'}
        >
          <span className={'afGlyph af-' + row.kind}>
            <Icon size={20} />
          </span>
          <span className="afFile">
            <strong className="ellipsis" title={row.name}>
              {row.name}
            </strong>
            <small title={row.path} className="ellipsis">
              {row.path}
            </small>
          </span>
          <span className="afOrigin">
            <span>
              <Logo id={s?.agent} size={16} />
              <span className="ellipsis">{s ? agentName(s.agent) : '来源未知'}</span>
              {row.sources.length > 1 && <small>· {row.sources.length} 处</small>}
            </span>
            <small className="ellipsis" title={s?.title}>
              {s ? origins[s.kind] + (s.title ? ' · ' + s.title : '') : '无引用'}
            </small>
          </span>
          <span className="afAssessment">
            <span className={review ? 'afTag afCheck' : old ? 'afTag afOld' : 'afTag'}>{badge}</span>
            <small className="ellipsis" title={row.reason}>
              {row.kind === 'output' && !old ? '路径已核实' : kinds[row.kind]}
            </small>
          </span>
          <span className="afSize">
            <span>{bytes(row.size)}</span>
            <time title={row.modified_at ? time(row.modified_at) : ''}>
              {row.modified_at ? age(row.modified_at) : '日期未知'}
            </time>
          </span>
          <ChevronDown className="afChevron" size={15} />
        </button>
        <div className="afActions">
          <button
            className="ico"
            title="复制路径"
            aria-label={'复制路径 ' + row.name}
            onClick={() => copy(row.path, toast)}
          >
            <Copy size={16} />
          </button>
          <button
            className="ico"
            title="打开所在目录"
            aria-label={'打开所在目录 ' + row.name}
            disabled={!!revealing}
            onClick={reveal}
          >
            {revealing === row.id ? <RefreshCw size={16} className="spin" /> : <FolderOpen size={17} />}
          </button>
        </div>
      </div>
      {expanded && (
        <div className="afDetail">
          <div className="afFact">
            <ShieldCheck size={15} />
            已核实本机文件<span>· {row.sources.length} 处引用</span>
            <span>·</span>
            {kinds[row.kind]}
            {row.modified_at && <span>修改于 {time(row.modified_at)}</span>}
          </div>
          <div className="afPath">{row.path}</div>
          <div className="afReason">
            <strong>判断依据</strong> {row.reason || '仅找到文件引用，请手动核对用途。'}
            {old && ' 距上次修改已满 90 天。'}
            {old === 'old-script' && ' 请手动核对定时计划和脚本依赖。'}
            {review && ' 清理前请确认任务已结束且文件无需保留。'}
          </div>
          {row.sources.map((src, i) => (
            <SourceLinks key={i} source={src} />
          ))}
        </div>
      )}
    </article>
  )
}

function FilesPage({ data, now }: { data: Snapshot; now: number }) {
  const d = useDesk()
  const { artifactFilter: filter, scope } = d
  const [query, setQuery] = useState(filter?.query || '')
  const [source, setSource] = useState(filter?.source || '')
  const [group, setGroup] = useState<Group>('all')
  const [kind, setKind] = useState('')
  const [sort, setSort] = useState('latest')
  const [limit, setLimit] = useState(40)
  const [expanded, expand] = useState('')
  const [revealing, setRevealing] = useState('')
  const task = filter?.task ? d.recent.find((t) => t.id === filter.task) : undefined
  const upkeep = d.upkeep.find((u) => u.id === filter?.upkeep)
  const session =
    filter?.session && d.sessions.find((s) => s.agent === filter.agent && s.id === filter.session)
  const rows = useMemo(() => {
    const related = task ? d.taskSessions(task) : []
    const base = filter?.upkeep
      ? upkeep
        ? upkeepArtifacts(data.items, d, upkeep)
        : []
      : data.items
    const current = task?.continuation?.memory
      ? { ...filter, memory: task.continuation.memory.id }
      : filter
    const items = scopedArtifacts(base, scope, current, related).filter(
      (row) =>
        !source ||
        row.sources.some((s) => s.kind === source || (source === 'task' && s.kind === 'event')),
    )
    if (!query.trim()) return items
    return items.filter(
      (r) =>
        matches(query, r.name, r.path, kinds[r.kind], r.reason) ||
        r.sources.some((s) =>
          matches(
            query,
            s.title,
            s.agent,
            d.agentName(s.agent),
            s.session,
            s.task,
            origins[s.kind],
          ),
        ),
    )
  }, [data.items, scope, filter, task, d, upkeep, query, source])
  const { stats, list, total } = useMemo(
    () => artifactResults(rows, group, kind, sort, now),
    [rows, group, kind, sort, now],
  )
  const active = stats.find((s) => s.id === group)!
  const options = Object.entries(kinds).filter(
    ([k]) => group === 'all' || (group === 'candidate' && ['log', 'temp'].includes(k)),
  )
  function resetRows() {
    setLimit(40)
    expand('')
  }
  function choose(next: Group) {
    setGroup(next)
    setKind('')
    resetRows()
  }
  async function reveal(row: Artifact) {
    if (revealing) return
    setRevealing(row.id)
    try {
      const result = await request<{ ok: boolean }>('artifact-reveal', { id: row.id })
      if (!result.ok) throw Error('无法打开目录，请重新核对路径')
    } catch (e) {
      d.toast((e as Error).message)
    } finally {
      setRevealing('')
    }
  }
  return (
    <>
      {(filter?.task || filter?.session || filter?.upkeep) && (
        <div className="afContext">
          <span>{filter.upkeep ? '长期维护' : filter.task ? '关联任务' : '来源会话'}</span>
          <strong className="ellipsis">
            {filter.upkeep
              ? upkeep?.title || '维护项暂不可用'
              : task
                ? task.title
                : session
                  ? session.topic || session.title
                  : filter.task || filter.session}
          </strong>
          {filter.task && <span>{filter.memory ? '含来源记忆引用' : '含关联会话引用'}</span>}
          {upkeep && (
            <button className="textBtn" onClick={() => d.open({ type: 'upkeep', id: upkeep.id })}>
              查看维护项
            </button>
          )}
          <button className="textBtn" onClick={() => d.go('artifacts')}>
            <X size={14} />
            清除限定
          </button>
        </div>
      )}
      {data.truncated && (
        <div className="warning">
          <TriangleAlert size={16} />
          {data.partial?.join('、') || '本次核对'}达到读取上限，统计仅含已核实的文件。
        </div>
      )}
      <div className="afStats">
        {stats.map(({ id, title, icon: Icon, hint, count, size }) => (
          <button
            key={id}
            className={'box afMetric af-' + id}
            aria-pressed={id === group}
            onClick={() => choose(id)}
            title={hint}
          >
            <span className="afMetricTitle">
              <Icon size={17} />
              {title}
            </span>
            <span className="afNumber">
              <strong>{count.toLocaleString()}</strong>
              <small>{size}</small>
            </span>
          </button>
        ))}
      </div>
      <section className="box afResults" aria-label="文件列表">
        <div className="afTools">
          <Filter
            q={query}
            set={(v) => {
              resetRows()
              setQuery(v)
            }}
            placeholder="搜索文件名、路径或来源"
          />
          <div className="spacer" />
          <select
            aria-label="引用来源"
            value={source}
            onChange={(e) => {
              resetRows()
              setSource(e.target.value)
            }}
          >
            <option value="">全部来源</option>
            <option value="memory">记忆引用</option>
            <option value="task">任务与事件</option>
            <option value="session">会话引用</option>
          </select>
          {options.length > 0 && (
            <select
              aria-label="文件类型"
              value={kind}
              onChange={(e) => {
                resetRows()
                setKind(e.target.value)
              }}
            >
              <option value="">全部类型</option>
              {options.map(([k, title]) => {
                const subset = rows.filter((r) => r.kind === k && fits(r, group, now))
                return (
                  <option value={k} key={k}>
                    {title} · {subset.length} 份 · {sizeOf(subset)}
                  </option>
                )
              })}
            </select>
          )}
          <select
            aria-label="文件排序"
            value={sort}
            onChange={(e) => {
              resetRows()
              setSort(e.target.value)
            }}
          >
            <option value="latest">最近修改</option>
            <option value="largest">大小优先</option>
            <option value="oldest">最早修改</option>
          </select>
        </div>
        <div className="afSummary">
          <span role="status">
            {list.length} 个文件 · {total}
          </span>
          <span className="afCaption">
            <Info size={14} />
            {active.hint}
          </span>
        </div>
        {!list.length ? (
          <Empty title={data.items.length ? '没有匹配的文件' : '暂无可核实的本机文件'}>
            {data.items.length ? (
              <button
                className="textBtn"
                onClick={() => {
                  setQuery('')
                  setSource('')
                  choose('all')
                  d.go('artifacts')
                }}
              >
                清除所有筛选
              </button>
            ) : (
              <>
                <span>在记忆或任务中记录产物的完整本机路径，再回来重新核对。</span>
                <button className="textBtn" onClick={() => d.go('memory')}>
                  查看记忆库
                </button>
              </>
            )}
          </Empty>
        ) : (
          list
            .slice(0, limit)
            .map((row) => (
              <FileRow
                key={row.id}
                row={row}
                now={now}
                expanded={row.id === expanded}
                toggle={() => expand(expanded === row.id ? '' : row.id)}
                reveal={() => reveal(row)}
                revealing={revealing}
              />
            ))
        )}
        {list.length > limit && (
          <button className="more" onClick={() => setLimit(limit + 40)}>
            继续显示 · 还有 {list.length - limit} 个文件
          </button>
        )}
      </section>
    </>
  )
}

export function Artifacts() {
  const { page } = useDesk()
  const [state, set] = useState<{ data?: Snapshot; now: number; loading: boolean; error: string }>({
    loading: true,
    now: 0,
    error: '',
  })
  const [refresh, reload] = useState(0)
  useEffect(() => {
    if (page !== 'artifacts') return
    let mounted = true
    set((old) => ({ ...old, loading: true, error: '' }))
    request<Snapshot>('artifacts', {})
      .then((data) => {
        if (!Array.isArray(data.items)) throw Error('没有收到文件清单，请确认工作台版本')
        if (mounted) set({ data, loading: false, now: Date.now(), error: '' })
      })
      .catch((e) => {
        if (mounted) set((old) => ({ ...old, loading: false, error: (e as Error).message }))
      })
    return () => {
      mounted = false
    }
  }, [page, refresh])
  if (page !== 'artifacts') return null
  return (
    <div className="af">
      <Title
        title="产物与清理"
        sub={<div className="sub">核对记忆、任务和会话中提到的本机文件。仅提供定位，不会删除文件。</div>}
      >
        <AgentSelect />
        <button
          className="btn"
          onClick={() => reload((v) => v + 1)}
          disabled={state.loading}
          title={state.now ? '上次核对 ' + time(new Date(state.now).toISOString()) : '重新核对'}
        >
          <RefreshCw className={state.loading ? 'spin' : ''} size={15} />
          {state.loading ? '核对中' : '重新核对'}
        </button>
      </Title>
      {state.error && (
        <div className="warning" role="alert">
          <TriangleAlert size={16} />
          {state.error}
          {state.data && ' · 保留上次核对结果'}
        </div>
      )}
      {state.loading && !state.data && (
        <div className="box afLoading" role="status">
          <RefreshCw size={18} className="spin" />
          正在核对已记录的本机路径…
        </div>
      )}
      {state.data && <FilesPage data={state.data} now={state.now} />}
    </div>
  )
}
