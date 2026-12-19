import type { Agent, Data, Doc, Job, Session, Task } from './store'
import { clients } from './clients'
import { groupBy } from './identity'

export const openTask = (t: Task) => t.status !== 'done' && t.status !== 'unsure'

// Only fold background work identified by the adapter. Never infer the
// relationship from a generated title or suppress live or actionable work.
export function isSecondary(s: Session, pinned: boolean, tasks: Task[]) {
  return (
    !!s.child &&
    !pinned &&
    !['active', 'waiting', 'failed'].includes(s.state) &&
    !tasks.some((t) => openTask(t) || t.blocked || !!t.conflict || !!t.pause || !!t.localState)
  )
}

export function summarizeAgents(
  agents: Agent[],
  sessions: Session[],
  docs: Doc[],
  tasks: Task[],
  jobs: Job[],
  errors: Data['errors'],
  inAgent: (t: Task, id: string) => boolean,
) {
  const threads = groupBy(sessions, (s) => s.agent)
  const memories = groupBy(docs, (d) => d.source_id)
  const problems = groupBy(errors || [], (e) => e.id)
  const schedules = new Set(jobs.map((j) => j.agent))
  return agents.map((agent) => {
    const { id } = agent
    const items = threads.get(id) || []
    const running = items.filter((s) => s.state === 'active').length
    const documents = memories.get(id)?.length || 0
    const work = tasks.filter((t) => inAgent(t, id))
    const open = work.filter(openTask).length
    const issues = problems.get(id) || []
    const present = !!(
      agent.last_seen ||
      items.length ||
      documents ||
      work.length ||
      schedules.has(id)
    )
    const visible = present || issues.length > 0 || !clients.has(id)
    return { agent, items, running, documents, open, issues, present, visible }
  })
}

export type AgentActivity = ReturnType<typeof summarizeAgents>[number]
