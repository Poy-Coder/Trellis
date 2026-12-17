import type { Panel } from './store'

// Local pointers are UI-only. Only "context", reviewed separately, may be
// passed back to the model. No source objects or database keys travel with it.
export type Source = {
  panel: Panel
  agent?: string
  title: string
  label: string
  detail: string
  at: string
  session?: Panel
}
export type Brief = { summary: string; items: Source[]; context: string }
