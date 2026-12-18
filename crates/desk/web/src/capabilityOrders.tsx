import { useState } from 'react'
import { ArrowUpRight, Check, Clipboard, RefreshCw, Send, Undo2 } from 'lucide-react'
import { request, copy, time, useDesk } from './store'
import {
  compareOrder,
  operations,
  pending,
  progress,
  suggestedAction,
  type Capability,
  type Order,
  type Operation,
} from './capabilityModel'
import { Logo, Section, Empty } from './common'

type Ticket = { order: Order; prompt: string }

function useDelivery() {
  const d = useDesk(),
    [running, setRunning] = useState(false)
  async function send(op: string, params: object) {
    if (running) return
    setRunning(true)
    try {
      const { order, prompt } = await request<Ticket>(op, params)
      const agent = order.target.agent
      const prefix = d.agentName(agent) + ' · ' + progress[order.status]
      if (d.h.server.demo) {
        d.toast('演示工单已保存 · ' + prefix)
        return
      }
      if (order.status !== 'todo') {
        d.toast(prefix + '，无需重复派发')
        return
      }
      async function prepare() {
        try {
          await navigator.clipboard.writeText(prompt)
          return true
        } catch {
          return false
        }
      }
      let copied = agent !== 'codex' && (await prepare())
      let mode = 'manual'
      if (agent === 'codex' || copied) {
        try {
          mode = (await request<{ mode: string }>('capability-open', { id: order.id })).mode
        } catch {
          /* The ticket is already durable. */
        }
      }
      if (mode !== 'draft' && !copied) copied = await prepare()
      if (mode === 'draft') d.toast(prefix + ' · 已请求预填新对话，请确认发送')
      else if (copied)
        d.toast(
          prefix +
            (mode === 'activated'
              ? ' · 已请求打开原端，请粘贴发送'
              : ' · 已复制工单，请在原端粘贴发送'),
        )
      else {
        d.toast(prefix + ' · 未能自动复制，请从处理记录取用工单')
        d.open({ type: 'capability', id: order.target.entry })
      }
    } catch (err) {
      d.toast((err as Error).message)
    } finally {
      await d.sync()
      setRunning(false)
    }
  }
  return { send, running }
}

function OrderEntry({ o, details = false }: { o: Order; details?: boolean }) {
  const d = useDesk(),
    { send, running } = useDelivery()
  const [text, setText] = useState(''),
    [confirm, setConfirm] = useState('')
  const t = o.target,
    e = d.capabilities.byId.get(t.entry)
  const active = pending(o)
  const busy = d.busy || running
  const update = (decision: string, msg: string) =>
    d.save('capability-resolve', { id: o.id, revision: o.revision, decision }, msg, () =>
      setConfirm(''),
    )
  async function prepare() {
    try {
      const ticket = await request<Ticket>('capability-copy', { id: o.id })
      if (!(await copy(ticket.prompt, d.toast))) setText(ticket.prompt)
    } catch (err) {
      d.toast((err as Error).message)
    }
  }
  return (
    <div className="capHistory capTicket">
      <div className="capFlex">
        <Logo id={t.agent} size={18} />
        <strong>
          {d.agentName(t.agent)} · {operations[t.action]}
        </strong>
        {!details &&
          (e ? (
            <button className="textBtn" onClick={() => d.open({ type: 'capability', id: t.entry })}>
              {t.name}
            </button>
          ) : (
            <strong>{t.name}</strong>
          ))}
        <span className="spacer" />
        <span
          className={
            'capState ' +
            (o.status === 'blocked' || o.status === 'review'
              ? 'review'
              : o.status === 'done'
                ? 'keep'
                : '')
          }
        >
          {progress[o.status]}
        </span>
      </div>
      <small>
        {time(o.updated_at)} · {t.scope || '用户目录'} · {t.origin}
      </small>
      {o.restores && <p>仅恢复原工单 {o.restores.slice(0, 12)} 的改动</p>}
      <button className="textBtn" title={o.id} onClick={() => copy(o.id, d.toast)}>
        复制工单号 · {o.id.slice(0, 12)}
      </button>
      {o.summary && <p className="capReply">{o.summary}</p>}
      {active && <p>{compareOrder(o, e, d.capabilities.sources)}</p>}
      {active && o.status === 'todo' && (
        <p>已加入原 Agent 的队列。原端可通过 Trellis MCP 接手，尚未确认执行。</p>
      )}
      <div className="capFlex">
        {o.status === 'review' && (
          <button
            className="btn primary"
            disabled={busy}
            onClick={() => update('accept', '已验收处理结果')}
          >
            <Check size={14} />
            验收通过
          </button>
        )}
        {['review', 'blocked'].includes(o.status) && (
          <button
            className="btn"
            disabled={busy}
            onClick={() => update('retry', '已重新交给原 Agent')}
          >
            退回重办
          </button>
        )}
        {o.status === 'todo' && !d.h.server.demo && (
          <button
            className="btn"
            disabled={busy}
            onClick={() => send('capability-copy', { id: o.id })}
          >
            <ArrowUpRight size={14} />
            去原端处理
          </button>
        )}
        {active && (
          <button className="btn" onClick={prepare}>
            <Clipboard size={14} />
            复制工单
          </button>
        )}
        {active && (
          <button
            className="textBtn"
            disabled={busy}
            onClick={() => d.save('capability-scan', {}, '已核对当前版本和来源')}
          >
            <RefreshCw size={13} />
            重新盘点
          </button>
        )}
        {active && o.status !== 'review' && (
          <button className="textBtn" disabled={busy} onClick={() => setConfirm('manual')}>
            已在原端处理
          </button>
        )}
        {active && (
          <button className="textBtn" disabled={busy} onClick={() => setConfirm('cancel')}>
            撤回
          </button>
        )}
        {o.status === 'done' &&
          t.action !== 'check' &&
          !d.capabilities.activeOrders.has(t.entry) && (
            <button
              className="textBtn"
              disabled={busy}
              onClick={() => send('capability-restore', { id: o.id })}
            >
              <Undo2 size={14} />
              请原端恢复
            </button>
          )}
      </div>
      {text && (
        <textarea
          aria-label="手动复制工单"
          readOnly
          value={text}
          onFocus={(ev) => ev.target.select()}
        />
      )}
      {active && confirm && (
        <div className="capWarn">
          {confirm === 'cancel'
            ? '撤回会关闭本机工单。已发到客户端的内容、执行中的操作和实际改动需在原端处理。'
            : '请确认已经在原端核对处理结果和影响范围。'}
          <div className="capFlex">
            <button
              className="btn"
              disabled={busy}
              onClick={() =>
                update(confirm, confirm === 'cancel' ? '已撤回工单' : '已记录人工验收')
              }
            >
              {confirm === 'cancel' ? '确认撤回' : '确认验收'}
            </button>
            <button className="textBtn" onClick={() => setConfirm('')}>
              返回
            </button>
          </div>
        </div>
      )}
    </div>
  )
}

export function Dispatch({ e, compact = false }: { e: Capability; compact?: boolean }) {
  const d = useDesk(),
    { send, running } = useDelivery()
  const [choice, setChoice] = useState<Operation>()
  const o = d.capabilities.activeOrders.get(e.id)
  const action = choice || suggestedAction(e)
  const caption = '交给 ' + d.agentName(e.agent) + ' ' + operations[action]
  const gate =
    d.h.capability_orders === undefined ? '请重启本机新版 Hub' : e.stale ? '来源尚未恢复' : ''
  if (o)
    return compact ? (
      <button
        className="textBtn capProgress"
        onClick={() => d.open({ type: 'capability', id: e.id })}
      >
        {progress[o.status]} · {operations[o.target.action]}
      </button>
    ) : (
      <OrderEntry key={o.id} o={o} details />
    )
  const button = (
    <div className={'capDispatch' + (compact ? ' smallDispatch' : '')}>
      <select
        aria-label={e.name + '处理方式'}
        value={action}
        disabled={!!gate || running}
        onChange={(ev) => setChoice(ev.target.value as Operation)}
      >
        {Object.entries(operations).map(([key, label]) => (
          <option key={key} value={key}>
            {label}
          </option>
        ))}
      </select>
      <button
        className="btn primary"
        aria-label={caption}
        disabled={!!gate || running}
        title={gate || caption + '，创建本机工单并尝试打开原端'}
        onClick={() =>
          send('capability-dispatch', {
            id: e.id,
            mode: e.mode,
            fingerprint: e.fingerprint,
            version: e.version,
            action,
          })
        }
      >
        <Send size={14} />
        {compact ? '派发' : running ? '正在派发' : '交给 ' + d.agentName(e.agent)}
      </button>
    </div>
  )
  if (compact) return button
  return (
    <div className="capDispatchBox">
      {button}
      <p>
        {gate ||
          (d.h.server.demo
            ? '演示工单保存在演示库，不会打开真实客户端。'
            : 'Trellis 只派发工单。' +
              (e.agent === 'codex'
                ? '尝试在 Codex 预填新对话，请确认发送。'
                : '复制处理要求，供原端粘贴发送。'))}
      </p>
      {(e.protected || e.children.length > 0 || e.dependencies.length > 0) && (
        <p className="capWarn">
          {e.protected ? '有保留或依赖记录。' : ''}包含 {e.children.length} 项能力，关联{' '}
          {e.dependencies.length} 个未完成任务。请在原端核对影响。
        </p>
      )}
    </div>
  )
}

export function OrderHistory({ agent, entry }: { agent?: string; entry?: string }) {
  const d = useDesk()
  const rows = d.capabilities.orders
    .filter((o) => (!agent || agent === o.target.agent) && (!entry || entry === o.target.entry))
    .sort((a, b) => Number(pending(b)) - Number(pending(a)))
  if (entry)
    return (
      <>
        {rows
          .filter((o) => !pending(o) || !d.capabilities.byId.has(entry))
          .slice(0, 3)
          .map((o) => (
            <OrderEntry key={o.id} o={o} details={d.capabilities.byId.has(entry)} />
          ))}
      </>
    )
  return (
    <div className="capSettings">
      <section className="box">
        <Section title="原 Agent 处理记录" count={rows.length} />
        <p>
          只显示你主动派发的工单。Trellis
          不会修改客户端文件，回报完成后由你验收。保留所有未结工单与最近 100 条已结记录。
        </p>
        {!rows.length && (
          <Empty title="还没有处理记录">
            在能力清单选择更新、清理或优化，点「派发」即可交给原 Agent。
          </Empty>
        )}
        {rows.map((o) => (
          <OrderEntry key={o.id} o={o} />
        ))}
      </section>
    </div>
  )
}
