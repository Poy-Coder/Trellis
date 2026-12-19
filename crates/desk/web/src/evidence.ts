import type { Extracted } from './store'

// Codex uses the request instant (milliseconds) even when progress was
// updated later. Other clients order turns by sequence or message count.
// A historical request has its own event time in updated_at.
export const requestTime = (x: Pick<Extracted, 'agent' | 'updated_at' | 'topic_order'>) =>
  x.agent === 'codex' && x.topic_order ? x.topic_order : Date.parse(x.updated_at)

// Compare delivery identity before removing punctuation from human wording.
// An imprecise name can be useful for discovery, never for changing a status.
const version =
  /(?:^|[^\da-z])v?(\d+(?:\.\d+){1,3}(?:[-.]?(?:rc|alpha|beta|preview|dev|snapshot|canary|pre)(?:[.-]?\d+)*)?(?:[-+][a-z0-9][a-z0-9.-]*)?)(?![\da-z])/giu
const period =
  /(?:20\d\d年)?(?:第?[一二三四1-4]季度|第?\d+期|(?:\d{1,2}|[一二三四五六七八九十]{1,3})月)|20\d\d[-/]\d{1,2}(?:[-/]\d{1,2})?/g
const platform = /(?:windows|macos|linux|android|ios|win32|win64|x86_64|arm64|x64|安卓版|苹果端)/gi
const kind =
  /模板|范本|草稿|初稿|样稿|示例文件|样例|预览版?|测试版|候选版?|试用版|体验版|模拟器|副本|草案|草图|演示版|内测版|公测版|预发布|概念稿|样张|备份/g

function tokens(text: string, pattern: RegExp) {
  return new Set(Array.from(text.matchAll(pattern), (m) => (m[1] || m[0]).toLowerCase()))
}

export function sameDeliverable(request: string, evidence: string) {
  for (const pattern of [version, period, platform, kind]) {
    const expected = tokens(request, pattern)
    const observed = tokens(evidence, pattern)
    if (!expected.size && pattern !== kind) continue
    if (expected.size !== observed.size || [...expected].some((x) => !observed.has(x))) return false
  }
  return true
}

export const pathKey = (path: string) =>
  /^[a-z]:[\\/]/i.test(path) ? path.replaceAll('\\', '/').toLowerCase() : path

export function exportTarget(title: string) {
  const m = title
    .trim()
    .match(
      /^(?:请|帮我|麻烦|把)*(?:导出|生成|创建|保存)(?:文件)?[\s：:]*((?:[a-z]:[\\/]|\/(?!\/)).+\.(?:pdf|docx|pptx|xlsx|csv|png|mp4|html))$/i,
    )
  if (!m || /(?:^|[\\/])\.\.?(?:[\\/]|$)/.test(m[1]) || /[,，、；;\n]/.test(m[1])) return ''
  return pathKey(m[1])
}

export const personalCheck =
  /(?:等待?|由|需|要|请|给)?(?:本人|我|用户|客户|对方)(?:亲自|自行|手动|最终|再|来)?(?:真机|实机)?(?:确认|验收|实测|试用|测试|核对|签收|审核)|等我测/

// A release number with punctuation or a document qualifier is a meaningful
// part of an identity. Use this only within a previously established project.
export function subjectKey(text: string) {
  return JSON.stringify([
    text.toLowerCase().replace(/[^\p{L}\p{N}]/gu, ''),
    ...[version, period, kind].map((p) => [...tokens(text, p)].sort()),
  ])
}
