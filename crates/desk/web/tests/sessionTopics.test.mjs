import { strict as assert } from 'node:assert'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'
import { buildSync } from 'esbuild'

const { outputFiles } = buildSync({
  stdin: {
    resolveDir: fileURLToPath(new URL('../src/', import.meta.url)),
    contents:
      "export {index,itemTitle,originalTitle} from './store'; export {runTool} from './managerTools'; export {prepareHandoff} from './handoff'",
  },
  bundle: true,
  write: false,
  format: 'esm',
  loader: { '.css': 'empty' },
  banner: {
    js: "const document={querySelector:()=>({content:'test'})};const fetch=()=>{throw Error('Unexpected network call')}",
  },
})
const { index, itemTitle, originalTitle, runTool, prepareHandoff } = await import(
  'data:text/javascript;base64,' + Buffer.from(outputFiles[0].contents).toString('base64')
)

const updated_at = '2026-12-17T09:00:00Z'
const older = '2026-12-16T09:00:00Z'
const title = '采购讨论'
const agents = [
  { id: 'codex', name: 'Codex' },
  { id: 'dsh', name: 'DSH' },
]
const first = {
  agent: 'codex',
  session: 'shared',
  key: 'first',
  title: '核对采购清单',
  source: '执行计划',
  blocked: true,
  status: 'doing',
  topic_order: 1,
  updated_at,
}
const next = {
  ...first,
  key: 'next',
  title: '部署公司主页',
  source: '用户请求',
  blocked: false,
  status: '',
  topic_order: 2,
  updated_at: older,
}
function fixture() {
  return {
    hub: {
      server: { demo: false },
      agents,
      tasks: [],
      projects: [],
      branches: [],
      inbox: [],
      memory_docs: [],
      task_dependencies: [],
      task_events: [],
    },
    local: { notes: [], marks: [], links: [], flags: {}, pauses: {}, upkeep: [] },
    feed_docs: [],
    feeds: [],
    jobs: [],
    sessions: agents.map(({ id: agent }) => ({
      agent,
      id: 'shared',
      title,
      state: 'active',
      detail: '',
      workspace: '',
      updated_at,
    })),
    extracted: [first, next],
  }
}

test('new subject wins over a more recently updated blocked plan, preserving both tasks', () => {
  const data = fixture()
  const d = index(data)
  const [s, other] = d.sessions
  assert.equal(itemTitle(s), next.title)
  assert.equal(originalTitle(s), title)
  assert.equal(itemTitle(other), title)
  assert.equal(data.sessions[0].topic, undefined)
  const [current, old] = d.sessionTasks(s)
  assert.equal(current.id, s.topicTask)
  assert.equal(current.status, 'unsure')
  assert.equal(old.blocked, true)
  assert.equal(d.sessionTasks(other).length, 0)
  for (const q of [title, first.title, next.title]) assert.ok(d.sessionMatch(s, q))
  data.local.pauses[old.id] = { note: '稍后复核', at: updated_at }
  data.local.flags[current.id] = 'done'
  const refreshed = index(data)
  assert.equal(itemTitle(refreshed.sessions[0]), next.title)
  assert.equal(refreshed.sessionTasks(s)[0].status, 'done')
  assert.equal(refreshed.sessionTasks(s)[1].pause.note, '稍后复核')
  data.local.flags[current.id] = 'hidden'
  const hidden = index(data)
  assert.equal(itemTitle(hidden.sessions[0]), first.title)
  data.extracted = []
  assert.equal(itemTitle(index(data).sessions[0]), title)
})

test('matching Hub task keeps its own identity and a manual link does not change another title', () => {
  const data = fixture()
  data.hub.tasks.push({
    id: 'published',
    title: next.title,
    driver_agent: next.agent,
    session_ref: next.session,
    status: 'review',
    updated_at,
    labels: [],
  })
  data.local.links.push({ agent: 'dsh', session: 'shared', task: 'published' })
  const d = index(data)
  assert.equal(d.recent.length, 2)
  assert.equal(d.sessions[0].topicTask, 'published')
  assert.equal(d.sessionTasks(d.sessions[0])[0].status, 'review')
  assert.equal(itemTitle(d.sessions[1]), title)
  assert.equal(d.taskSessions(d.recent.find((t) => t.id === 'published')).length, 2)
  assert.equal(
    runTool(d, 'dsh', { name: 'list_sessions', args: { query: next.title } }).items.length,
    0,
  )
})

test('assistant finds current, original and earlier subjects with the original session ID', () => {
  const d = index(fixture())
  for (const query of [title, next.title, first.title]) {
    const name = query === first.title ? 'locate_session' : 'list_sessions'
    const rows = runTool(d, 'codex', { name, args: { query } }).items
    assert.equal(rows.length, 1)
    assert.equal(rows[0].title, next.title)
    assert.deepEqual(rows[0].panel, { type: 'session', agent: 'codex', sid: 'shared' })
  }
})

test('WorkBuddy and Doubao keep separate tasks, search results and handoffs for shared IDs', () => {
  const data = fixture()
  data.hub.agents = [{ id: 'workbuddy', name: 'WorkBuddy' }]
  data.feeds = [{ id: 'doubao', name: '豆包工作' }]
  data.sessions = data.sessions.map((s, i) => ({ ...s, agent: i ? 'doubao' : 'workbuddy' }))
  data.extracted = [
    { ...first, agent: 'workbuddy' },
    { ...first, agent: 'doubao', title: '撰写市场分析' },
    { ...next, agent: 'doubao', title: '复核财务报表' },
  ]
  data.feed_docs.push({
    source_id: 'doubao',
    title: '格式',
    content: '按季度汇总',
    captured_at: updated_at,
  })
  const d = index(data)
  const [wb, db] = d.sessions
  assert.equal(itemTitle(wb), first.title)
  assert.equal(itemTitle(db), '复核财务报表')
  assert.equal(originalTitle(db), title)
  assert.equal(d.sessionTasks(wb).length, 1)
  const [current, earlier] = d.sessionTasks(db)
  for (const query of ['豆包', 'Doubao']) {
    assert.deepEqual(
      d.sessions.filter((s) => d.sessionMatch(s, query)),
      [db],
    )
    assert.equal(d.taskMatch(current, query), true)
    assert.equal(d.docMatch(d.docs[0], query), true)
  }
  assert.equal(d.inAgent(current, 'workbuddy'), false)
  assert.equal(d.inAgent(current, 'doubao'), true)
  const packet = prepareHandoff(d, { type: 'handoff', id: earlier.id })
  assert.equal(packet.agent, '豆包工作')
  assert.equal(packet.title, '撰写市场分析')
  assert.equal(packet.shared, true)
  assert.equal(packet.sessionTitle, '')
})

test('feeds without turn order need distinct timestamps to select a new subject', () => {
  const data = fixture()
  data.extracted = data.extracted.map((x) => ({ ...x, topic_order: 0 }))
  assert.equal(itemTitle(index(data).sessions[0]), first.title)
  data.extracted[1].updated_at = updated_at
  assert.equal(itemTitle(index(data).sessions[0]), title)
})

test('handoff of an older subject omits unrelated session notes and first-title context', () => {
  const data = fixture()
  const old = index(data).recent.find((t) => t.title === first.title)
  const note = {
    id: 'deployment',
    source_id: 'codex',
    session: 'shared',
    captured_at: updated_at,
    title: next.title,
    content: '检查域名解析',
  }
  data.local.notes.push(note, {
    ...note,
    id: 'invoice',
    task: old.id,
    title: '采购备注',
    content: '核对发票',
  })
  const f = prepareHandoff(index(data), { type: 'handoff', id: old.id })
  assert.equal(f.shared, true)
  assert.equal(f.title, first.title)
  assert.equal(f.sessionTitle, '')
  assert.deepEqual(f.notes, ['采购备注 · 核对发票'])
})
