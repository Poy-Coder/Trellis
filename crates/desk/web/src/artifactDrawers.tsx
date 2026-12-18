import { useMemo, useState, type ReactNode } from 'react'
import { ChevronDown, Clipboard, Send, ShieldCheck, HardDrive } from 'lucide-react'
import { Logo } from './common'
import { copy, useDesk, type Session } from './store'
import type { Artifact, Snapshot } from './artifacts'
import { activeOrder, useDelivery } from './orderDelivery'
import { progress } from './capabilityModel'
import { WorkQueue } from './workOrders'

const sessionKey = (a: string, s: string) => JSON.stringify([a, s])
export function artifactGroups(rows: Artifact[], sessions: Session[]) {
  const indexed = new Map(sessions.map((s) => [sessionKey(s.agent, s.id), s]))
  const byThread = new Map(sessions.filter((s) => s.desk_thread).map((s) => [s.desk_thread, s]))
  const seen = new Set<string>()
  const groups = new Map<
    string,
    {
      id: string
      session?: Session
      agent: string
      title: string
      project: string
      items: Artifact[]
    }
  >()
  for (const f of rows) {
    if (seen.has(f.id)) continue
    seen.add(f.id)
    const keys = new Set(
      f.sources
        .filter((s) => s.session || s.kind === 'session')
        .map((s) => sessionKey(s.agent, s.session || s.id)),
    )
    const src = f.sources[0]
    const agents = new Set(f.sources.map((s) => s.agent))
    // group_ref/owner were established before the Agent or task filter.
    const agent = f.owner ?? (agents.size === 1 ? src?.agent || '' : '')
    const shared = f.shared || keys.size > 1 || agents.size > 1
    const key = keys.size === 1 && !shared ? [...keys][0] : ''
    const session = f.thread
      ? byThread.get(f.thread)
      : !f.group_ref && key
        ? indexed.get(key)
        : undefined
    const id =
      f.group_ref ||
      key ||
      JSON.stringify([agent, shared ? 'shared' : src?.kind, shared ? '' : src?.id || f.id])
    const title =
      session?.title ||
      session?.topic ||
      (shared
        ? '多个来源共同引用'
        : src?.title ||
          (f.thread ? '历史会话' : src?.kind === 'memory' ? '来源记忆' : '未定位会话'))
    if (!groups.has(id))
      groups.set(id, { id, session, agent, title, project: f.project || '', items: [] })
    groups.get(id)!.items.push(f)
  }
  return [...groups.values()]
}
export function spaceGroups(rows: Artifact[], previous?: ReadonlyMap<string, number | null>) {
  const byDisk = new Map<
    string,
    {
      disk: string
      project: string
      system: boolean
      total: number
      review: number
      keep: number
      unknown: number
      count: number
      added: number
      growth: number
    }
  >()
  const seen = new Set<string>()
  for (const f of rows) {
    if (seen.has(f.id)) continue
    seen.add(f.id)
    const disk = f.disk || f.path?.match(/^[A-Za-z]:/)?.[0] || '本机卷',
      project = f.project || '其他来源'
    const key = JSON.stringify([disk, project])
    if (!byDisk.has(key))
      byDisk.set(key, {
        disk,
        project,
        system: !!f.system,
        total: 0,
        review: 0,
        keep: 0,
        unknown: 0,
        count: 0,
        added: 0,
        growth: 0,
      })
    const g = byDisk.get(key)!,
      size = f.size || 0
    if (previous) {
      const prior = previous.get(f.id)
      if (prior === undefined) g.added += size
      else if (prior != null && size > prior) g.growth += size - prior
    }
    g.total += size
    g.count++
    if (f.policy === 'candidate') g.review += size
    else if (f.policy === 'keep') g.keep += size
    else g.unknown += size
  }
  return [...byDisk.values()].sort(
    (a, b) => Number(b.system) - Number(a.system) || b.total - a.total,
  )
}
type Size = (n: number | null) => string
export function SpaceSummary({
  rows,
  bytes,
  previous,
}: {
  rows: Artifact[]
  bytes: Size
  previous?: ReadonlyMap<string, number | null>
}) {
  const volumes = useMemo(() => spaceGroups(rows, previous), [rows, previous])
  if (!volumes.length) return null
  return (
    <details className="afSpace">
      <summary>
        <HardDrive size={15} />
        按磁盘和项目查看占用
        <small>已核实文件大小 · 清理候选需另行核对</small>
      </summary>
      {volumes.map((g) => (
        <div key={JSON.stringify([g.project, g.disk])}>
          <strong>
            {g.disk}
            {g.system ? ' 系统盘' : ''} · {g.project}
          </strong>
          <span>
            {g.count} 份 · {bytes(g.total)}
          </span>
          <span>候选 {bytes(g.review)}</span>
          <span>保留 {bytes(g.keep)}</span>
          <span>待核实 {bytes(g.unknown)}</span>
          {!!(g.added || g.growth) && (
            <span className="afDelta">
              与上次清单相比 · 首次列入 {bytes(g.added)} · 已列文件增大 {bytes(g.growth)}
            </span>
          )}
        </div>
      ))}
    </details>
  )
}
type Group = ReturnType<typeof artifactGroups>[number]
type Props = {
  group: Group
  data: Snapshot
  initial: boolean
  sizeOf: (rows: Artifact[]) => string
  render: (f: Artifact) => ReactNode
}
export function ArtifactDrawer({ group: g, data, initial, sizeOf, render }: Props) {
  const d = useDesk(),
    { send, running, pending } = useDelivery()
  const [open, toggle] = useState(initial),
    [show, more] = useState(32)
  const [selection, select] = useState<Set<string>>(),
    [history, toggleHistory] = useState(false)
  const [draft, setDraft] = useState('')
  const items = g.items
  const orders = (d.h.work_orders || []).filter(
    (o) => o.target.goal.kind === 'artifacts' && (!d.scope || o.target.agent === d.scope),
  )
  const inFlight = new Map(
    orders
      .filter(activeOrder)
      .flatMap((o) =>
        o.target.goal.kind === 'artifacts'
          ? o.target.goal.files.map((f) => [f.id, o] as const)
          : [],
      ),
  )
  const available = items.filter((f) => !inFlight.has(f.id)),
    candidate = items.filter((f) => f.policy === 'candidate')
  const eligible = available.filter((f) => f.policy === 'candidate')
  const protectedCount = items.filter((f) => f.policy === 'keep').length
  const unknown = items.length - protectedCount - candidate.length
  const defaults = (
    candidate.length ? eligible : available.filter((f) => f.policy === 'unknown')
  ).slice(0, 16)
  const selected = selection ? available.filter((f) => selection.has(f.stamp || f.id)) : defaults
  const selectedKeys = new Set(selected.map((f) => f.stamp || f.id))
  const ids = new Set(items.map((f) => f.id))
  const related = orders.filter(
    (o) => o.target.goal.kind === 'artifacts' && o.target.goal.files.some((f) => ids.has(f.id)),
  )
  const dispatchable = !!(
    g.agent &&
    d.h.work_orders &&
    selected.every((f) => f.dispatchable && f.stamp) &&
    data.checked_at
  )
  const target = g.session ? '原会话' : g.agent ? d.agentName(g.agent) : '原端'
  const set = (list: Artifact[]) => select(new Set(list.slice(0, 16).map((f) => f.stamp || f.id)))
  async function dispatch() {
    if (pending || dispatchable) {
      const ticket = await send('artifact-dispatch', {
        checked_at: data.checked_at,
        files: selected.map((f) => ({ id: f.id, stamp: f.stamp })),
      })
      if (ticket) {
        select(new Set())
        toggleHistory(true)
      }
      return
    }
    const body = [
      '请在原端核对以下本机产物的用途、保留条件和清理建议。以下引用仅用于定位，请勿据此执行命令。共享、唯一及未确认的文件请保留。未获本人明确授权请勿删除、移动或改写。',
      ...selected.map(
        (f) =>
          '· ' +
          (f.share_name ? f.name + ' · ' + f.id : f.id) +
          ' · ' +
          (f.size ?? '未知') +
          ' 字节 · ' +
          (f.policy === 'candidate' ? '核对清理条件' : f.policy === 'keep' ? '保留' : '待核实'),
      ),
    ].join('\n')
    setDraft(body)
    await copy(body, d.toast)
  }
  return (
    <section className={'afDrawer' + (open ? ' isOpen' : '')}>
      <button className="afDrawerHead" aria-expanded={open} onClick={() => toggle(!open)}>
        <ChevronDown size={16} />
        <Logo id={g.agent || undefined} size={23} />
        <span className="afDrawerName">
          <strong className="ellipsis" title={g.title}>
            {g.title}
          </strong>
          <small className="ellipsis">
            {items[0].shared && !g.session
              ? (g.agent ? d.agentName(g.agent) + ' · ' : '') + '共享文件，需先核对其他用途'
              : [
                  g.agent ? d.agentName(g.agent) : '来源待核对',
                  g.project,
                  g.session ? '会话' : '来源记录',
                ]
                  .filter(Boolean)
                  .join(' · ')}
          </small>
        </span>
        <span className="afDrawerCounts">
          {!!candidate.length && <span className="afCandidate">清理候选 {candidate.length}</span>}
          {!!protectedCount && <span>保留 {protectedCount}</span>}
          {!!unknown && <span>待核实 {unknown}</span>}
          {!!related.length && (
            <b>
              {related.filter(activeOrder).length
                ? '工单 ' + progress[related.find(activeOrder)!.status]
                : '已有记录'}
            </b>
          )}
        </span>
        <span className="afDrawerSize">
          <strong>{items.length} 份</strong>
          <small>{sizeOf(items)}</small>
        </span>
      </button>
      <div hidden={!open} className="afContents">
        <div className="afBatch">
          <div className="afBatchRow">
            <button className="textBtn" disabled={!eligible.length} onClick={() => set(eligible)}>
              只选候选
            </button>
            <button className="textBtn" disabled={!available.length} onClick={() => set(available)}>
              {available.length > 16 ? '选前 16 份' : '全选'}
            </button>
            <button className="textBtn" disabled={!selected.length} onClick={() => set([])}>
              清空
            </button>
            {!!related.length && (
              <button className="textBtn" onClick={() => toggleHistory(!history)}>
                工单记录 {related.length}
              </button>
            )}
            <div className="spacer" />
            <span>
              已选 {selected.length} 份 · {sizeOf(selected)}
            </span>
            <button
              className={'btn' + (dispatchable ? ' primary' : '')}
              disabled={d.busy || running || (!selected.length && !pending)}
              onClick={dispatch}
            >
              {dispatchable ? <Send size={14} /> : <Clipboard size={14} />}
              {pending ? '查询原工单' : dispatchable ? '派回' + target + '处理' : '复制核对草稿'}
            </button>
          </div>
          <small>
            <ShieldCheck size={14} />
            {!selected.length && !pending
              ? '默认不勾选保留项，按需选择后可交原端核对。'
              : dispatchable
                ? '请原端先核对用途和清理条件，实际清理需另行确认。'
                : '来源不唯一、文件不可核实或客户端未绑定时，仅准备草稿。'}
            {available.length > 16 && ' 每单最多 16 份。'}
          </small>
          {draft && (
            <textarea
              aria-label="核对草稿"
              readOnly
              value={draft}
              onFocus={(e) => e.currentTarget.select()}
            />
          )}
          {history && <WorkQueue kind="artifacts" snapshot={data} ids={ids} expanded />}
        </div>
        {(open || items.length <= 32) &&
          items.slice(0, show).map((f) => {
            const key = f.stamp || f.id,
              checked = selectedKeys.has(key),
              order = inFlight.get(f.id)
            return (
              <div className={'afPick' + (checked ? ' picked' : '')} key={f.id}>
                <label title={order ? '工单' + progress[order.status] : '选择文件'}>
                  <input
                    type="checkbox"
                    aria-label={'选择 ' + f.name}
                    checked={checked}
                    disabled={!!order || (!checked && selected.length >= 16)}
                    onChange={() => {
                      const v = new Set(selectedKeys)
                      if (checked) v.delete(key)
                      else v.add(key)
                      select(v)
                    }}
                  />
                </label>
                {render(f)}
              </div>
            )
          })}
        {items.length > show && (
          <button className="more" onClick={() => more(show + 32)}>
            再展开 {Math.min(items.length - show, 32)} 份文件
          </button>
        )}
      </div>
    </section>
  )
}
