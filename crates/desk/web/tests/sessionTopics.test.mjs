import { strict as assert } from 'node:assert'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'
import { buildSync } from 'esbuild'

const { outputFiles } = buildSync({
  stdin: {
    resolveDir: fileURLToPath(new URL('../src/', import.meta.url)),
    contents:
      "export {index,itemTitle,originalTitle} from './store'; export {stable} from './upkeepModel'; export {runTool} from './managerTools'; export {prepareHandoff} from './handoff'",
  },
  bundle: true,
  write: false,
  format: 'esm',
  loader: { '.css': 'empty' },
  banner: {
    js: "const document={querySelector:()=>({content:'test'})};const fetch=()=>{throw Error('Unexpected network call')}",
  },
})
const { index, itemTitle, originalTitle, runTool, prepareHandoff, stable } = await import(
  'data:text/javascript;base64,' + Buffer.from(outputFiles[0].contents).toString('base64')
)

const updated_at = '2026-12-17T09:00:00Z'
const older = '2026-12-16T09:00:00Z'

test('work recorded only in project memory appears once with its original date and survives refresh', () => {
  const data = fixture()
  const m = {
    id: 'snapshot-1',
    source_id: 'codex',
    workspace: 'office',
    rel_path: 'memory/topics/device.md',
    title: '示例设备（Garmin）— 项目记忆',
    captured_at: updated_at,
    content:
      '## 2026-09-01 开发\n- [ ] 准备样机\n## 2026-11-07 设备验证\n### 待办（等我测完样机）\n- 验证温度单位切换\n- 检查读数精度',
  }
  data.hub.memory_docs = [m]
  const tasks = () => index(data).recent.filter((t) => t.continuation)
  const [t] = tasks()
  assert.equal(tasks().length, 2)
  assert.equal(tasks()[1].next_action, '准备样机')
  assert.match(t.title, /佳明.*设备验证.*等待实测/)
  assert.match(t.next_action, /等待本人实测.*温度单位/)
  assert.equal(t.status, 'todo')
  assert.equal(new Date(t.updated_at).getMonth(), 10)
  assert.equal(new Date(t.updated_at).getDate(), 7)
  assert.equal(index(data).taskSessions(t).length, 0)
  const [proposal] = index(data).upkeep.filter((u) => u.title === '示例设备')
  assert.equal(proposal, undefined)
  m.id = 'snapshot-2'
  assert.equal(tasks()[0].id, t.id)
  assert.equal(tasks()[0].continuation.memory.id, m.id)
  data.local.flags[t.id] = 'done'
  assert.equal(tasks()[0].status, 'done')
  data.local.flags[t.id] = 'hidden'
  assert.equal(tasks().length, 1)
  assert.equal(tasks()[0].next_action, '准备样机')
  assert.equal(index(data).hidden[0].id, t.id)
  m.content += '\n## 2026-11-08 真机验收已完成'
  assert.equal(index(data).hidden.length, 0)
})

test('current unchecked actions are distinct, closed, quoted, journal and private lines do not trigger work', () => {
  const data = fixture()
  const m = {
    id: 'profile',
    source_id: 'codex',
    workspace: 'office',
    title: '示范工具项目',
    captured_at: updated_at,
    content:
      '## 待办\n- [x] 原型验证\n- [ ] 修复导出\n- [ ] 测试升级\n- [ ] token=abc123\n> 下一步：引用的历史要求\n~~~\n下一步：示例操作\n~~~',
  }
  data.hub.memory_docs = [m]
  const active = () => index(data).recent.filter((t) => t.continuation)
  assert.deepEqual(
    active().map((t) => t.next_action),
    ['修复导出', '测试升级'],
  )
  m.content += '\n- [x] 修复导出'
  assert.deepEqual(
    active().map((t) => t.next_action),
    ['测试升级'],
  )
  m.rel_path = 'memory/2026-09-03.md'
  assert.deepEqual(active(), [])
  delete m.rel_path
  m.content += '\n项目已完成'
  assert.deepEqual(active(), [])
})

test('an explicit session next step fills a missing task or upgrades an unsure request only once', () => {
  const data = fixture()
  const s = data.sessions[0]
  data.extracted = []
  s.detail = '已导出第一稿。下一步：等客户确认版式后提交'
  const [t] = index(data).recent
  assert.equal(t.status, 'todo')
  assert.equal(t.next_action, '等客户确认版式后提交')
  data.extracted = [{ ...first, status: '', blocked: false }]
  const known = index(data).recent
  assert.equal(known.length, 1)
  assert.equal(known[0].status, 'todo')
  data.local.flags[known[0].id] = 'done'
  assert.equal(index(data).recent[0].status, 'done')
  data.local.flags[known[0].id] = 'hidden'
  assert.equal(index(data).recent.length, 0)
  data.extracted = []
  s.detail = '本轮结束'
  assert.equal(index(data).recent.length, 0)
})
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

const observation = (kind, text, extra = {}) => ({
  agent: 'codex',
  session: 'shared',
  files: [],
  kind,
  text,
  at: updated_at,
  seen: updated_at,
  ...extra,
})

test('incremental receipts match one subject and honor later corrections, local choices and partial work', () => {
  const data = fixture()
  data.extracted = [{ ...first, blocked: false }, { ...next }]
  const result = () => index(data).recent.find((t) => t.title === next.title)
  const event = observation('done', '已完成部署公司主页')
  data.activity = { events: [event] }
  assert.equal(result().status, 'done')
  assert.equal(index(data).recent.find((t) => t.title === first.title).status, 'doing')
  assert.equal(next.status, '')
  const { id } = result()
  data.local.flags[id] = 'doing'
  assert.equal(result().status, 'doing')
  delete data.local.flags[id]
  data.local.pauses[id] = { at: older, note: '等回复' }
  assert.equal(result().status, 'unsure')
  delete data.local.pauses[id]
  data.activity.events.push(observation('open', '部署公司主页仍需返工'))
  assert.equal(result().status, 'todo')
  for (const text of [
    '部署公司主页已完成初稿，仍需修改',
    '部署公司主页已完成，但还有问题',
    '部署公司主页已完成？',
    '已完成另一个项目',
    '已完成',
  ]) {
    data.activity.events = [observation('done', text)]
    assert.equal(result().status, 'unsure')
  }
  data.activity.events = [
    observation('done', '已完成部署公司主页', { path: 'memory/2026-10-01.md' }),
  ]
  assert.equal(result().status, 'unsure')
  data.extracted.push({ ...next, agent: 'dsh' })
  data.activity.events = [event]
  assert.ok(index(data).recent.every((t) => !t.receipt))
})

test('new daily journal actions get a stable id, close on explicit check and survive subsequent refresh', () => {
  const data = fixture()
  const origin = {
    agent: 'codex',
    workspace: 'office',
    path: 'memory/2026-12-17.md',
    session: '',
    context: '2026-12-17',
  }
  const todo = observation('todo', '提交十二月采购对账表', origin)
  const checked = observation('checked', todo.text, origin)
  data.activity = { events: [todo, todo] }
  const tasks = () => index(data).recent.filter((t) => t.continuation)
  assert.equal(tasks().length, 1)
  const id = tasks()[0].id
  data.activity.events.push(checked)
  assert.equal(tasks()[0].status, 'done')
  assert.equal(tasks()[0].id, id)
  data.local.flags[id] = 'hidden'
  assert.equal(tasks().length, 0)
})

test('new build does not prove device acceptance and a dated follow-up can resolve a reviewed stage', () => {
  const data = fixture()
  const item = {
    agent: 'codex',
    key: 'review-device',
    session: 'shared',
    workspace: '',
    path: '',
    covers: [],
    files: ['D:/device/out.prg'],
    day: '2026-11-01',
    title: '码表工具 · R1–R7 真机验收',
    status: 'todo',
    next: '等待真机验收',
    evidence: '已交付',
  }
  data.review = { as_of: '2026-12-16', items: [item] }
  data.activity = {
    events: [
      observation('file', 'out.prg', { files: ['D:\\device\\out.prg'] }),
      observation('done', '码表工具已生成交付包'),
    ],
  }
  const task = () => index(data).recent.find((t) => t.continuation)
  assert.equal(task().status, 'todo')
  assert.equal(task().fileUpdate.text, 'out.prg')
  data.activity.events.push(observation('done', '码表工具 R1–R7 真机验收通过', { agent: 'dsh' }))
  assert.equal(task().status, 'done')
  assert.equal(index(data).taskSessions(task()).length, 2)
  assert.equal(item.status, 'todo')
  item.status = 'done'
  data.activity.events.push(observation('open', '码表工具 R1–R7 真机验收失败'))
  assert.equal(task().status, 'todo')
})

test('only a new nonempty verified output at the exact requested path can complete a pure export', () => {
  const data = fixture()
  data.extracted = [{ ...next, title: '导出 D:/reports/final.pdf' }]
  data.activity = { events: [observation('file', 'final.pdf', { files: ['D:/other/final.pdf'] })] }
  const result = () => index(data).recent[0]
  assert.equal(result().status, 'unsure')
  data.activity.events.push(observation('file', 'final.pdf', { files: ['D:/reports/final.pdf'] }))
  assert.equal(result().status, 'done')
  data.extracted[0].title = '导出 D:/reports/final.pdf 并报送'
  assert.equal(result().status, 'unsure')
})

test('a review keeps local decisions and suppresses only the covered steps of the same source', () => {
  const data = fixture()
  const m = {
    source_id: 'codex',
    workspace: 'office',
    rel_path: 'memory/topics/device.md',
    id: '1',
    title: '设备项目',
    captured_at: updated_at,
    content: '- [ ] 评审设计\n- [ ] 评审后开工',
  }
  data.hub.memory_docs = [m]
  const hints = () => index(data).recent.filter((t) => t.continuation)
  const [first, second] = hints()
  data.review = {
    as_of: '2026-12-17',
    items: [
      {
        key: first.found.key,
        covers: [second.found.key],
        agent: 'codex',
        session: 'shared',
        day: '2026-11-12',
        status: 'todo',
        title: '评审后再开工',
        evidence: '已交设计稿',
        next: '核对设计稿并决定是否开工',
        path: m.rel_path,
        workspace: m.workspace,
        files: [],
      },
    ],
  }
  assert.equal(hints().length, 1)
  const [t] = hints()
  assert.equal(t.id, first.id)
  assert.equal(t.continuation.memory.id, '1')
  assert.equal(index(data).taskSessions(t).length, 1)
  assert.equal(t.summary, '已交设计稿')
  data.local.flags[first.id] = 'done'
  data.local.flags[second.id] = 'todo'
  assert.equal(hints().find((x) => x.id === t.id).status, 'done')
  assert.equal(hints().find((x) => x.id === second.id).status, 'todo')
  m.content = '- [x] 评审设计\n- [ ] 评审后开工'
  assert.deepEqual(
    hints().map((x) => x.id),
    [second.id],
  )
  delete data.local.flags[first.id]
  data.activity = {
    events: [
      observation('checked', '评审设计', { session: '', workspace: m.workspace, path: m.rel_path }),
    ],
  }
  // The checkbox alone cannot settle a grouped follow-up.
  assert.equal(hints().length, 1)
  data.review.items[0].covers = []
  assert.equal(hints().find((x) => x.id === first.id).status, 'done')
  data.review.items[0].status = 'done'
  data.activity.events = []
  assert.equal(hints().find((x) => x.id === first.id).status, 'done')
})

test('history distinguishes a finished stage, an uncertain handoff and work without an active thread', () => {
  const data = fixture()
  data.review = {
    as_of: '2026-12-17',
    items: ['done', 'unsure', 'todo'].map((status) => ({
      key: 'review-' + status,
      covers: [],
      agent: 'codex',
      session: 'archived',
      day: '2026-10-01',
      status,
      title: '工作 ' + status,
      next: '阶段 ' + status,
      evidence: '十月记录',
      files: [],
    })),
  }
  const tasks = () => index(data).recent.filter((t) => t.continuation?.review)
  assert.deepEqual(
    tasks().map((x) => x.status),
    ['done', 'unsure', 'todo'],
  )
  const t = tasks()[2]
  assert.equal(index(data).taskSessions(t).length, 0)
  data.local.flags[t.id] = 'hidden'
  data.review.items[2].session = 'shared'
  assert.equal(tasks().length, 2)
  assert.equal(index(data).hidden[0].id, t.id)
})

test('a dated completion receipt only resolves the original uncertain request', () => {
  const data = fixture()
  const sig = stable(JSON.stringify([next.agent, next.session, next.key, next.title]))
  data.review = { as_of: '2026-12-17', items: [], receipts: { [sig]: '发布成功' } }
  const result = () => index(data).recent.find((t) => t.found.key === next.key)
  assert.equal(result().status, 'done')
  assert.equal(result().receipt, '发布成功')
  data.review.receipt_dates = { [sig]: '2026-12-15' }
  assert.equal(result().receipt, undefined)
  delete data.review.receipt_dates
  assert.equal(next.status, '')
  const id = result().id

  data.local.flags[id] = 'todo'
  assert.equal(result().status, 'todo')
  delete data.local.flags[id]
  data.local.pauses[id] = { at: older, note: '等我' }
  assert.equal(result().status, 'unsure')
  delete data.local.pauses[id]
  for (const change of [
    { title: '重新发布' },
    { blocked: true },
    { updated_at: '2026-12-20T12:00:00Z' },
    { status: 'doing' },
    { agent: 'dsh' },
  ]) {
    data.extracted[1] = { ...next, ...change }
    assert.equal(result().receipt, undefined)
  }
})

test('checklist receipts expire as soon as the original step changes', () => {
  const data = fixture()
  const row = { ...next, status: 'doing' }
  data.extracted = [row]
  const sig = stable(
    JSON.stringify([row.agent, row.session, row.key, row.title, row.status, older]),
  )
  data.review = { as_of: '2026-12-18', items: [], receipts: { [sig]: '交付回执' } }
  const status = () => index(data).recent[0].status
  assert.equal(status(), 'done')
  row.updated_at = updated_at
  assert.equal(status(), 'doing')
  row.updated_at = older
  data.review.receipts = {}
  data.review.rechecks = { [sig]: '改版后需要确认是否保留' }
  assert.equal(status(), 'unsure')
  row.status = 'todo'
  assert.equal(status(), 'todo')
})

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
  assert.equal(d.hubTasks.size, 1)
  assert.equal(d.hubTasks.get('published'), data.hub.tasks[0])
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

test('only quiet indexed child sessions are folded, and search can still find them', () => {
  const data = fixture()
  data.extracted = []
  const child = data.sessions[0]
  child.child = true
  for (const state of ['active', 'waiting', 'failed', 'done', 'idle', 'unknown']) {
    child.state = state
    const d = index(data)
    const s = d.sessionBy('codex', 'shared')
    assert.equal(d.secondary(s), ['done', 'idle', 'unknown'].includes(state), state)
    assert.equal(d.secondary(d.sessionBy('dsh', 'shared')), false)
    assert.equal(d.sessionMatch(s, title), true)
  }
  data.local.marks = [{ agent: 'dsh', session: child.id, pinned: true }]
  let d = index(data)
  assert.equal(d.secondary(d.sessionBy(child.agent, child.id)), true)
  data.local.marks[0].agent = child.agent
  d = index(data)
  assert.equal(d.secondary(d.sessionBy(child.agent, child.id)), false)
  data.local.marks = []
  data.extracted = [{ ...first, blocked: false, status: 'review' }]
  d = index(data)
  assert.equal(d.secondary(d.sessionBy(child.agent, child.id)), false)
})

test('agent summaries and task indexes keep the source even for identical session IDs', () => {
  const data = fixture()
  data.local.links = []
  data.hub.agents = [
    ...agents,
    { id: 'gemini-cli', name: 'Gemini CLI' },
    { id: 'opencode', name: 'OpenCode' },
  ]
  data.errors = [{ id: 'opencode', error: 'unreadable' }]
  data.rule_docs = [
    {
      id: 'rule',
      source_id: 'codex',
      title: '规则',
      content: '工作约定',
      layer: '全局指令',
      captured_at: older,
    },
  ]
  const d = index(data)
  const source = (id) => d.sources.find(({ agent }) => agent.id === id)
  assert.equal(source('codex').documents, 1)
  assert.equal(source('dsh').documents, 0)
  assert.equal(d.library.length, 1)
  assert.equal(d.docs.length, 0, 'local rules do not become model context')
  assert.equal(source('codex').running, 1)
  assert.equal(source('codex').open, 1)
  assert.equal(source('dsh').open, 0)
  assert.equal(source('gemini-cli').visible, false)
  assert.equal(source('opencode').visible, true)
  assert.equal(source('opencode').issues[0].error, 'unreadable')
  const s = d.sessionBy('codex', 'shared')
  const t = d.taskBy('auto:' + JSON.stringify(['codex', 'shared', 'first']))
  assert.equal(t.title, first.title)
  assert.equal(d.hubTasks.has(t.id), false, 'local inferences cannot be assigned as Hub work')
  assert.deepEqual(d.taskSessions(t), [s])
  assert.equal(d.sessionTasks(d.sessionBy('dsh', s.id)).length, 0)
  assert.equal(d.sessionBy('missing', s.id), undefined)
})

test('missing pause targets remain resumable without appearing as current or authorized tasks', () => {
  const data = fixture()
  data.local.pauses.absent = { title: '待复查项目', at: older, agent: 'dsh' }
  const d = index(data)
  assert.equal(d.taskBy('absent'), undefined)
  assert.equal(d.hubTasks.has('absent'), false)
  assert.equal(d.resumableTask('absent').missing, true)
  assert.equal(d.resumableTask('absent').title, '待复查项目')
  assert.equal(d.resumableTask(d.recent[0].id), d.recent[0])
})
