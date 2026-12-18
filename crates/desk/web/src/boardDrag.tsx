import { useEffect, useState, type DragEvent } from 'react'
import { ArrowRight } from 'lucide-react'
import { State } from './common'
import { tasks, useDesk, type Task } from './store'
import { changeTaskStatus, clearsHubState } from './taskStatus'

const format = 'application/x-trellis-board-move'

// A background sync can replace or remove the source during a long drag.
function unchanged(t: Task, from: Task) {
  return (
    t.id === from.id &&
    t.updated_at === from.updated_at &&
    t.title === from.title &&
    t.status === from.status &&
    t.localState === from.localState &&
    t.blocked === from.blocked &&
    t.pause?.at === from.pause?.at
  )
}

export function useBoardDrag(items: Task[]) {
  const d = useDesk()
  const [move, setMove] = useState<{ task: Task; token: string }>()
  const [over, setOver] = useState('')
  const current = move && items.find((t) => unchanged(t, move.task))

  function end() {
    setOver('')
    setMove(undefined)
  }
  useEffect(() => {
    if (move && !current) {
      end()
      d.toast('任务已更新，本次拖动已取消')
    }
  }, [move, current, d.toast])

  function start(event: DragEvent<HTMLElement>, task: Task) {
    if (d.busy || task.missing) {
      event.preventDefault()
      return
    }
    // Only an opaque nonce leaves the WebView. No titles, paths or IDs.
    const token = crypto.randomUUID()
    event.dataTransfer.effectAllowed = 'move'
    event.dataTransfer.setData(format, token)
    const card = event.currentTarget.closest('.card')
    if (card) {
      const rect = card.getBoundingClientRect()
      event.dataTransfer.setDragImage(card, event.clientX - rect.left, event.clientY - rect.top)
    }
    setMove({ task, token })
    setOver('')
  }

  function zone(status: string) {
    if (!move || !current || d.busy || status === current.status) return {}
    function accept(event: DragEvent<HTMLElement>) {
      event.preventDefault()
      event.dataTransfer.dropEffect = 'move'
      if (over !== status) setOver(status)
    }
    return {
      'data-drop': over === status ? 'active' : 'ready',
      onDragEnter: accept,
      onDragOver: accept,
      onDragLeave(event: DragEvent<HTMLElement>) {
        if (
          event.relatedTarget instanceof Node &&
          event.currentTarget.contains(event.relatedTarget)
        )
          return
        setOver((old) => (old === status ? '' : old))
      },
      onDrop(event: DragEvent<HTMLElement>) {
        event.preventDefault()
        end()
        if (event.dataTransfer.getData(format) === move.token)
          void changeTaskStatus(d, current, status)
      },
    }
  }

  // Always reachable, including the two-column layout and pending-only view.
  const targets = current && (
    <div className="boardDropBar">
      <span>
        拖到目标状态 <ArrowRight size={15} />
      </span>
      {Object.entries(tasks).map(([key, name]) => (
        <div key={key} className="boardDropZone" {...zone(key)}>
          <State state={key} label={name} />
          {current.status === key ? (
            <small>当前</small>
          ) : (
            !current.found && clearsHubState(current, key) && <small>需确认</small>
          )}
        </div>
      ))}
    </div>
  )
  return { start, end, zone, targets, source: current?.id }
}
