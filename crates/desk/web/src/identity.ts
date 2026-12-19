import type { Data, Task } from './store'

// Stable wire keys for in-memory joins and persisted local marks. A client
// ID is only unique within its own source. Keep the v0.17 tuple encoding.
export function sourceKey(agent?: string, id?: string) {
  return JSON.stringify([agent, id])
}

export const sessionKey = (s: { agent: string; id: string }) => sourceKey(s.agent, s.id)
export const linkKey = (r: { agent: string; session: string }) => sourceKey(r.agent, r.session)

export function autoTaskId(agent: string, session: string, key: string) {
  return 'auto:' + JSON.stringify([agent, session, key])
}

// Direct links determine which Hub tasks already represent local items.
// Inferred evidence is only used for display and never suppresses a task.
export function directSessionKeys(task: Task, links: Data['local']['links'] = []) {
  const keys = new Set(links.map(linkKey))
  if (task.driver_agent && task.session_ref)
    keys.add(sourceKey(task.driver_agent, task.session_ref))
  return keys
}

export function indexById<T extends { id: string }>(items: T[]) {
  return new Map(items.map((row) => [row.id, row]))
}

export function addToGroup<T, K>(groups: Map<K, T[]>, key: K, item: T) {
  const group = groups.get(key)
  if (group) group.push(item)
  else groups.set(key, [item])
}

export function groupBy<T, K>(items: T[], key: (item: T) => K) {
  const result = new Map<K, T[]>()
  for (const item of items) addToGroup(result, key(item), item)
  return result
}
