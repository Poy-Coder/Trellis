import { useState, type ReactNode } from 'react'

// Search, counts and bulk actions always run on the complete result. Only
// rendering is bounded. Keep independent limits for adjacent lists and lanes.
export function PagedList<T>({
  items,
  step,
  initial = step,
  scope = '',
  unit = '项',
  label = '',
  className = 'more',
  children,
}: {
  items: readonly T[]
  step: number
  initial?: number
  scope?: string
  unit?: string
  label?: string
  className?: string
  children: (row: T, index: number) => ReactNode
}) {
  const [page, show] = useState({ scope, count: initial })
  const count = page.scope === scope ? page.count : initial
  const remaining = items.length - count
  return (
    <>
      {items.slice(0, count).map(children)}
      {remaining > 0 && (
        <button
          type="button"
          className={className}
          onClick={() => show({ scope, count: count + step })}
        >
          更多{label} · 还剩 {remaining} {unit}
        </button>
      )}
    </>
  )
}
