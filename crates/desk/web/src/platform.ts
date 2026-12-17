export const mac = typeof navigator !== 'undefined' && /Mac/.test(navigator.platform)
export const modifier = mac ? '⌘' : 'Ctrl'
