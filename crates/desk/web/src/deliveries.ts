import { sessionKey, sourceKey } from './identity'
import type { Data, Task } from './store'
import { pathKey, personalCheck } from './evidence'
import type { Observation } from './autoReview'
export type Delivery = {
  repo: string
  workspace: string
  version: string
  commit: string
  at: string
  stage: 'build_failed' | 'candidate' | 'publication_unverified' | 'published' | 'verified'
  assets: Record<string, string>
}
export const stages = {
  build_failed: '构建或测试未通过，需核对失败步骤',
  publication_unverified: '发布结果待核实，请检查标签和附件',
  candidate: 'Windows 候选包已构建并校验',
  published: '正式发布已核实，标签、提交与公开附件相符',
  verified: '事后复核通过，版本与公开附件相符',
}
export const rootKey = (s: string) => pathKey(s || '').replace(/[\\/]+$/, '')
export function deliveryMatches(t: Task, r: Delivery, workspace: string) {
  if (!workspace || rootKey(workspace) !== rootKey(r.workspace) || r.repo !== 'Poy-Coder/Trellis')
    return false
  const text = t.title.trim()
  const versions = Array.from(
    text.matchAll(/(?:^|[^\da-z])v?(\d+\.\d+\.\d+(?:[.+-][a-z0-9.-]+)?)(?![\da-z])/gi),
    (m) => m[1],
  )
  if (
    versions.length !== 1 ||
    versions[0] !== r.version ||
    personalCheck.test(text) ||
    t.continuation?.review?.covers.length
  )
    return false
  // Only single-stage requests for this workspace. A composite request
  // remains open even if one of its stages has independently been verified.
  const rest = text
    .toLowerCase()
    .replace(r.version, '')
    .replace(
      /trellis|github|windows|x64|macos|arm64|本地|本机|版本|新版|正式版|正式|安装包|安装程序|请|帮我|直接|到|上|的|[·\s，。:：！!v-]/g,
      '',
    )
  if (/macos/i.test(text) && r.stage === 'candidate') return false
  if (r.stage === 'candidate')
    return /^(?:构建|生成|打包)(?:候选包?|包)?$/.test(rest) && !/正式|发布/.test(text)
  if (r.stage === 'published')
    return /^(?:发布|发版|公开发布)$/.test(rest) && !/候选|测试版/.test(text)
  if (r.stage === 'verified')
    return /^(?:核对|校验|核验|复核)(?:发布|附件|公开附件|发布附件)$/.test(rest)
  return false
}
export function localDeliveries(
  data: Data,
  tasks: Task[],
  collect: (t: Task, e: Observation) => void,
) {
  if (!data.activity?.deliveries?.length || data.activity.delivery_error) return
  const sessions = new Map(data.sessions.map((s) => [sessionKey(s), s.workspace]))
  const path = (t: Task) =>
    sessions.get(sourceKey(t.driver_agent, t.session_ref)) ||
    t.continuation?.review?.workspace ||
    ''
  const handled = new Set<string>()
  for (const r of [...data.activity.deliveries].sort(
    (a, b) => Date.parse(a.at) - Date.parse(b.at),
  )) {
    const key = JSON.stringify([r.version, r.stage, r.commit, r.assets])
    if (handled.has(key)) continue
    handled.add(key)
    const matches = tasks.filter(
      (t) => Date.parse(r.at) > Date.parse(t.updated_at) && deliveryMatches(t, r, path(t)),
    )
    if (matches.length !== 1) continue
    collect(matches[0], {
      kind: 'done',
      text: 'Trellis v' + r.version + ' · ' + stages[r.stage] + ' · ' + r.commit.slice(0, 10),
      at: r.at,
      seen: r.at,
      workspace: r.workspace,
      source: 'release:' + r.commit,
      files: Object.keys(r.assets),
      precision: 'event',
    })
  }
}
