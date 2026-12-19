// Keep the existing short labels for file lists. Storage accounting uses
// explicit binary units and one decimal place, including at exact multiples.
const compact = ['B', 'KB', 'MB', 'GB', 'TB']
const binary = ['B', 'KiB', 'MiB', 'GiB', 'TiB']
export function bytes(n: number | null, style: 'compact' | 'binary' = 'compact') {
  if (n == null || !Number.isFinite(n) || n < 0) return '大小未知'
  const units = style === 'binary' ? binary : compact
  let i = 0
  while (n >= 1024 && i < units.length - 1) {
    n /= 1024
    i++
  }
  const value = n.toFixed(i === 0 || (style === 'compact' && n >= 100) ? 0 : 1)
  return (style === 'binary' ? value : Number(value)) + ' ' + units[i]
}
