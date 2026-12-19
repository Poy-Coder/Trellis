import type { Data } from './store'

// An absent section is reusable only if the service returned the exact
// revision this request supplied. Empty arrays and explicit nulls are data.
export function restoreSnapshot(next: Data, prior?: Data) {
  if (prior?.sections && next.sections) {
    const reuse = <K extends keyof Data>(key: K) => {
      if (
        !Object.hasOwn(next, key) &&
        Object.hasOwn(prior, key) &&
        prior.sections?.[key] === next.sections?.[key]
      )
        next[key] = prior[key]
    }
    for (const key of Object.keys(next.sections)) reuse(key as keyof Data)
  }
  next.hub.memory_docs ??= prior?.hub.memory_docs || []
  next.capabilities ??= prior?.capabilities
  return next
}
