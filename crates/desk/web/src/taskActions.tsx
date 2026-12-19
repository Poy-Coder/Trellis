import {
  ArrowUpRight,
  BookMarked,
  Clipboard,
  FilePlus2,
  FileSearch,
  NotebookText,
  type LucideIcon,
} from 'lucide-react'
import { sessionPanel, useDesk, type Session, type Task } from './store'

function fileFilter(t: Task) {
  return {
    task: t.id,
    memory: t.continuation?.memory?.id,
    agent: t.found?.agent,
    session: t.found?.session,
  }
}
export function OpenSession({ s, compact = false }: { s: Session; compact?: boolean }) {
  const { open } = useDesk()
  return (
    <button
      className={compact ? 'ico' : 'btn primary'}
      title="打开原会话"
      aria-label="打开原会话"
      onClick={() => open({ ...sessionPanel(s), type: 'locate' })}
    >
      {!compact && '打开原会话'}
      <ArrowUpRight size={16} />
    </button>
  )
}

function Action({
  label,
  icon: Icon,
  compact,
  run,
}: {
  label: string
  icon: LucideIcon
  compact: boolean
  run: () => void
}) {
  return (
    <button className={compact ? 'ico' : 'btn'} title={label} aria-label={label} onClick={run}>
      <Icon size={16} />
      {!compact && label}
    </button>
  )
}

export function HandoffButton({
  t,
  mode = 'button',
}: {
  t: Task
  mode?: 'icon' | 'link' | 'button'
}) {
  const { open } = useDesk()
  const run = () => open({ type: 'handoff', id: t.id })
  if (mode === 'link')
    return (
      <button className="textBtn" title="生成交接工单" onClick={run}>
        <Clipboard size={13} />
        工单
      </button>
    )
  return <Action label="生成交接工单" icon={Clipboard} compact={mode === 'icon'} run={run} />
}

// The compact card and task drawer share the same targets and action rules.
export function FollowTools({ t, compact = false }: { t: Task; compact?: boolean }) {
  const { open, go, taskAgent, taskSessions } = useDesk()
  const origins = taskSessions(t)
  const s =
    origins.length === 1
      ? origins[0]
      : origins.find((s) => s.id === t.session_ref && s.agent === t.driver_agent)
  const memory = t.continuation?.memory
  return (
    <>
      {!t.missing && (
        <button
          className={compact ? 'textBtn' : 'btn'}
          onClick={() => open({ type: 'checkpoint', id: t.id })}
        >
          接续简报
        </button>
      )}
      {compact && <span className="spacer" />}
      {(t.status !== 'done' || t.pause) && (
        <Action
          label={t.pause ? '接续记录' : '暂存进度'}
          icon={BookMarked}
          compact={compact}
          run={() => open({ type: 'pause', id: t.id })}
        />
      )}
      {compact && s && <OpenSession compact s={s} />}
      {compact && memory && (
        <Action
          label="来源记忆"
          icon={NotebookText}
          compact
          run={() => open({ type: 'memory', id: memory.id, ref: memory })}
        />
      )}
      <Action
        label="找产物"
        icon={FileSearch}
        compact={compact}
        run={() => go('artifacts', '', fileFilter(t))}
      />
      {!compact && t.status === 'done' && (
        <button
          className="btn"
          onClick={() => go('artifacts', '', { ...fileFilter(t), versions: true })}
        >
          核对文档版本
        </button>
      )}
      {!compact && (
        <Action
          label="记下产物"
          icon={FilePlus2}
          compact={false}
          run={() =>
            open({
              type: 'note',
              task: t.id,
              agent: s?.agent || taskAgent(t) || '本机',
              sid: s?.id,
            })
          }
        />
      )}
      {!t.missing && <HandoffButton t={t} mode={compact ? 'icon' : 'button'} />}
    </>
  )
}
