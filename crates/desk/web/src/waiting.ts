import type { Agent, Alert, Session, Task } from './store'
import { stable } from './upkeepModel'

const human =
  /^(?:(?:请|需要?)(?:你|您|本人|用户|我来)?(?:先|尽快|手动)?|(?:等待|等|待)(?:你|您|本人|用户|我)(?:来|先|手动)?)(?:确认|决定|选择|验收|复核|核对|审核|审批|批准|回复|授权|签字|签署|提供|补充|实测|测试|拍板)/
export const asksForDecision = (s: string) =>
  s
    .split(/[。！；\n，,]/)
    .some(
      (part) => human.test(part.trim()) && !/(?:不用|不需要|无需|已确认|请勿|不必|暂不)/.test(part),
    )

export const waitingOnUser = (t: Task) =>
  /^(?:user|you|你|您|用户|本人|我)$/i.test(t.waiting_on?.trim() || '')

export const waitLabel = (t: Task) =>
  waitingOnUser(t) ? '等你确认' : t.waiting_on ? '等待 ' + t.waiting_on : ''

// A client may update its index without changing the pending question. A
// generic status with no event or message number still needs its timestamp.
export function questionStamp(s: Session) {
  const detail = s.detail?.trim() || ''
  const identifiable = s.question_id || s.messages != null || /[?？]|请(?:你|您)?确认/.test(detail)
  return stable(
    JSON.stringify([
      s.agent,
      s.id,
      s.topicTask,
      s.question_id,
      s.question_id ? undefined : s.messages,
      detail,
      identifiable ? '' : s.updated_at,
    ]),
  )
}

const party =
  /^(?:客户|对方|供应商|同事|上游|甲方|乙方|财务|法务|合作方|第三方|外部|external|client|vendor|supplier)$/i
const response =
  /^(?:先)?(?:等(?:待)?|待)(客户|对方|供应商|同事|上游|甲方|乙方|财务|法务|合作方|第三方)(?:先|进一步)?(?:补充|提供|回复|回传|反馈|发来|确认|审批|批准|签字|签收|回执|报价)[^，,。！？!?；;\n]{0,40}[。.]?$/
const intervention =
  /你|您|本人|用户|我|请|需要?|是否|[?？]|授权|拍板|催促|失败|错误|异常|缺少|超时|逾期|无法|拒绝|退回|冲突|风险|取消|暂停|\b(?:you|user|please|failed|error|urgent)\b/i

export function externalParty(text?: string) {
  const value = text?.trim() || ''
  return !intervention.test(value) ? response.exec(value)?.[1] : undefined
}

// Only route an entire group away from the decision queue when all its
// signals agree. Never infer who is responsible from the title or a note.
export function feedbackReason(
  task: Task | undefined,
  alerts: Alert[],
  agents: Agent[],
  today: string,
) {
  if (alerts.some((a) => a.kind !== '待回复' && a.kind !== '已阻塞')) return ''
  const reply = alerts.find((a) => a.kind === '待回复')
  if (reply && !externalParty(reply.why)) return ''
  if (!task) return reply?.why || ''
  const t = task
  if (
    !['todo', 'doing'].includes(t.status) ||
    t.conflict ||
    t.pause ||
    t.hold ||
    t.localState ||
    ['urgent', 'high'].includes(t.priority) ||
    (t.due && t.due <= today) ||
    waitingOnUser(t) ||
    (t.next_action && !externalParty(t.next_action)) ||
    (t.blocked_reason && !externalParty(t.blocked_reason))
  )
    return ''
  const who = t.waiting_on?.trim()
  if (who && !party.test(who) && !agents.some((a) => a.id === who || a.name === who)) return ''
  const parties = [
    who,
    externalParty(reply?.why),
    externalParty(t.blocked_reason),
    externalParty(t.next_action),
  ]
  if (new Set(parties.filter(Boolean)).size > 1) return ''
  // Only a unique, directly linked client task may inherit its session's
  // explanation. An unrelated Hub blocker needs its own evidence.
  if (t.blocked && !who && !t.blocked_reason && !(t.found && reply)) return ''
  return reply?.why || t.blocked_reason || t.next_action || (who ? waitLabel(t) : '')
}
