import { strict as assert } from 'node:assert'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'
import { buildSync } from 'esbuild'

const { outputFiles } = buildSync({
  stdin: {
    resolveDir: fileURLToPath(new URL('../src/', import.meta.url)),
    contents: [
      "export {index} from './store'",
      "export {dedicated,watchId,defaultRule} from './projectLinks'",
      "export {promised} from './projectModel'",
      "export {localQuestion} from './managerActions'",
      "export {notifications} from './attention'",
    ].join(';'),
  },
  bundle: true,
  write: false,
  format: 'esm',
  loader: { '.css': 'empty' },
  banner: {
    js: [
      "const document={querySelector:()=>({content:'test'})}",
      "const fetch=()=>{throw Error('Unexpected network call')}",
      'class Date extends globalThis.Date {constructor(...a){super(...(a.length?a:[2026,11,18,12]))}static now(){return +new Date()}}',
    ].join('\n'),
  },
})
const api = await import(
  'data:text/javascript;base64,' + Buffer.from(outputFiles[0].contents).toString('base64')
)
const when = (day) => new Date(2026, 11, day, 10).toISOString()
const directory = 'D:\\交接\\星河交付'
const session = (agent, workspace = directory, props = {}) => ({
  agent,
  id: 'same',
  state: 'idle',
  title: '编写日报',
  detail: '',
  workspace,
  updated_at: when(16),
  ...props,
})
const task = (id, agent = 'a', props = {}) => ({
  id,
  driver_agent: agent,
  session_ref: 'same',
  title: '核查验收清单版本',
  summary: '',
  labels: [],
  updated_at: when(15),
  progress: 0,
  status: 'todo',
  priority: 'medium',
  blocked: false,
  project_id: '',
  ...props,
})
const note = (content, props = {}) => ({
  id: 'note1',
  task: 'one',
  title: '决定 · 预算口径',
  source_id: 'a',
  captured_at: when(16),
  content,
  ...props,
})
const fixture = (tasks = [task('one')], sessions = [session('a'), session('b')]) => ({
  local: {
    marks: [],
    flags: {},
    links: [],
    notes: [],
    pauses: {},
    tracking: { revision: 0, since: 0, rules: [], samples: [] },
  },
  hub: {
    tasks,
    agents: ['a', 'b', 'c'].map((id) => ({ id, name: '来源' + id })),
    memory_docs: [],
    inbox: [],
    projects: [],
    branches: [],
    task_events: [],
    task_dependencies: [],
    server: { demo: true },
  },
  feeds: [],
  feed_docs: [],
  sessions,
  extracted: [],
  jobs: [],
  errors: [],
})
function review(agent, name, props = {}) {
  return {
    key: 'review-' + agent,
    agent,
    session: 'same',
    workspace: '',
    path: '',
    day: '2026-12-15',
    title: name + ' · 核对材料',
    status: 'todo',
    next: '核对材料',
    evidence: '已有约定',
    files: [],
    covers: [],
    ...props,
  }
}
const build = (data) => ({ ...api.index(data), scope: '' })
const ask = (d, q, scope = '') => api.localQuestion(d, scope, q)
const stable = (data) => {
  const state = data.local.tracking
  const patch = build(data).projects.scan
  if (!patch) return build(data)
  assert.equal(patch.revision, state.revision)
  const now = Date.parse(when(18))
  for (const s of patch.samples) {
    const before = state.samples.find((r) => r.id === s.id)
    if (before) {
      if (s.covered) before.pending = false
      else if (s.reason !== before.reason) before.pending = !!s.reason
      Object.assign(before, { reason: s.reason, progress: s.progress, changed: now })
    } else
      state.samples.push({
        ...s,
        pending: !s.covered && !!state.since && !!s.reason && s.observed > state.since,
        changed: 0,
      })
  }
  state.revision++
  state.since = state.since || now
  const out = build(data)
  assert.equal(out.projects.scan, undefined)
  return out
}
test('same directory across clients joins work, a path suffix or equal session id never does', () => {
  const tasks = [task('one'), task('two', 'b'), task('three', 'c')]
  const d = build(
    fixture(tasks, [
      session('a'),
      session('b', 'd:/交接/星河交付/'),
      session('c', 'D:/其他/星河交付'),
    ]),
  )
  const { byTask, threads } = d.projects
  assert.equal(threads.size, 2)
  assert.equal(byTask.get('one'), byTask.get('two'))
  assert.notEqual(byTask.get('one'), byTask.get('three'))
  assert.notEqual(byTask.get('one').qualifier, byTask.get('three').qualifier)
  assert.equal(byTask.get('one').sessions.length, 2)
  for (const raw of [
    'D:\\',
    'C:\\Users\\alex',
    'D:/documents',
    'D:/projects',
    '/home/alex',
    '/home/alex/Desktop',
    '/tmp',
    'D:/a/../b',
    'workspace',
    '默认工作区',
    'D:docs',
    'D:/dsh',
  ])
    assert.equal(api.dedicated(raw), '', raw)
  assert.notEqual(api.dedicated('/tmp/ABC'), api.dedicated('/tmp/abc'))
})
test('independent review labels prevent spreading a common folder or shared memory path', () => {
  const data = fixture([task('third', 'c')], [session('a'), session('b'), session('c')])
  data.review = {
    items: [
      review('a', '甲方预算', { path: 'projects.md' }),
      review('b', '乙方预算', { path: 'projects.md' }),
    ],
  }
  const d = build(data)
  assert.equal(d.projects.threads.size, 3)
  assert.equal(d.projects.byTask.get('third').solo, true)
  assert.equal(d.projects.active.size, 3)
})
test('structured project labels bridge distinct roots, exact headings can attach sessions without tasks', () => {
  const data = fixture(
    [],
    [
      session('a', 'C:/Desktop'),
      session('b', 'D:/workspace'),
      session('c', 'D:/workspace', { title: '星河交付 · 第二轮复核' }),
    ],
  )
  data.review = {
    items: [review('a', '星河交付'), review('b', '星河交付', { title: '星河交付 · 确认版本' })],
  }
  const p = build(data).projects
  assert.equal(p.threads.size, 1)
  assert.equal(p.items[0].project.sessions.length, 3)
  data.sessions[2].title = '提及星河交付 · 第二轮复核'
  assert.equal(build(data).projects.items[0].project.sessions.length, 2)
  data.sessions[2].title = '星河交付新客户端'
  assert.equal(build(data).projects.items[0].project.sessions.length, 2)
})
test('Hub project ids stay separate even with identical names. A local override can be reversed', () => {
  const data = fixture([
    task('one', 'a', { project_id: 'p' }),
    task('two', 'b', { project_id: 'q' }),
  ])
  data.hub.projects = [
    { id: 'p', name: '项目汇总' },
    { id: 'q', name: '项目汇总' },
  ]
  const p = build(data).projects
  assert.equal(p.threads.size, 2)
  const dest = p.byTask.get('two')
  const rule = {
    ...api.defaultRule(api.watchId(data.hub.tasks[0])),
    target: dest.id,
    name: dest.name,
  }
  data.local.tracking.rules = [rule]
  assert.equal(build(data).projects.threads.size, 1)
  rule.target = 'solo'
  rule.name = ''
  assert.equal(build(data).projects.byTask.get('one').solo, true)
  data.local.tracking.rules = []
  assert.equal(build(data).projects.byTask.get('one').id, p.byTask.get('one').id)
  assert.equal(data.hub.tasks[0].project_id, 'p')
})
test('no speculative tasks from decisions, quotations, code, checked, abandoned or sensitive actions', () => {
  const text = [
    '按付款日归集',
    '> 下一步：转发给客户',
    '~~~',
    '承诺：核对合同正文',
    '~~~',
    '下一步：已完成提交',
    '待办：如果需要则发送',
    '待办：password=redacted',
    '[ ] 复核旧版本',
    '[x] 复核旧版本',
    '下一步：校对新版附件',
    '- [ ] 输出新版报价单',
  ].join('\n')
  assert.deepEqual(api.promised(note(text)), ['校对新版附件', '输出新版报价单'])
  const data = fixture([
    task('one', 'a', { status: 'done' }),
    task('two', 'b', { status: 'unsure' }),
  ])
  data.local.notes = [note(text)]
  const d = stable(data)
  assert.equal(d.projects.items.length, 2)
  assert.equal(d.projects.items[0].task.status, 'done')
  assert.equal(d.plan.waiting.length, 0)
  assert.equal(JSON.stringify(data.local.tracking).includes('新版'), false)
})
test('first scan and routine progress are silent. A changed explicit request is ackable and stable', () => {
  const data = fixture([task('one', 'a', { next_action: '请你确认预算范围' })])
  let d = stable(data)
  assert.equal(d.plan.waiting.length, 0)
  const t = data.hub.tasks[0]
  t.updated_at = when(17)
  assert.equal(build(data).projects.scan, undefined)
  t.progress = 80
  t.summary = '资料已整理'
  assert.ok(build(data).projects.scan)
  assert.equal(stable(data).plan.waiting.length, 0)
  t.next_action = '等待供应商确认预算范围'
  assert.equal(stable(data).plan.waiting.length, 0)
  t.next_action = '请你确认付款时间'
  d = stable(data)
  assert.equal(d.plan.waiting.length, 1)
  assert.equal(d.plan.waiting[0].primary.kind, '需要你确认')
  assert.equal(ask(d, '什么变化需要我介入').items.length, 1)
  const old = d.plan.waiting[0]
  data.local.tracking.samples.find((s) => s.pending).pending = false
  t.next_action = '请你确认付款时间。'
  assert.equal(stable(data).plan.waiting.length, 0)
  t.next_action = '请你确认付款方式'
  d = stable(data)
  assert.equal(d.plan.waiting.length, 1)
  assert.notEqual(d.plan.waiting[0].signature, old.signature)
  t.status = 'done'
  assert.equal(stable(data).plan.waiting.length, 0)
})
test('a later exact delivery needs review once. Never finish, merge or reclassify its source', () => {
  const data = fixture()
  stable(data)
  data.hub.tasks.push(task('completed', 'b', { status: 'done', updated_at: when(16) }))
  let d = stable(data)
  assert.equal(d.plan.waiting[0].primary.kind, '另一会话有完成记录')
  assert.equal(d.projects.items[0].evidence.id, 'completed')
  assert.equal(d.recent.find((t) => t.id === 'one').status, 'todo')
  assert.deepEqual(data.local.flags, {})
  const g = d.plan.waiting[0]
  data.local.reminders = [{ id: g.id, signature: g.signature, until: +new Date(2026, 11, 18, 13) }]
  data.hub.tasks[0].priority = 'high'
  data.local.tracking.rules = [
    { ...api.defaultRule(api.watchId(data.hub.tasks[0])), target: 'solo' },
  ]
  assert.equal(stable(data).plan.waiting.length, 0)
  data.local.tracking.rules = []
  d = stable(data)
  assert.equal(d.plan.later.length, 1)
  assert.equal(d.plan.retired.length, 0)
  assert.equal(ask(d, '哪些变化需要我介入？').items.length, 0)
})
test('same-session, older, generic, ambiguous and other-project results are inconclusive', () => {
  for (const [name, change] of [
    ['same source', (d) => (d.hub.tasks[1].driver_agent = 'a')],
    ['older', (d) => (d.hub.tasks[1].updated_at = when(14))],
    ['other workspace', (d) => (d.sessions[1].workspace = 'E:/other')],
    ['generic', (d) => d.hub.tasks.forEach((t) => (t.title = '确认一下'))],
    ['two pending', (d) => d.hub.tasks.push(task('also', 'a'))],
    [
      'two receipts',
      (d) => d.hub.tasks.push(task('again', 'b', { status: 'done', updated_at: when(17) })),
    ],
    ['missing source', (d) => d.errors.push({ id: 'b', error: 'offline' })],
  ]) {
    const data = fixture()
    stable(data)
    data.hub.tasks.push(task('receipt', 'b', { status: 'done', updated_at: when(16) }))
    change(data)
    assert.equal(stable(data).plan.waiting.length, 0, name)
  }
})
test('manual follow-up deadlines, snooze and closing a step leave the board intact', () => {
  const data = fixture()
  const id = stable(data).projects.items[0].id
  const rule = { ...api.defaultRule(id), due: '2026-12-18' }
  data.local.tracking.rules = [rule]
  const g = stable(data).plan.waiting[0]
  assert.equal(g.primary.kind, '约定到期')
  data.local.reminders = [{ id: g.id, signature: g.signature, until: +new Date(2026, 11, 18, 13) }]
  rule.target = 'solo'
  let d = stable(data)
  assert.equal(d.plan.later.length, 1)
  assert.equal(d.plan.retired.length, 0)
  rule.state = 'closed'
  d = stable(data)
  assert.equal(d.projects.active.size, 0)
  assert.equal(d.plan.waiting.length, 0)
  assert.equal(d.recent[0].status, 'todo')
})
test('assistant project history and commitments honor the selected agent including cross-links', () => {
  const data = fixture([task('one'), task('two', 'b', { title: '乙方内部信息', status: 'done' })])
  data.local.notes.push(
    note('下一步：甲方复核清单'),
    note('待办：乙方绝密合同', { task: 'two', id: 'other', source_id: 'b' }),
  )
  data.local.links.push({ agent: 'a', session: 'same', task: 'two' })
  const d = stable(data)
  for (const q of [
    '哪些约定没落实',
    '当前项目进展',
    '之前定了还没做的事情',
    '有变化需要我介入吗',
  ]) {
    const r = ask(d, q, 'a')
    assert.equal(r.name, 'analyze_progress')
    assert.ok(r.items.every((i) => i.agent === 'a'))
    assert.doesNotMatch(r.context, /乙方内部|乙方绝密/)
  }
  assert.equal(ask(d, '“星河交付”项目进展').items.length, 1)
  assert.match(ask(d, '“星河交付”项目进展').context, /乙方内部/)
  assert.match(ask(d, '哪些约定没落实').context, /甲方复核清单/)
})

test('project scope supports a full local list with bounded model excerpts and named history', () => {
  const data = fixture(
    Array.from({ length: 17 }, (_, i) => task('t' + i, 'a', { title: '事项编号明细' + (i + 1) })),
  )
  const d = stable(data)
  const r = ask(d, '之前定了哪些还没做？')
  assert.match(r.outline, /事项编号明细17/)
  assert.equal(r.items.length, 12)
  assert.doesNotMatch(r.context, /事项编号明细17/)
  for (const t of data.hub.tasks) t.status = 'done'
  assert.match(ask(stable(data), '星河交付做到哪了').context, /最近完成/)
})

test('the same group can shed one acknowledged change without alerting again', () => {
  const data = fixture()
  data.local.notes = [note('下一步：核对新版本\n下一步：检查人员名单')]
  const first = stable(data)
  const baseline = api.notifications(undefined, first.plan)
  data.local.tracking.rules = first.projects.items
    .filter((w) => !!w.note)
    .map((w) => ({ ...api.defaultRule(w.id), due: '2026-12-18' }))
  const next = stable(data)
  const g = next.plan.waiting[0]
  assert.equal(g.alerts.length, 2)
  const changes = api.notifications(baseline.baseline, next.plan)
  assert.equal(changes.notify, true)
  data.local.tracking.samples.find((s) => 'promise:' + s.id === g.primary.key).pending = false
  const one = stable(data)
  assert.equal(one.plan.waiting[0].alerts.length, 1)
  assert.equal(api.notifications(changes.baseline, one.plan).notify, false)
  data.errors = [{ id: 'a', error: 'offline' }]
  const absent = stable(data)
  assert.equal(absent.plan.waiting.length, 0)
  const restore = api.notifications(changes.baseline, absent.plan)
  data.errors = []
  assert.equal(api.notifications(restore.baseline, stable(data).plan).notify, false)
})

test('a user request to the agent and a policy note do not turn into requests for the user', () => {
  const data = fixture()
  stable(data)
  data.hub.tasks[0].title = '请确认最新版材料是否齐全'
  data.local.notes = [note('约定：每次金额保留两位小数')]
  const d = stable(data)
  assert.equal(d.projects.items.length, 1)
  assert.equal(d.plan.waiting.length, 0)
  data.hub.tasks[0].next_action = '已生成材料，请你验收最新版'
  assert.equal(stable(data).plan.waiting[0].primary.kind, '需要你确认')
})

test('an identical tail after distinct subprojects is insufficient to infer delivery', () => {
  const data = fixture([task('one', 'a', { title: '东区 · 核对项目验收材料' })])
  stable(data)
  data.hub.tasks.push(
    task('two', 'b', { title: '西区 · 核对项目验收材料', status: 'done', updated_at: when(16) }),
  )
  assert.equal(stable(data).plan.waiting.length, 0)
})

test('an activity event with the same title in an unrelated session cannot close a task', () => {
  const data = fixture([], [session('a'), session('b', 'D:/其他项目')])
  data.extracted = [
    {
      agent: 'a',
      session: 'same',
      key: 'item',
      title: '提交验收报告清单',
      status: 'todo',
      blocked: false,
      updated_at: when(15),
    },
  ]
  const e = {
    kind: 'done',
    agent: 'b',
    session: 'same',
    text: '已完成提交验收报告清单',
    files: [],
    at: when(16),
    seen: when(16),
  }
  data.activity = { events: [e] }
  assert.equal(build(data).recent[0].status, 'todo')
  e.agent = 'a'
  assert.equal(build(data).recent[0].status, 'done')
})

test('an existing waiting thread handles the question once, even after the client marks it seen', () => {
  const data = fixture()
  stable(data)
  const s = data.sessions[0]
  s.state = 'waiting'
  s.detail = '请你验收里程碑'
  data.hub.tasks[0].next_action = s.detail
  let d = stable(data)
  assert.equal(d.plan.waiting.length, 1)
  assert.equal(d.plan.waiting[0].alerts.length, 1)
  assert.equal(d.projects.bySignal.size, 1)
  data.local.marks = [
    { agent: s.agent, session: s.id, pinned: false, seen: s.updated_at + '|waiting' },
  ]
  d = stable(data)
  assert.equal(d.plan.waiting.length, 0)
  s.state = 'idle'
  assert.equal(stable(data).plan.waiting.length, 0)
  data.hub.tasks[0].next_action = '请同事核对预算'
  assert.equal(stable(data).plan.waiting.length, 0)
  data.hub.tasks[0].next_action = '请你复核预算'
  assert.equal(stable(data).plan.waiting[0].primary.kind, '需要你确认')
})

test('an unanswered sibling conversation belongs to its project without inventing another task', () => {
  const data = fixture()
  stable(data)
  const s = data.sessions[1]
  s.state = 'waiting'
  s.detail = '需要补充哪一份文件？'
  const d = stable(data)
  const thread = d.projects.byTask.get('one')
  assert.equal(d.projects.byProject.get(thread.id)[0].primary.agent, 'b')
  assert.equal(d.projects.active.size, 1)
  assert.equal(d.plan.waiting.length, 1)
  assert.equal(ask(d, '“星河交付”需要我介入吗？').items[0].agent, 'b')
  assert.equal(ask(d, '“星河交付”需要我介入吗？', 'a').items.length, 0)
})

test('two dedicated conversations remain retrievable before any task is recorded', () => {
  const data = fixture([])
  const d = stable(data)
  assert.equal(d.projects.threads.size, 1)
  assert.equal(d.projects.active.size, 0)
  assert.equal(d.recent.length, 0)
  assert.equal(ask(d, '星河交付项目进展').items.length, 2)
  assert.equal(ask(d, '星河交付项目进展', 'b').items.length, 1)
  data.sessions[0].workspace = 'D:/workspaces'
  assert.equal(build(data).projects.threads.size, 0)
})

test('an acknowledged delivery does not invalidate an independent deadline snooze on re-grouping', () => {
  const data = fixture()
  const w = stable(data).projects.items[0]
  data.hub.tasks.push(task('receipt', 'b', { status: 'done', updated_at: when(16) }))
  let d = stable(data)
  assert.equal(d.plan.waiting[0].primary.kind, '另一会话有完成记录')
  data.local.tracking.samples.find((s) => s.id === w.id).pending = false
  const rule = { ...api.defaultRule(w.id), state: 'closed' }
  data.local.tracking.rules = [rule]
  stable(data)
  rule.state = 'auto'
  rule.due = '2026-12-18'
  d = stable(data)
  const group = d.plan.waiting[0]
  assert.equal(group.alerts.length, 1)
  assert.equal(group.primary.kind, '约定到期')
  data.local.reminders = [
    { id: group.id, signature: group.signature, until: +new Date(2026, 11, 18, 13) },
  ]
  rule.target = 'solo'
  d = stable(data)
  assert.equal(d.plan.waiting.length, 0)
  assert.equal(d.plan.later.length, 1)
  assert.equal(d.plan.retired.length, 0)
  data.hub.tasks[0].next_action = '请你批准变更计划'
  d = stable(data)
  assert.equal(d.plan.waiting[0].alerts.length, 2)
  assert.equal(d.plan.retired.length, 1)
})
