import { useState, useEffect } from 'react'
import { ArrowUpRight, Clipboard, Send } from 'lucide-react'
import { useDesk, type Task, request, copy, time } from './store'
import { progress, type Order } from './capabilityModel'
import {
  type WorkOrder,
  type Ticket,
  type OrderEvent,
  activeOrder,
  taskRef,
  useDelivery,
  orderRequest,
} from './orderDelivery'
import type { Snapshot } from './artifacts'
import './orders.css'

export function OrderTimeline({ o }: { o: Order | WorkOrder }) {
  const d = useDesk()
  const [history, set] = useState<OrderEvent[]>()
  return (
    <details
      className="workTimeline"
      onToggle={async (e) => {
        if (!e.currentTarget.open) return
        try {
          set((await request<Ticket>('capability-copy', { id: o.id })).history || [])
        } catch (err) {
          d.toast((err as Error).message)
        }
      }}
    >
      <summary>处理记录{o.attempt ? ' · 第 ' + o.attempt + ' 次认领' : ''}</summary>
      {o.request_id && (
        <button className="textBtn" onClick={() => copy(o.request_id!, d.toast)}>
          复制请求编号 · {o.request_id.slice(0, 10)}
        </button>
      )}
      {history?.map((e, i) => (
        <div key={i}>
          <small>
            {time(e.at)} ·{' '}
            {e.kind === 'late'
              ? '迟到或轮次不明，未采纳'
              : progress[e.kind as keyof typeof progress] || e.kind}
            {!!e.detail.attempt && ' · 第 ' + e.detail.attempt + ' 次'}
          </small>
          {(e.detail.reason || e.detail.summary) && <p>{e.detail.reason || e.detail.summary}</p>}
        </div>
      ))}
      {history?.length === 0 && <small>旧工单没有分步记录</small>}
    </details>
  )
}
const results = { handled: '已核对', kept: '保留', failed: '失败', unknown: '未验证' }
export function compareFiles(o: WorkOrder, snapshot?: Snapshot) {
  if (o.target.goal.kind !== 'artifacts') return []
  const report = o.reported_at || (o.status === 'review' ? o.updated_at : '')
  const checked = !!report && Date.parse(snapshot?.checked_at || '') > Date.parse(report)
  return o.target.goal.files.map((f) => {
    const now = snapshot?.items.find((i) => i.id === f.id)
    const outcome = o.outcomes.find((r) => r.id === f.id)
    const state = !report
      ? ''
      : !checked
        ? '等待回报后复查'
        : !now
          ? '原位置未核实，可能迁移或不可读'
          : now.size !== f.size || now.modified_at !== f.modified_at
            ? '大小或修改时间已变化'
            : now.policy !== f.policy
              ? '保留条件已变化'
              : f.stamp && now.stamp !== f.stamp
                ? '文件身份或引用来源已变化，请重新核实'
                : '原位置仍在，元数据未变'
    return { file: f, state, outcome }
  })
}
const decisions = {
  manual: '已在原端核实',
  cancel: '撤回工单',
  retry: '退回补充',
  accept: '验收工单',
}
export function OrderReview({ id }: { id: string }) {
  const d = useDesk()
  const o = d.h.work_orders?.find((v) => v.id === id && (!d.scope || d.scope === v.target.agent))
  return o ? (
    <OrderCheck key={o.id + o.revision} o={o} />
  ) : (
    <p>当前范围未找到这张工单，请刷新后核对。</p>
  )
}

function OrderCheck({ o }: { o: WorkOrder }) {
  const [snapshot, set] = useState<Snapshot>(),
    [failed, fail] = useState(false)
  const [attempt, retry] = useState(0)
  const files = o.target.goal.kind === 'artifacts'
  useEffect(() => {
    if (!files) return
    let current = true
    fail(false)
    request<Snapshot>('artifacts', {})
      .then((s) => {
        if (current) set(s)
      })
      .catch(() => {
        if (current) fail(true)
      })
    return () => {
      current = false
    }
  }, [files, attempt])
  return (
    <div className="workQueue box">
      {files &&
        !snapshot &&
        (failed ? (
          <button className="textBtn" onClick={() => retry(attempt + 1)}>
            本机复查失败，点此重试
          </button>
        ) : (
          <p>正在复查产物元数据…</p>
        ))}
      <OrderRow o={o} snapshot={snapshot} expanded />
    </div>
  )
}
function OrderRow({
  o,
  snapshot,
  expanded,
}: {
  o: WorkOrder
  snapshot?: Snapshot
  expanded?: boolean
}) {
  const d = useDesk(),
    { send, running } = useDelivery()
  const [reason, change] = useState(''),
    [choice, choose] = useState<keyof typeof decisions>()
  const [draft, show] = useState('')
  const t = o.target,
    active = activeOrder(o),
    files = compareFiles(o, snapshot)
  const source =
    t.thread && d.sessions.find((s) => s.agent === t.agent && s.desk_thread === t.thread)
  const canReturn =
    !files.length ||
    files.some((f) => !f.outcome || ['failed', 'unknown'].includes(f.outcome.result))
  async function prepare() {
    try {
      const { prompt } = await request<Ticket>('capability-copy', { id: o.id })
      if (!(await copy(prompt, d.toast))) show(prompt)
    } catch (err) {
      d.toast((err as Error).message)
    }
  }
  async function resolve() {
    if (!choice) return
    await d.save(
      'capability-resolve',
      {
        id: o.id,
        revision: o.revision,
        decision: choice,
        reason: reason.trim(),
        ...orderRequest(),
      },
      choice === 'retry'
        ? '已退回原端，等待重新接手'
        : choice === 'cancel'
          ? '已撤回工单，请在原端核对正在执行的工作'
          : '已记录本次核实，原任务状态保持不变',
      () => {
        choose(undefined)
        change('')
      },
    )
  }
  return (
    <details className="workRecord" open={expanded}>
      <summary>
        <b>{progress[o.status]}</b> {t.name} · {d.agentName(t.agent)} · {time(o.updated_at)}
      </summary>
      <div className="workDetail">
        <small>
          {t.scope} · {source ? source.title : t.thread ? '原会话暂未定位' : '原 Agent'} ·{' '}
          {o.id.slice(0, 12)}
        </small>
        {t.goal.kind === 'followup' && (
          <p>
            {t.goal.stage} · {t.goal.difference}
          </p>
        )}
        {o.status === 'todo' && (
          <p>
            {t.agent === 'doubao'
              ? '请在原端粘贴工单，完成后手动核实'
              : '已入队，等待原端接手，尚未确认执行'}
          </p>
        )}
        {o.status === 'cancelled' && !!o.attempt && (
          <p>已阻止后续认领，原端执行是否停止仍需核实。</p>
        )}
        {o.returned && <p>上次退回意见 · {o.returned}</p>}
        {o.summary && (
          <p>
            {o.status === 'todo' ? '上一轮回报' : '原端回报'} · {o.summary}
          </p>
        )}
        {o.note && o.decision !== 'retry' && <p>本人记录 · {o.note}</p>}
        {files.length > 0 && (
          <div className="orderComparisons">
            {files.map(({ file: f, state, outcome: r }) => (
              <div key={f.id}>
                <strong>{f.name}</strong>
                <span>
                  {r ? results[r.result] : '待回报'}
                  {r?.note ? ' · ' + r.note : ''}
                </span>
                <small>{state}</small>
              </div>
            ))}
            {o.reported_at && (
              <small>
                本机复查
                {snapshot?.checked_at ? ' · ' + time(snapshot.checked_at) : '请打开产物与清理'}
                。原位置未找到不能证明已清理或释放空间。
              </small>
            )}
          </div>
        )}
        <OrderTimeline o={o} />
        <div className="workBar">
          {o.status === 'todo' && !d.h.server.demo && (
            <button
              className="btn"
              disabled={running}
              onClick={() => send('capability-copy', { id: o.id })}
            >
              <ArrowUpRight size={14} />
              {source ? '去原会话' : '去原端处理'}
            </button>
          )}
          {active && (
            <button className="btn" onClick={prepare}>
              <Clipboard size={14} />
              复制工单
            </button>
          )}
          {o.status === 'review' && (
            <button className="btn primary" onClick={() => choose('accept')}>
              验收工单
            </button>
          )}
          {canReturn && ['blocked', 'review'].includes(o.status) && (
            <button className="btn" onClick={() => choose('retry')}>
              {files.length ? '退回未核实项' : '退回补充'}
            </button>
          )}
          {active && o.status !== 'review' && (
            <button className="textBtn" onClick={() => choose('manual')}>
              已在原端核实
            </button>
          )}
          {active && (
            <button className="textBtn" onClick={() => choose('cancel')}>
              撤回
            </button>
          )}
          <button className="textBtn" onClick={() => copy(o.id, d.toast)}>
            复制单号
          </button>
        </div>
        {draft && <textarea value={draft} readOnly onFocus={(e) => e.currentTarget.select()} />}
        {choice && (
          <div className="workDecision">
            <strong>{decisions[choice]}</strong>
            <p>
              {choice === 'cancel'
                ? '撤回将阻止后续认领，已执行的操作不会还原。'
                : choice === 'retry'
                  ? '附上上次回报，仅交回需要补充核对的部分。'
                  : '只结束本张工单，保留原任务和长期维护状态。'}
            </p>
            <input
              maxLength={180}
              aria-label="决定依据"
              value={reason}
              onChange={(e) => change(e.target.value)}
              placeholder={
                choice === 'retry'
                  ? '需要补充的差异或验收条件'
                  : choice === 'manual'
                    ? '简述在原端核实的结果'
                    : '可选，记录本次决定依据'
              }
            />
            <div className="workBar">
              <button
                className="btn primary"
                disabled={d.busy || (!reason.trim() && ['manual', 'retry'].includes(choice))}
                onClick={resolve}
              >
                确认{decisions[choice]}
              </button>
              <button className="textBtn" onClick={() => choose(undefined)}>
                取消
              </button>
            </div>
          </div>
        )}
      </div>
    </details>
  )
}
export function WorkQueue({
  kind,
  snapshot,
  ids,
  thread,
  expanded,
}: {
  expanded?: boolean
  kind: 'artifacts' | 'followup'
  snapshot?: Snapshot
  ids?: Set<string>
  thread?: string
}) {
  const d = useDesk(),
    [limit, more] = useState(12)
  const [open, toggle] = useState(!!expanded)
  const orders = (d.h.work_orders || [])
    .filter(
      (o) =>
        o.target.goal.kind === kind &&
        (!d.scope || d.scope === o.target.agent) &&
        (!ids ||
          (!!thread && o.target.thread === thread) ||
          (o.target.goal.kind === 'artifacts' && o.target.goal.files.some((f) => ids.has(f.id)))),
    )
    .sort((a, b) => Number(activeOrder(b)) - Number(activeOrder(a)))
  if (!orders.length) return null
  return (
    <details className="workQueue box" open={open} onToggle={(e) => toggle(e.currentTarget.open)}>
      <summary>
        {kind === 'artifacts' ? '产物工单' : '原端核对工单'} · {orders.filter(activeOrder).length}{' '}
        未结 · {orders.filter((o) => o.status === 'review').length} 待验收
      </summary>
      {open &&
        orders
          .slice(0, limit)
          .map((o) => <OrderRow key={o.id + o.revision} o={o} snapshot={snapshot} />)}
      {orders.length > limit && (
        <button className="textBtn" onClick={() => more(limit + 24)}>
          查看更多工单
        </button>
      )}
    </details>
  )
}
export function WorkAction({ t }: { t: Task }) {
  const d = useDesk(),
    { send, running, pending } = useDelivery()
  const id = taskRef(t)
  const [open, setOpen] = useState(false)
  if (
    !id ||
    !t.driver_agent ||
    !d.h.work_orders ||
    t.missing ||
    t.pause ||
    (d.scope && t.driver_agent !== d.scope)
  )
    return null
  const active = d.h.work_orders.find((o) => o.target.entry === id && activeOrder(o))
  if (active)
    return (
      <div className="workLinked">
        <button className="btn" onClick={() => setOpen(!open)}>
          核对工单 · {progress[active.status]}
        </button>
        {open && <OrderRow key={active.id + active.revision} o={active} expanded />}
      </div>
    )
  return (
    <button
      className="btn"
      title="仅核对本轮交付和未结项，不授权发布或删除"
      disabled={d.busy || running}
      onClick={() =>
        send('work-dispatch', {
          id,
          title: t.title,
          at: t.continuation?.review?.day || t.found?.updated_at || t.updated_at,
          conflict: !!t.conflict,
          recheck: !!(t.fileUpdate || t.receipt),
          hold: !!t.hold || t.constraints?.some((c) => c.includes('暂停')),
          disk: t.constraints?.some((c) => c.includes('系统盘')),
        })
      }
    >
      <Send size={14} />
      {pending ? '查询原工单' : '派回' + d.agentName(t.driver_agent) + '核对'}
    </button>
  )
}
