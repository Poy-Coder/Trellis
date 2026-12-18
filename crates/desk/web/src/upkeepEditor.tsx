import { useMemo, useState, type FormEvent } from 'react'
import {
  BookOpen,
  CalendarClock,
  Check,
  ChevronDown,
  Folder,
  ListChecks,
  MessagesSquare,
  Search,
  ShieldCheck,
  X,
} from 'lucide-react'
import { type Desk, type Panel, useDesk } from './store'
import {
  upkeepModel,
  kinds,
  localDay,
  memoryRef,
  credential,
  type Upkeep,
  type UpkeepRef,
} from './upkeepModel'
import './upkeepEditor.css'

const refKinds = {
  task: { name: '任务', icon: ListChecks },
  project: { name: '项目', icon: Folder },
  session: { name: '会话', icon: MessagesSquare },
  memory: { name: '记忆', icon: BookOpen },
  job: { name: '定时任务', icon: CalendarClock },
}
const MAX_REFS = 60

// Task and project IDs belong to the Hub. Session and memory IDs can collide
// across agents. Keep the memory path as a fallback if its snapshot ID changed.
function keyOf(ref: UpkeepRef) {
  return JSON.stringify([
    ref.kind,
    ref.kind === 'project' || ref.kind === 'task' ? '' : ref.agent,
    ref.id,
    ref.kind === 'memory' ? locationOf(ref) || ref.workspace || '' : '',
  ])
}
function locationOf(ref: UpkeepRef) {
  return ref.kind === 'memory' && ref.path
    ? JSON.stringify([ref.agent, ref.workspace || '', ref.path])
    : ''
}
type Choice = { ref: UpkeepRef; title: string; source: string; search: string }
function choices(d: Desk) {
  const rows = new Map<string, Choice>()
  const locations = new Map<string, Choice | null>()
  function add(ref: UpkeepRef, raw: string) {
    const key = keyOf(ref)
    if (!ref.id || rows.has(key)) return
    const title = credential.test(raw)
      ? '标题含敏感字段'
      : raw.trim() || '未命名' + refKinds[ref.kind].name
    const source = ref.agent ? d.agentName(ref.agent) : 'Trellis'
    const item = {
      ref,
      title,
      source,
      search: [title, source, refKinds[ref.kind].name].join(' ').toLowerCase(),
    }
    rows.set(key, item)
    const path = locationOf(ref)
    if (path) locations.set(path, locations.has(path) ? null : item)
  }
  for (const t of d.recent) add({ kind: 'task', id: t.id, agent: d.taskAgent(t) || '' }, t.title)
  for (const project of d.h.projects)
    add({ kind: 'project', id: project.id, agent: '' }, project.name)
  for (const s of d.sessions) add({ kind: 'session', id: s.id, agent: s.agent }, s.topic || s.title)
  for (const m of d.docs) add(memoryRef(m), m.title)
  for (const j of d.jobs) add({ kind: 'job', id: j.id, agent: j.agent }, j.name)
  return {
    rows: [...rows.values()],
    get: (ref: UpkeepRef) => rows.get(keyOf(ref)) || locations.get(locationOf(ref)),
  }
}
type Options = ReturnType<typeof choices>

function Links({
  options,
  refs,
  change,
}: {
  options: Options
  refs: UpkeepRef[]
  change: (next: UpkeepRef[]) => void
}) {
  const [query, setQuery] = useState('')
  const [filter, setFilter] = useState('')
  const [open, setOpen] = useState(false)
  const [limit, setLimit] = useState(30)
  const selected = new Set(refs.map(keyOf))
  const term = query.trim().toLowerCase()
  const items = options.rows.filter(
    (v) => (!filter || v.ref.kind === filter) && (!term || v.search.includes(term)),
  )
  function toggle(ref: UpkeepRef) {
    const key = keyOf(ref)
    if (selected.has(key)) change(refs.filter((r) => keyOf(r) !== key))
    else if (refs.length < MAX_REFS) change([...refs, ref])
  }
  return (
    <section
      className="ueLinks"
      aria-label="关联记录"
      onKeyDown={(e) => {
        if (open && e.key === 'Escape') {
          e.stopPropagation()
          setOpen(false)
        }
      }}
    >
      <div className="ueCaption">
        <strong>关联记录</strong>
        <small aria-live="polite">
          {refs.length} / {MAX_REFS}
        </small>
        <span className="spacer" />
        {open && (
          <button type="button" className="textBtn" onClick={() => setOpen(false)}>
            收起列表
          </button>
        )}
      </div>
      {refs.length > 0 && (
        <div className="ueSelected">
          {refs.map((ref) => {
            const item = options.get(ref)
            const { icon: Icon, name } = refKinds[ref.kind]
            const title = item?.title || '来源暂不可用'
            const source = item?.source || name
            return (
              <button
                type="button"
                key={keyOf(ref)}
                onClick={() => toggle(ref)}
                title={name + ' · ' + source + ' · ' + title}
                aria-label={'取消关联 ' + name + ' ' + source + ' ' + title}
              >
                <Icon size={14} />
                <span className="ellipsis">{title}</span>
                <small className="ellipsis">{source}</small>
                <X size={13} />
              </button>
            )
          })}
        </div>
      )}
      <div className="ueControls">
        <select
          value={filter}
          aria-label="关联类型"
          onChange={(e) => {
            setFilter(e.target.value)
            setLimit(30)
            setOpen(true)
          }}
        >
          <option value="">全部类型</option>
          {Object.entries(refKinds).map(([k, v]) => (
            <option key={k} value={k}>
              {v.name}
            </option>
          ))}
        </select>
        <div className="ueSearch">
          <Search size={15} />
          <input
            type="text"
            value={query}
            aria-label="搜索关联记录"
            autoComplete="off"
            placeholder="搜索标题或来源，可多选"
            onFocus={() => setOpen(true)}
            onClick={() => setOpen(true)}
            onKeyDown={(e) => {
              if (e.key === 'Enter' && !e.nativeEvent.isComposing) {
                e.preventDefault()
                if (open && items.length === 1) toggle(items[0].ref)
                else setOpen(true)
              }
            }}
            onChange={(e) => {
              setQuery(e.target.value)
              setLimit(30)
              setOpen(true)
            }}
          />
          {query && (
            <button
              type="button"
              className="ico"
              aria-label="清空搜索"
              onClick={() => {
                setQuery('')
                setLimit(30)
                setOpen(true)
              }}
            >
              <X size={14} />
            </button>
          )}
          <button
            type="button"
            className="ico"
            aria-label={open ? '收起关联记录' : '展开关联记录'}
            aria-expanded={open}
            onClick={() => setOpen(!open)}
          >
            <ChevronDown size={15} />
          </button>
        </div>
      </div>
      {open && (
        <div className="ueOptions" key={query + '|' + filter}>
          {items.slice(0, limit).map(({ ref, title, source }) => {
            const key = keyOf(ref)
            const { icon: Icon, name } = refKinds[ref.kind]
            const on = selected.has(key)
            return (
              <button
                type="button"
                key={key}
                title={title}
                className="ueOption"
                aria-pressed={on}
                disabled={!on && refs.length >= MAX_REFS}
                onClick={() => toggle(ref)}
              >
                <Icon size={15} />
                <span className="ellipsis">{title}</span>
                <small className="ellipsis">
                  {source} · {name}
                </small>
                <span className="ueCheck">{on && <Check size={13} />}</span>
              </button>
            )
          })}
          {items.length > limit && (
            <button type="button" className="textBtn" onClick={() => setLimit(limit + 30)}>
              显示更多
            </button>
          )}
          {!items.length && <div className="ueNone">没有匹配的记录</div>}
        </div>
      )}
    </section>
  )
}

export function UpkeepEditor({ p }: { p: Panel }) {
  const d = useDesk()
  const options = useMemo(() => choices(d), [d])
  // Keep an open draft stable while the desktop refreshes in the background.
  const [initial] = useState(() => (p.id ? upkeepModel(d).find((v) => v.id === p.id) : undefined))
  const preselected = !p.id && p.ref ? options.get(p.ref) : undefined
  const [id] = useState(() => initial?.id || crypto.randomUUID())
  const [title, setTitle] = useState(() => initial?.title ?? preselected?.title.slice(0, 120) ?? '')
  const [kind, setKind] = useState<Upkeep['kind']>(
    initial?.kind || (p.ref?.kind === 'project' ? 'project' : 'other'),
  )
  const [agent, setAgent] = useState(
    initial?.agent ?? preselected?.ref.agent ?? p.ref?.agent ?? d.scope,
  )
  const [aliasText, setAliases] = useState(initial?.aliases?.join('，') || '')
  const aliases = Array.from(
    new Set(
      aliasText
        .split(/[,，、]/)
        .map((s) => s.trim())
        .filter(Boolean),
    ),
  )
  const aliasError =
    kind === 'project' &&
    (aliases.length > 8 || aliases.some((a) => a.length < 2 || a.length > 60 || /[\\/@]/.test(a)))
  const [owner, setOwner] = useState(initial?.owner || '')
  const [note, setNote] = useState(initial?.note || '')
  const [last, setLast] = useState(initial?.last || '')
  const [days, setDays] = useState(String(initial?.days ?? 0))
  const [refs, setRefs] = useState<UpkeepRef[]>(() => {
    const linked = initial?.refs ?? (p.ref ? [p.ref] : [])
    const normalized = linked.map((r) => options.get(r)?.ref || r)
    return [...new Map(normalized.map((r) => [keyOf(r), r])).values()]
  })
  if (p.id && !initial) return <div className="ueNone">维护项已变化，请返回后重新选择。</div>
  const secret = [title, owner, note, aliasText].some((value) => credential.test(value))
  const disabled =
    d.busy ||
    aliasError ||
    !title.trim() ||
    secret ||
    days === '' ||
    !Number.isInteger(+days) ||
    +days < 0 ||
    +days > 3650
  function save(e: FormEvent<HTMLFormElement>) {
    e.preventDefault()
    if (disabled) return
    d.save(
      'upkeep',
      {
        action: 'save',
        id,
        title: title.trim(),
        aliases: kind === 'project' ? aliases : [],
        kind,
        agent,
        owner: owner.trim(),
        note: note.trim(),
        last,
        days: Number(days),
        refs,
        updated: initial?.updated || '',
        state: initial && !initial.suggested ? initial.state : 'active',
      },
      '已保存',
      d.back,
    )
  }
  return (
    <form className="upkeepEditor" autoComplete="off" onSubmit={save}>
      <div className="ueIntro">
        <ShieldCheck size={16} />
        {initial?.suggested ? '核对建议后保存。' : ''}
        仅记录人工复核和提醒，不监控服务。请勿填写密码或密钥。
      </div>
      <div className="ueGrid ueFirst">
        <label>
          维护名称
          <input
            name="title"
            autoFocus
            required
            value={title}
            maxLength={120}
            onChange={(e) => setTitle(e.target.value)}
            placeholder="例如 官网域名与证书续期"
          />
        </label>
        <label>
          类型
          <select
            name="kind"
            value={kind}
            onChange={(e) => setKind(e.target.value as Upkeep['kind'])}
          >
            {Object.entries(kinds).map(([k, v]) => (
              <option key={k} value={k}>
                {v}
              </option>
            ))}
          </select>
        </label>
      </div>
      {kind === 'project' && (
        <label>
          项目别名（可选）
          <input
            value={aliasText}
            onChange={(e) => setAliases(e.target.value)}
            placeholder="例如 佳明表盘，Garmin Watch"
            maxLength={490}
          />
          <small>
            {aliasError
              ? '最多 8 个，每个 2 至 60 字，不含路径'
              : '用逗号分隔。仅匹配完整项目名，存在重名时不自动关联。'}
          </small>
        </label>
      )}
      <div className="ueGrid">
        <label>
          来源 Agent
          <select name="agent" value={agent} onChange={(e) => setAgent(e.target.value)}>
            <option value="">未指定</option>
            {agent && !d.agents.some((a) => a.id === agent) && (
              <option value={agent}>{agent} · 来源暂不可用</option>
            )}
            {d.agents.map((a) => (
              <option key={a.id} value={a.id}>
                {a.name}
              </option>
            ))}
          </select>
        </label>
        <label>
          负责人
          <input
            name="owner"
            placeholder="姓名或团队，可选"
            maxLength={80}
            value={owner}
            onChange={(e) => setOwner(e.target.value)}
          />
        </label>
      </div>
      <div className="ueGrid">
        <label>
          上次人工复核
          <input
            name="last"
            type="date"
            max={localDay()}
            value={last}
            onChange={(e) => setLast(e.target.value)}
          />
        </label>
        <label>
          复核间隔（天）<small>0 天不提醒</small>
          <input
            type="number"
            name="days"
            aria-label="复核间隔（天）"
            min="0"
            max="3650"
            step="1"
            required
            value={days}
            onChange={(e) => setDays(e.target.value)}
          />
        </label>
      </div>
      {!last && +days > 0 && (!initial || initial.suggested || initial.state === 'active') && (
        <small className="ueReviewHint">未填上次复核日期，保存后将提醒首次复核。</small>
      )}
      <label>
        维护备注
        <textarea
          name="note"
          rows={2}
          maxLength={1200}
          value={note}
          onChange={(e) => setNote(e.target.value)}
          placeholder="记录复核范围、维护步骤或注意事项"
        />
      </label>
      <Links options={options} refs={refs} change={setRefs} />
      <footer>
        {secret && <span role="alert">请移除疑似凭证后再保存</span>}
        <button className="btn" type="button" disabled={d.busy} onClick={d.back}>
          取消
        </button>
        <button className="btn primary" type="submit" disabled={disabled}>
          保存维护项
        </button>
      </footer>
    </form>
  )
}
