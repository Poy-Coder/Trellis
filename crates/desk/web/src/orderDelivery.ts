import { useRef, useState } from 'react'
import { request, useDesk, type Task } from './store'
import { type Order, progress } from './capabilityModel'

export type Policy = 'candidate' | 'keep' | 'unknown'
export type ReportFile = {
  id: string
  name: string
  size: number
  modified_at: string
  policy: Policy
  stamp?: string
}
export type WorkOrder = Omit<Order, 'target' | 'restores'> & {
  target: {
    agent: string
    entry: string
    thread: string
    name: string
    scope: string
    fingerprint: string
    goal:
      | { kind: 'followup'; stage: string; difference: string; constraints: string[] }
      | {
          kind: 'artifacts'
          files: ReportFile[]
          checked_at: string
          purpose?: import('./documentVersions').Purpose
        }
  }
  outcomes: { id: string; result: 'handled' | 'kept' | 'failed' | 'unknown'; note: string }[]
}
export type OrderEvent = {
  kind: string
  at: string
  revision: number
  detail: { summary?: string; reason?: string; attempt?: number }
}
export type Ticket = {
  order: Order | WorkOrder
  prompt: string
  existing?: boolean
  replayed?: boolean
  history?: OrderEvent[]
}
export const taskRef = (t: Task) =>
  t.desk_ref || t.found?.desk_ref || t.continuation?.review?.desk_ref
export const activeOrder = (o: Order | WorkOrder) => !['done', 'cancelled'].includes(o.status)
export function orderRequest() {
  const request_id = Array.from(crypto.getRandomValues(new Uint8Array(16)), (v) =>
    v.toString(16).padStart(2, '0'),
  ).join('')
  return { request_id, expires: Math.floor(Date.now() / 1000) + 900 }
}
export function useDelivery() {
  const d = useDesk(),
    [running, setRunning] = useState(false),
    lock = useRef(false)
  const [pending, setPending] = useState('')
  async function lookup(id: string) {
    try {
      const saved = await request<Ticket | { missing: true }>('order-lookup', { request_id: id })
      if ('missing' in saved) {
        setPending('')
        return null
      }
      setPending('')
      d.toast('已找到原工单 · ' + progress[saved.order.status] + '，未重复派发')
      await d.sync()
      return saved
    } catch {
      return undefined
    }
  }
  async function send(op: string, params: object) {
    if (lock.current || d.busy) return
    lock.current = true
    setRunning(true)
    const retry = op === 'capability-copy'
    const stamp = retry ? undefined : orderRequest()
    let saved: Ticket | undefined
    try {
      if (pending) {
        const found = await lookup(pending)
        if (found === null) d.toast('本机未查到原单，请核对选中范围后重新派发')
        else if (!found) d.toast('查询失败，请先核对本机 Hub 连接')
        return found || undefined
      }
      saved = await request<Ticket>(op, { ...params, ...stamp })
      const { order, prompt } = saved,
        agent = order.target.agent
      const prefix = d.agentName(agent) + ' · ' + progress[order.status]
      if (order.status !== 'todo' || saved.existing || saved.replayed) {
        d.toast(prefix + '，已找到原单，未重复派发')
        return saved
      }
      if (d.h.server.demo) {
        d.toast('演示工单已保存 · ' + prefix)
        return saved
      }
      async function prepare() {
        try {
          await navigator.clipboard.writeText(prompt)
          return true
        } catch {
          return false
        }
      }
      const hasSession = 'thread' in order.target && !!order.target.thread
      let copied = (hasSession || agent !== 'codex') && (await prepare())
      let mode = 'manual',
        message = ''
      if ((!hasSession && agent === 'codex') || copied) {
        try {
          const result = await request<{ mode: string; message?: string }>('capability-open', {
            id: order.id,
          })
          mode = result.mode
          message = result.message || ''
        } catch {
          /* The request is durable even when navigation fails. */
        }
      }
      if (mode !== 'draft' && !copied) copied = await prepare()
      if (mode === 'draft') d.toast(prefix + ' · 已请求预填新对话，请确认发送')
      else if (copied)
        d.toast(
          prefix +
            ' · ' +
            (message || (mode === 'activated' ? '已请求打开原端' : '已复制工单')) +
            '，请粘贴发送',
        )
      else d.toast(prefix + ' · 复制失败，请从工单记录取用')
      return saved
    } catch (err) {
      if (!saved && stamp) {
        const found = await lookup(stamp.request_id)
        if (found) return found
        if (
          found !== null &&
          (err instanceof TypeError ||
            /超时|网络|中断|断开|连接|请求失败|未响应|没有响应|无法获取|timeout|fetch/i.test(
              (err as Error).message,
            ))
        ) {
          setPending(stamp.request_id)
          d.toast('收件状态不明，请按原编号查询，先不要重发')
          return
        }
      }
      d.toast((err as Error).message)
    } finally {
      try {
        await d.sync()
      } finally {
        lock.current = false
        setRunning(false)
      }
    }
  }
  return { send, running, pending }
}
