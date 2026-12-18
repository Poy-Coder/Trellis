import { strict as assert } from 'node:assert'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'
import { buildSync } from 'esbuild'
const { outputFiles } = buildSync({
  stdin: {
    resolveDir: fileURLToPath(new URL('../src/', import.meta.url)),
    contents:
      "export {index} from './store';export * from './capabilityModel';export {runTool} from './managerTools'",
  },
  bundle: true,
  write: false,
  format: 'esm',
  banner: { js: "const document={querySelector:()=>({content:'test'})}" },
})
const {
  index,
  suggestions,
  capabilityQuestion,
  matchesCapability,
  dismissPhase,
  runTool,
  compareOrder,
  pendingRescans,
  withFeedback,
  feedbackFor,
  maintenanceSample,
  suggestedAction,
} = await import(
  'data:text/javascript;base64,' + Buffer.from(outputFiles[0].contents).toString('base64')
)
const when = (days = 0) => new Date(Date.now() - 86400000 * days).toISOString()
function entry(id, extra = {}) {
  return {
    id,
    name: 'budget-worksheet',
    kind: 'skill',
    agent: 'codex',
    mode: 'found',
    scope: '',
    origin: id,
    description: 'Create Excel reports',
    first: when(90),
    changed: '',
    version: '1',
    fingerprint: 'v1',
    tools: [],
    ...extra,
  }
}
const event = (action, extra = {}) => ({
  id: 'use',
  name: 'budget-worksheet',
  agent: 'codex',
  session: 'demo',
  at: when(1),
  kind: 'skill',
  action,
  ...extra,
})
function fixture() {
  const task = {
    id: 'today',
    title: '汇总本季度预算',
    status: 'todo',
    summary: '',
    next_action: '',
    labels: [],
    driver_agent: 'codex',
    project_id: 'a',
    updated_at: when(),
  }
  return {
    extracted: [],
    jobs: [],
    feeds: [],
    feed_docs: [],
    sessions: [],
    errors: [],
    hub: {
      tasks: [task],
      agents: [{ id: 'codex', name: 'Codex' }],
      projects: [{ id: 'a', name: '星河集团' }],
      branches: [],
      task_dependencies: [],
      inbox: [],
      memory_docs: [],
    },
    local: { notes: [], links: [], marks: [], flags: {} },
    capabilities: {
      items: [entry('e')],
      events: [],
      rules: {},
      sources: [],
      roots: {},
      changes: [],
    },
  }
}
test('find a never-used skill by purpose without mistaking a mention or visibility for usage', () => {
  const f = fixture(),
    t = f.hub.tasks[0]
  f.capabilities.events = [event('visible'), event('read', { id: 'read' })]
  let d = index(f),
    r = d.capabilities.byId.get('e')
  assert.equal(r.last, undefined)
  assert.equal(r.idle, false)
  assert.ok(matchesCapability(r, '制作报表'))
  assert.equal(suggestions(d, t).length, 1)
  assert.equal(suggestions(d, { ...t, title: '寻找课程教室' }).length, 0)
  assert.equal(suggestions(d, t, 'other', true).length, 0)
  f.capabilities.rules.e = { dismissed: [dismissPhase(t)] }
  assert.equal(suggestions(index(f), t).length, 0)
  assert.equal(suggestions(index(f), { ...t, status: 'doing' }).length, 1)
})
test('same-name ambiguity across versions requires source identity, unrelated agents stay independent', () => {
  const f = fixture()
  f.capabilities.items.push(
    entry('b', { fingerprint: 'v2' }),
    entry('cache', { mode: 'cache' }),
    entry('c', { agent: 'workbuddy' }),
  )
  f.capabilities.events = [event('ok')]
  let d = index(f)
  assert.equal(d.capabilities.unassigned.length, 1)
  assert.equal(d.capabilities.byId.get('c').duplicates.length, 0)
  assert.deepEqual(d.capabilities.byId.get('e').problems, ['同名 · 待比对'])
  assert.equal(suggestions(d, d.recent[0]).length, 0)
  assert.equal(suggestions(d, d.recent[0], 'workbuddy', true)[0].e.id, 'c')
  f.capabilities.events.push(event('ok', { id: '2', ref_id: 'b' }))
  d = index(f)
  assert.equal(d.capabilities.byId.get('b').calls.length, 1)
  assert.equal(d.capabilities.byId.get('e').calls.length, 0)
})
test('60 days of complete coverage and ten relevant sessions required, projects and recurring work protected', () => {
  const f = fixture()
  f.capabilities.sources = [{ agent: 'codex', kind: 'report', coverage: when(61), through: when() }]
  const rows = Array.from({ length: 10 }, (_, i) =>
    event('visible', {
      id: String(i),
      relevant: true,
      report: true,
      session: 's' + i,
      at: when(i + 1),
    }),
  )
  f.capabilities.events = [...rows, rows[0]]
  const read = () => index(f).capabilities.byId.get('e')
  assert.equal(read().idle, true)
  assert.equal(read().events.length, 10)
  f.capabilities.rules.e = { projects: ['abc'] }
  assert.equal(read().idle, false)
  f.capabilities.rules.e = {}
  f.capabilities.events.pop()
  f.capabilities.events.pop()
  assert.equal(read().idle, false)
  f.capabilities.events.push(rows[9], event('invoke', { session: 's4', at: when(80) }))
  f.jobs.push({
    id: 'j1',
    name: '季度报表',
    agent: 'codex',
    mode: 'recurring',
    status: 'running',
    sessions: ['s4'],
    updated_at: when(),
  })
  assert.equal(read().idle, false)
  f.jobs = []
  f.capabilities.sources[0].error = 'offline'
  assert.equal(read().idle, false)
})
test('fault follows an active dependency only, recovers on success and cannot leak through model task queries', () => {
  const f = fixture()
  f.capabilities.events = [event('missing', { id: 'err' })]
  assert.equal(index(f).alerts.length, 0)
  f.capabilities.rules.e = { tasks: ['today'] }
  let d = index(f)
  assert.equal(d.alerts.length, 1)
  assert.equal(d.alerts[0].panel.type, 'capability')
  assert.equal(suggestions(d, d.recent[0]).length, 0)
  for (const focus of ['attention', 'next', 'intervene']) {
    const answer = runTool(d, '', { name: 'analyze_progress', args: { focus } })
    assert.ok(!answer.context.includes('budget-worksheet'))
  }
  f.capabilities.rules.e.ignored = d.capabilities.byId.get('e').signature
  assert.equal(index(f).alerts.length, 0)
  f.capabilities.events.push(event('ok', { at: when(), id: 'done' }))
  d = index(f)
  assert.equal(d.alerts.length, 0)
  assert.equal(d.capabilities.byId.get('e').fault, '')
})
test('manual exclusions and explicit accepted decisions precede recommendations', () => {
  const f = fixture(),
    t = f.hub.tasks[0],
    p = index(f).projects.byTask.get(t.id).id
  f.capabilities.rules.e = { projects: [p] }
  assert.equal(suggestions(index(f), t)[0].why, '此项目优先')
  f.local.notes.push({
    task: t.id,
    id: 'note',
    source_id: 'codex',
    title: '决定',
    content: '停用「budget-worksheet」',
    captured_at: when(),
  })
  assert.equal(suggestions(index(f), t).length, 0)
  f.local.notes = []
  f.capabilities.rules.e = { excluded: [p] }
  assert.equal(suggestions(index(f), t).length, 0)
})
test('agent scope, history, aliases and inactive sources', () => {
  const f = fixture()
  f.capabilities.items.push(entry('x', { agent: 'myagents' }), entry('y', { mode: 'cache' }))
  f.capabilities.rules.e = { aliases: '季度台账 发票入账' }
  f.capabilities.events = [event('ok', { task: 'older' })]
  f.hub.tasks.push({ ...f.hub.tasks[0], id: 'older', status: 'done' })
  let d = index(f)
  assert.equal(suggestions(d, d.recent[0])[0].old.id, 'older')
  assert.equal(capabilityQuestion(d, 'codex', '有哪些技能可以做报表').items.length, 1)
  assert.ok(matchesCapability(d.capabilities.byId.get('e'), '发票入账'))
  assert.equal(capabilityQuestion(d, '', '哪些技能没用过').items.length, 0)
  f.capabilities.sources.push({ agent: 'codex', scope: '', kind: 'inventory', error: 'offline' })
  assert.equal(suggestions(index(f), f.hub.tasks[0]).length, 0)
})

test('project-specific switches constrain global suggestions, partial coverage never enables a disabled item', () => {
  const f = fixture(),
    t = f.hub.tasks[0],
    id = index(f).projects.byTask.get(t.id).id
  const override = { agent: 'codex', scope: id, kind: 'inventory', overrides: { e: 'disabled' } }
  f.capabilities.sources = [override]
  assert.equal(suggestions(index(f), t).length, 0)
  f.capabilities.items[0].mode = 'disabled'
  override.overrides.e = 'enabled'
  assert.equal(suggestions(index(f), t).length, 1)
  override.partial = true
  assert.equal(suggestions(index(f), t).length, 0)
  f.capabilities.items[0].unverified = true
  override.partial = false
  assert.equal(suggestions(index(f), t).length, 0)
})
test('only the latest actionable order generates a reminder, still accessible if the item has left the inventory', () => {
  const f = fixture()
  f.capabilities.rules.e = { due: '2024-01-01' }
  const o = {
    id: 'cap-order',
    created_at: when(3),
    updated_at: when(1),
    revision: 1,
    status: 'todo',
    target: { ...entry('e'), entry: 'e', action: 'cleanup' },
  }
  f.hub.capability_orders = [o]
  assert.equal(index(f).alerts.length, 0)
  o.status = 'review'
  let d = index(f)
  assert.equal(d.alerts.length, 1)
  assert.ok(d.alerts[0].why.includes('待验收'))
  assert.equal(d.capabilities.activeOrders.get('e'), o)
  const s = { kind: 'inventory', agent: 'codex', scope: '', at: when() }
  f.capabilities.sources = [s]
  f.capabilities.items[0].version = '2'
  assert.ok(compareOrder(o, index(f).capabilities.byId.get('e'), [s]).includes('版本变化'))
  f.capabilities.items = []
  d = index(f)
  assert.equal(d.alerts[0].panel.id, 'e')
  assert.ok(compareOrder(o, undefined, [s]).includes('未再发现'))
  assert.equal(compareOrder(o, undefined, [{ ...s, partial: true }]), '来源尚未完整核对')
  f.capabilities.items = [entry('e')]
  o.status = 'done'
  assert.equal(index(f).alerts.length, 0)
  assert.equal(index(f).capabilities.activeOrders.size, 0)
  o.status = 'cancelled'
  assert.equal(index(f).alerts.length, 1)
})
test('connection status does not clear an unrelated fault, repair and updates have distinct actions', () => {
  const f = fixture()
  const current = () => index(f).capabilities.byId.get('e')
  f.capabilities.events = [event('missing', { id: 'fault', at: when(3) }), event('connected')]
  assert.equal(current().fault, '缺少依赖')
  assert.equal(suggestedAction(current()), 'repair')
  f.capabilities.events.push(
    event('available', { id: 'recovered', at: when() }),
    event('updated', { id: 'update', at: when(), version: '2' }),
  )
  assert.equal(current().fault, '')
  assert.equal(suggestedAction(current()), 'update')
})
test('link events through a manual session association and do not infer a task from shared sessions', () => {
  const f = fixture()
  f.sessions = [{ agent: 'codex', id: 's', title: '季度报表', updated_at: when(), state: 'idle' }]
  f.local.links = [{ agent: 'codex', session: 's', task: 'today' }]
  f.capabilities.events = [event('ok', { session: 's' })]
  assert.equal(index(f).capabilities.byId.get('e').used.length, 1)
  f.hub.tasks.push({ ...f.hub.tasks[0], id: 'b' })
  f.local.links.push({ agent: 'codex', session: 's', task: 'b' })
  assert.equal(index(f).capabilities.byId.get('e').used.length, 0)
})

test('historical questions require success, aliases need no usage and stale failures do not select a client', () => {
  const f = fixture()
  f.capabilities.items.push(entry('second', { agent: 'workbuddy', mode: 'disabled' }))
  f.capabilities.events = [event('invoke')]
  const question = '我以前怎么做这类表格？'
  assert.equal(capabilityQuestion(index(f), '', question).items.length, 0)
  f.capabilities.events = [event('ok')]
  assert.equal(capabilityQuestion(index(f), '', question).items[0].agent, 'codex')
  assert.equal(capabilityQuestion(index(f), '', '哪个 Agent 能处理表格？').items.length, 1)
  assert.equal(
    capabilityQuestion(index(f), '', 'WorkBuddy 有什么技能？').items[0].agent,
    'workbuddy',
  )
})
test('one explicit source can resolve a duplicate, two choices stay ambiguous', () => {
  const f = fixture(),
    t = f.hub.tasks[0]
  f.capabilities.items.push(entry('copy'))
  f.capabilities.rules.e = { tasks: [t.id] }
  assert.deepEqual(
    suggestions(index(f), t).map((v) => v.e.id),
    ['e'],
  )
  f.capabilities.rules.copy = { tasks: [t.id] }
  assert.equal(suggestions(index(f), t).length, 0)
})

test('inventory after the actual report, one rescan per revision, no other source or pre-report proof', () => {
  const data = fixture()
  data.hub.server = { demo: false }
  const o = {
    id: 'cap-one',
    revision: 4,
    status: 'review',
    created_at: when(4),
    reported_at: when(1),
    updated_at: when(1),
    target: { ...entry('e'), entry: 'e', scope_ref: '', action: 'update' },
  }
  const s = { kind: 'inventory', agent: 'codex', scope: '', at: when(3) }
  data.capabilities.sources = [s]
  data.hub.capability_orders = [o]
  const e = index(data).capabilities.byId.get('e')
  const first = pendingRescans(data, new Set())
  assert.equal(first.length, 1)
  assert.equal(pendingRescans(data, new Set(first)).length, 0)
  assert.match(compareOrder(o, e, [s]), /回报/)
  assert.match(compareOrder(o, { ...e, agent: 'dsh' }, [s]), /来源不一致/)
  s.at = when()
  assert.equal(pendingRescans(data, new Set()).length, 0)
  assert.match(compareOrder(o, e, [s]), /未发现/)
})
test('feedback is scoped to source, stage, project and version, without simulated use', () => {
  const data = fixture(),
    t = data.hub.tasks[0],
    d = index(data),
    e = d.capabilities.byId.get('e')
  const project = d.projects.byTask.get(t.id).id
  data.capabilities.rules.e = withFeedback(e, t, project, 'skip')
  const after = index(data)
  assert.equal(suggestions(after, t).length, 0)
  assert.equal(suggestions(after, { ...t, status: 'doing' }).length, 1)
  const saved = after.capabilities.byId.get('e')
  assert.equal(feedbackFor(saved, t, 'elsewhere'), undefined)
  assert.equal(feedbackFor({ ...saved, version: '2' }, t, project), undefined)
  assert.equal(saved.calls.length, 0)
  assert.deepEqual(withFeedback(saved, t, project, 'keep').projects, [project])
})
test('optimization samples require same project, model, task type, version and measured reads', () => {
  const data = fixture(),
    d = index(data),
    e = d.capabilities.byId.get('e')
  const o = {
    id: 'cap-one',
    created_at: when(6),
    reported_at: when(4),
    target: { ...entry('e'), entry: 'e' },
  }
  const row = {
    ...event('read'),
    ref_id: 'e',
    task: 'today',
    model: 'A',
    version: '1',
    report: true,
    tokens: 128,
  }
  const view = { ...d, capabilities: { ...d.capabilities, eventTask: () => data.hub.tasks[0] } }
  e.events = [
    { ...row, session: 'old', at: when(8) },
    { ...row, session: 'new', tokens: 64, model: 'B' },
  ]
  assert.deepEqual(maintenanceSample(view, e, o).pairs, [])
  e.events[1].model = 'A'
  assert.deepEqual(maintenanceSample(view, e, o).pairs, [{ before: 128, after: 64, n: 1, m: 1 }])
  delete e.events[1].tokens
  assert.deepEqual(maintenanceSample(view, e, o).pairs, [])
})
