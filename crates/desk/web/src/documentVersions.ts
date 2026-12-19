import type { Artifact } from './artifacts'

export type DocumentInfo = {
  ext: string
  state: 'completed' | 'active' | 'ended' | 'unknown'
  guard: '' | 'kept' | 'shared' | 'incomplete' | 'active' | 'reserved'
  revision: string
}
export type Version = {
  file: Artifact & { document: DocumentInfo }
  title: string
  label: string
  backup: boolean
  directory: string
  group: string
}
export type Family = {
  id: string
  title: string
  directory: string
  versions: Version[]
  newest: number
  size: number
  completed: boolean
  lone: boolean
}
export type Purpose = 'trace' | 'archive' | 'discard'
export const purposes: Record<Purpose, string> = {
  trace: '查明用途',
  archive: '整理归档',
  discard: '申请删除',
}

const copyFolder =
  /^(?:backups?|[._-]?bak|备份(?:文件|目录)?|历史版本)(?:[ _.-]*(?:20\d{2}[-_.]?\d{2}[-_.]?\d{2})(?:[ _.-]?\d{4,6})?)?$/i
const separator = /[ _·.–—-]+$/
const prefix =
  /^(?:copy(?: \(\d{1,3}\))? of |backup[ ._-]+|(?:副本|备份|拷贝|复制)(?:[ (（]\d{1,3}[)）]?)?[ ·._—-]+)/i
const duplicate =
  /(?:[ _·.–—-]+(?:copy|backup|bak|old)(?:[ _-]*\d{1,3})?|(?:的)?(?:备份(?:文件|版)?|副本|拷贝|复制件)(?:[ _-]*\d{1,3})?)(?:[ _.-]*(?:20\d{2}[-_.]?\d{2}[-_.]?\d{2})(?:[ _.-]?\d{4,6})?)?$/i
const numbered = /[(（]\s*\d{1,3}\s*[)）]$/
const revision =
  /(?:[ _·.–—-]+(?:draft|revised|edited|updated|final|rev[ _-]?\d{1,3}|clean)|(?:第[一二三四五六七八九十百\d]{1,3}版|初稿|草稿|终稿|定稿|(?:最终|正式|更新|修订|修改|修正|修复|优化|精简|调整|排版|校对|润色|美化|审阅|送审|审核|改进|原始|原|旧|新)(?:版(?:本)?|稿)))(?:[ _-]?\d{1,3})?$/i
const version =
  /(?:[ _·.–—-]+|(?<=[\u3400-\u9fff]))(?:v(?:er(?:sion)?)?|版本)[ ._-]?\d{1,3}(?:\.\d{1,3}){0,3}(?:版|稿)?$/i
const plainRevision = /[ _·.–—-]+(?:修订|修改|更新|优化|排版|修正|重排|校对|修复|美化|润色|调整)$/
const bracketed = /[（(\[【]([^()（）【】[\]]{1,28})[）)\]】]$/
const dateTail = /([ _.-]+20\d{2}[-_.]?\d{2}[-_.]?\d{2})$/
// An annotated version is weaker evidence than a plain "-v2". Require the
// exact base document in the same folder and format. Never strip a first
// business date, a language, platform or audience just to make a match.
const annotated =
  /[ _·.–—-]+(?:(?:bak|backup|备份)[._ -]*20\d{2}[-_.]?\d{2}[-_.]?\d{2}(?:[._ -]?\d{4,6})?[._ -]+|(?:v|版本)\d{1,3}(?:\.\d{1,3}){0,3}[._ -]*)([\p{L}][\p{L} _-]{0,23})$/iu
const separateEdition =
  /[中英法俄日韩德西]文|[双多]语|翻译|简体|繁体|内[部用]|外[部用]|学生|教师|客户|公开|保密|手机|电脑|桌面|移动|[a-z]{2,}/i
const fileTime = (v: Version) => Date.parse(v.file.modified_at || '') || 0

export function folderChoices(rows: Artifact[]) {
  const options = new Map<string, NonNullable<Artifact['folder']>>()
  for (const f of rows) {
    if (!f.document || !f.stamp || f.folder || !f.exists) continue
    const dir = f.path.slice(0, Math.max(f.path.lastIndexOf('/'), f.path.lastIndexOf('\\'), 0))
    if (!dir || /^[a-z]:$/i.test(dir) || /(?:^|[\\/])(?:\.|node_modules(?:[\\/]|$))/i.test(dir))
      continue
    if (!options.has(dir)) options.set(dir, { id: f.id, stamp: f.stamp })
  }
  return options
}

// A date, an ordinal, a similar prefix, or equal sizes are never enough.
// Strip a short chain of explicit markers. Keep task dates on both sides.
function parseName(input: string) {
  let text = input.normalize('NFKC').trim()
  let backup = false
  let label = ''
  let tail = ''
  for (let i = 0; i < 8; i++) {
    let match: RegExpMatchArray | null
    const before = text
    if ((match = text.match(prefix))) {
      text = text.slice(match[0].length)
      backup = true
    } else if ((match = text.match(numbered)) || (match = text.match(duplicate))) {
      text = text.slice(0, match.index)
      backup = true
    } else if (
      (match = text.match(version)) ||
      (match = text.match(revision)) ||
      (match = text.match(plainRevision))
    ) {
      text = text.slice(0, match.index)
    } else if (
      (match = text.match(bracketed)) &&
      [duplicate, revision, version, plainRevision].some(
        (re) =>
          re.test(' ' + match![1]) && (' ' + match![1]).match(re)![0].trim() === match![1].trim(),
      )
    ) {
      text = text.slice(0, match.index)
      backup ||= duplicate.test(' ' + match[1])
    } else if (!tail && (match = text.match(dateTail))) {
      tail = match[1]
      text = text.slice(0, match.index)
      continue
    } else break
    text = text.replace(separator, '').trim()
    if (!text || text === before) {
      text = before
      break
    }
    label ||= match![0].replace(/^[ _·.–—-]+|[ _·.–—-]+$/g, '')
  }
  return { base: text + tail, backup, label }
}

export function asVersion(row: Artifact, originals?: Set<string>): Version | undefined {
  const doc = row.document
  if (!doc || !row.exists || !row.path || !row.name || /^(?:~\$|\.~lock\.|\.)/.test(row.name))
    return
  const normalized = row.path.replaceAll('\\', '/')
  let directory = normalized.slice(0, normalized.lastIndexOf('/'))
  if (!directory) return
  const ext = '.' + doc.ext.toLowerCase()
  const offset = row.name.toLowerCase().lastIndexOf(ext)
  if (offset <= 0) return
  const wrapped = row.name.slice(offset + ext.length)
  const stem = row.name.slice(0, offset).normalize('NFKC').trim()
  let name = parseName(stem)
  const parent = directory.lastIndexOf('/')
  const inBackup = parent > 1 && copyFolder.test(directory.slice(parent + 1))
  if (inBackup) directory = directory.slice(0, parent)
  const key = (base: string) =>
    JSON.stringify([
      /^[A-Za-z]:/.test(directory) ? directory.toLowerCase() : directory,
      doc.ext,
      base.toLowerCase(),
    ])
  const note = originals && stem.match(annotated)
  if (note && !separateEdition.test(note[1])) {
    const base = stem.slice(0, note.index).trim()
    if (base.length >= 2 && originals?.has(key(base))) {
      name = {
        base,
        label: note[0].replace(/^[ _·.–—-]+/g, ''),
        backup: /bak|backup|备份/i.test(note[0]),
      }
    }
  }
  const backup = !!wrapped || name.backup || inBackup
  const base = name.base
  if (!base || !/[a-z0-9\u3400-\u9fff\p{L}]/iu.test(base)) return
  const group = key(base)
  return {
    file: { ...row, document: doc },
    title: base + ext,
    label: wrapped ? '备份后缀' : inBackup ? '备份目录' : name.label,
    backup,
    directory,
    group,
  }
}

export function documentFamilies(rows: Artifact[], sort = 'latest') {
  const byName = new Map<string, Version[]>()
  const seen = new Set<string>()
  const originals = new Set<string>()
  const parsed: Version[] = []
  for (const f of rows) {
    if (seen.has(f.id)) continue
    const v = asVersion(f)
    if (!v) continue
    seen.add(f.id)
    if (!v.label) originals.add(v.group)
    parsed.push(v)
  }
  for (const parsedVersion of parsed) {
    const v = annotated.test(
      parsedVersion.file.name.slice(0, parsedVersion.file.name.lastIndexOf('.')).normalize('NFKC'),
    )
      ? (asVersion(parsedVersion.file, originals) ?? parsedVersion)
      : parsedVersion
    const family = byName.get(v.group)
    if (family) family.push(v)
    else byName.set(v.group, [v])
  }
  const result: Family[] = []
  for (const [id, versions] of byName) {
    const lone = versions.length === 1
    if (lone ? !versions[0].backup : !versions.some((v) => !!v.label)) continue
    versions.sort(
      (a, b) =>
        fileTime(b) - fileTime(a) ||
        a.file.name.localeCompare(b.file.name, 'zh-CN', { numeric: true }),
    )
    const root = versions.find((v) => !v.label) || versions[0]
    const completed =
      versions.some((v) => v.file.document.state === 'completed') &&
      !versions.some((v) => v.file.document.state === 'active')
    result.push({
      id,
      title: lone ? root.file.name : root.title,
      directory: lone ? root.file.path.slice(0, -root.file.name.length - 1) : root.directory,
      versions,
      lone,
      completed,
      newest: fileTime(versions[0]),
      size: versions.reduce((s, v) => s + (v.file.size || 0), 0),
    })
  }
  return result.sort(
    (a, b) =>
      (sort === 'largest'
        ? b.size - a.size
        : sort === 'oldest'
          ? a.newest - b.newest
          : sort === 'latest'
            ? b.newest - a.newest
            : 0) ||
      Number(b.completed) - Number(a.completed) ||
      Number(a.lone) - Number(b.lone) ||
      b.versions.length - a.versions.length ||
      b.newest - a.newest ||
      a.title.localeCompare(b.title, 'zh-CN'),
  )
}

export const sourceKey = (file: Artifact) =>
  JSON.stringify([file.owner, file.thread, file.project, file.group_ref])
export function batches(versions: Version[]) {
  const byOrigin = new Map<string, Version[]>()
  for (const v of versions) {
    const key = sourceKey(v.file)
    const group = byOrigin.get(key)
    if (group) group.push(v)
    else byOrigin.set(key, [v])
  }
  return [...byOrigin.values()]
}
export const pickRef = (v: Version) => ({
  id: v.file.id,
  stamp: v.file.stamp,
  revision: v.file.document.revision,
})
export const versionKey = (v: Version) => JSON.stringify(pickRef(v))

export const guardLabel = {
  kept: '手动保留',
  shared: '多处引用',
  active: '仍有关联用途',
  reserved: '交付或受保护位置',
  incomplete: '依据不全',
  '': '',
}
export const usageLabel = {
  completed: '关联任务已完成',
  active: '在用或仍需维护',
  ended: '会话已结束',
  unknown: '任务状态待核实',
}
export const formatLabel = (ext: string) =>
  /^(docx?|docs|docm|wps)$/.test(ext)
    ? 'Word'
    : /^(xlsx?|xlxs|xls[mb]|et)$/.test(ext)
      ? 'Excel'
      : /^(pptx?|pptm|ppsx?|dps)$/.test(ext)
        ? 'PPT'
        : /^(md|markdown|mdown)$/.test(ext)
          ? 'Markdown'
          : /^(m?html?)$/.test(ext)
            ? 'HTML'
            : ext.toUpperCase()

export function sameSize(rows: Version[]) {
  const counts = new Map<number, number>()
  for (const { file: f } of rows)
    if (f.size !== null) counts.set(f.size, 1 + (counts.get(f.size) || 0))
  return rows.filter(({ file: f }) => f.size !== null && counts.get(f.size)! > 1)
}

// Explicit shortcut only. Select only marked backups and copies, never a
// plain revision or a final draft. Retain at least one file per equal set.
export function identicalExtras(rows: Version[], sets: string[][], occupied: Set<string>) {
  const picks: Version[] = []
  for (const equal of sets) {
    const members = rows.filter((v) => equal.includes(v.file.id))
    if (members.length !== equal.length || members.length < 2) continue
    const anchor = members.find((v) => v.file.kept) || members.find((v) => !v.backup) || members[0]
    for (const v of members)
      if (
        v !== anchor &&
        v.backup &&
        !v.file.document.guard &&
        !occupied.has(v.file.id) &&
        picks.length < 16
      )
        picks.push(v)
  }
  return picks
}
