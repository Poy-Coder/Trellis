import { Check, ChevronDown, Pin } from 'lucide-react'
import { lanes, tasks, useDesk, type Desk, type Task } from './store'

export function clearsHubState(t: Task, next: string) {
  return next === 'todo' || t.blocked || t.blocked_reason != null || t.waiting_on != null
}

// Pickers, completion buttons and board drops share the same safeguards.
export async function changeTaskStatus(d: Desk, t: Task, value: string) {
  if (d.busy || t.missing || value === t.status) return
  if (t.found) return d.mark(t, value)
  if (!tasks[value]) return
  if (clearsHubState(t, value)) {
    d.open({ type: 'task', id: t.id, confirmStatus: value })
    return
  }
  // A Hub task can acquire a block while the picker is open. Use the same
  // guarded, revision-checked write as the confirmed manager change.
  const { id, title, updated_at, status, priority, labels } = t
  const ok = await d.save(
    'manager-change',
    { id, title, updated_at, status, priority, labels, field: 'status', value },
    '已移至' + tasks[value],
  )
  if (!ok) await d.sync()
}

/** Native picker so the popup works in the scrolling board and inside a drawer. */
export function TaskStatus({ t, compact = false }: { t: Task; compact?: boolean }) {
  const d = useDesk()
  if (t.missing) return <span className="resumeState">原任务暂不可用</span>

  const current = lanes[t.status] || '未上报'
  const label = t.blocked ? '已阻塞' : current
  const manual = !!t.localState
  const hint = t.found
    ? manual
      ? '本地标记优先，可在菜单中恢复自动判断'
      : '手动标记优先于自动判断，仅在本机生效'
    : '更改中枢任务状态'

  return (
    <div className="taskStatus">
      <div className={'statusPicker ' + (t.blocked ? 'blocked' : t.status)} title={hint}>
        <span className="resumeState" aria-hidden="true">
          {manual ? <Pin size={12} /> : <i />}
          {label}
          <ChevronDown size={13} />
        </span>
        <select
          aria-label={'更改任务状态 · ' + (t.blocked ? '已阻塞 · ' : '') + t.title}
          className="taskStatusSelect"
          value={t.status}
          disabled={d.busy}
          onChange={(e) => changeTaskStatus(d, t, e.target.value)}
        >
          {!tasks[t.status] && (
            <option value={t.status} disabled>
              {current}
            </option>
          )}
          {Object.entries(tasks).map(([key, name]) => (
            <option key={key} value={key}>
              {name}
            </option>
          ))}
          {manual && <option value="">恢复自动判断</option>}
          {t.found && !t.pause && <option value="hidden">隐藏此项</option>}
        </select>
      </div>
      {!compact && t.found && t.status !== 'done' && !t.blocked && (
        <button
          className="taskFinish"
          aria-label={'标为已完成 · ' + t.title}
          title={t.pause ? '标为已完成，保留暂存记录' : '标为已完成，可撤销'}
          disabled={d.busy}
          onClick={() => changeTaskStatus(d, t, 'done')}
        >
          <Check size={14} />
          完成
        </button>
      )}
    </div>
  )
}
