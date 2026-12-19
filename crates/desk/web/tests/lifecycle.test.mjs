import assert from 'node:assert/strict'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'
import { buildSync } from 'esbuild'
const { outputFiles } = buildSync({
  stdin: {
    resolveDir: fileURLToPath(new URL('../src/', import.meta.url)),
    contents:
      "export {index} from './store';export {localQuestion} from './managerActions';export {stable,collectUpkeep} from './upkeepModel';export {promised} from './projectModel';export {compareOrder} from './capabilityModel';export {reconcile,withEvidence} from './autoReview';export {checkpoint} from './recall';export {choices} from './attention'",
  },
  bundle: true,
  write: false,
  format: 'esm',
  loader: { '.css': 'empty' },
  banner: {
    js: "const document={querySelector:()=>({content:'test'})};const fetch=()=>{throw Error('Unexpected network call')};class Date extends globalThis.Date {constructor(...a){super(...(a.length?a:[2026,11,18,12]))}static now(){return +new Date()}}",
  },
})
const api = await import(
  'data:text/javascript;base64,' + Buffer.from(outputFiles[0].contents).toString('base64')
)
const when = (day) => new Date(2026, 11, day, 10).toISOString()

const fakeData = (events = []) => {
  const agents = ['codex', 'dsh', 'workbuddy'].map((id) => ({ id, name: id }))
  const title = '星河交付 · 核对年度报表'
  const data = {
    local: { notes: [], marks: [], links: [], flags: {}, pauses: {}, upkeep: [] },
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
    feed_docs: [],
    feeds: [],
    jobs: [],
    sessions: agents.map(({ id: agent }) => ({
      agent,
      id: 's-' + agent,
      title,
      state: 'idle',
      detail: '',
      workspace: '',
      updated_at: when(17),
    })),
    extracted: [],
    activity: { events },
    review: {
      as_of: '2026-12-15',
      items: [
        {
          agent: 'codex',
          key: 'review-annual',
          session: 's-codex',
          workspace: '',
          path: '',
          covers: [],
          files: [],
          day: '2026-12-14',
          title,
          status: 'todo',
          next: '核对年度报表',
          evidence: '原请求',
        },
      ],
    },
  }
  return data
}
const evt = (a, kind, text, time = when(17), seen = when(18)) => ({
  agent: a,
  session: 's-' + a,
  kind,
  text,
  at: time,
  seen,
  files: [],
  context: '星河交付',
})
const d = evt('codex', 'done', '星河交付已完成核对年度报表')
const f = evt('dsh', 'open', '星河交付核对年度报表仍需返工')
const u = evt('workbuddy', 'done', '星河交付已完成更新封面')
const allPerm = (x) =>
  x.length === 0
    ? [[]]
    : x.flatMap((it, j) => allPerm(x.filter((_, k) => j !== k)).map((y) => [it, ...y]))
const status = (es) => {
  let ix = api.index(fakeData(es)),
    t = ix.recent.find((t) => t.continuation)
  return [t?.status, t?.proof?.agent || '-', ix.plan.ready.length, ix.plan.waiting.length]
}

const request = (title, session = 's-codex', at = when(16)) => ({
  agent: 'codex',
  session,
  key: 'request-1234',
  title,
  status: '',
  source: '用户请求',
  blocked: false,
  updated_at: at,
  topic_order: Date.parse(at),
})
function check(title, event) {
  const data = fakeData([event])
  delete data.review
  data.extracted = [request(title)]
  return api.index(data).recent.find((t) => t.found?.key === 'request-1234')
}
test('receipts require the actual version, qualifier, path, phase, date and speaker', () => {
  const soft = '发布星河桌面版 v1.2.0',
    report = '提交项目月报',
    table = '核对年度报表',
    file = '导出 E:/samples/final.pdf',
    mac = '导出 /Users/demo/Reports/final.pdf',
    device = '码表界面真机验收'
  const cases = [
    [soft, '已发布星河桌面版 v1.2.0', true],
    [soft, '已发布星河桌面版 v1.20.0'],
    [soft, '已发布星河桌面版 v1.2.0-rc.1'],
    [soft, '已发布星河桌面版 v1.2.0-beta.2'],
    [soft, '已发布星河桌面版 v1.2.1'],
    [soft, '已完成星河桌面版打包，未发布'],
    [report, '已提交项目月报', true],
    [report, '已提交项目月报模板'],
    [report, '已提交项目月报初稿'],
    [table, '已完成核对年度报表', true],
    [table, '已完成核对年度报表', false, { agent: 'dsh', session: 's-dsh' }],
    [table, '已完成核对年度报表', false, { at: when(15) }],
    [file, 'final.pdf', true, { kind: 'file', files: ['E:/samples/final.pdf'] }],
    [mac, 'final.pdf', true, { kind: 'file', files: ['/Users/demo/Reports/final.pdf'] }],
    [file + ' 并报送', 'final.pdf', false, { kind: 'file', files: ['E:/samples/final.pdf'] }],
    [file, 'final.pdf', false, { kind: 'file', files: ['E:/misc/final.pdf'] }],
    [device, 'watch.prg', false, { kind: 'file', files: ['E:/samples/watch.prg'] }],
    [device, '已生成码表界面交付包'],
    [device, '码表界面真机验收通过', true],
    [device, '码表界面真机验收失败', false, { kind: 'open' }],
    [report + '模板', '已提交项目月报模板', true],
    [mac, 'final.pdf', false, { kind: 'file', files: ['/Users/demo/reports/final.pdf'] }],
    ['本人验收设备界面', '本人验收设备界面已完成', false, { role: 'assistant' }],
    ['本人验收设备界面', '本人验收设备界面已完成', true, { role: 'user' }],
    ['提交2月采购报表', '已提交12月采购报表'],
  ]
  for (const [title, line, expected = false, extra = {}] of cases)
    assert.equal(
      check(title, { ...evt('codex', 'done', line), ...extra }).status === 'done',
      expected,
      title + ' / ' + line,
    )
})
test('same-day repeated request cannot spend a prior receipt', () => {
  const data = fakeData(),
    x = request('发布版本')
  data.extracted = [x]
  const sig = api.stable(JSON.stringify([x.agent, x.session, x.key, x.title]))
  data.review = {
    as_of: '2026-12-18',
    items: [],
    receipts: { [sig]: '第一轮发布' },
    receipt_dates: { [sig]: '2026-12-16' },
    receipt_times: { [sig]: new Date(2026, 11, 16, 11).toISOString() },
  }
  assert.equal(api.index(data).recent[0].status, 'done')
  x.updated_at = new Date(2026, 11, 16, 16).toISOString()
  assert.equal(api.index(data).recent[0].status, 'unsure')
  delete data.review.receipt_times
  assert.equal(api.index(data).recent[0].status, 'unsure')
})
test('evidence ordering, independent echoes and duplicates never vote away a conflict', () => {
  for (const [rows, expected, conflict] of [
    [[d, f, u], 'todo', true],
    [[{ ...d, precision: 'session', source: 'a' }], 'todo', false],
    [[{ ...d, summary_only: true }], 'todo', false],
    [[{ ...d, summary_only: true }, f], 'todo', true],
    [[d, f, u, d], 'todo', true],
    [[d, f, u, { ...d, agent: 'workbuddy', session: 's-workbuddy' }], 'todo', true],
    [[d, { ...f, at: when(18) }, u], 'todo', false],
    [[{ ...d, at: when(18) }, f, u], 'done', false],
    [
      [{ ...d, precision: 'session', source: 'a', at: when(18) }, { ...f, source: 'b' }, u],
      'todo',
      true,
    ],
  ]) {
    for (const events of allPerm(rows)) {
      const ix = api.index(fakeData(events)),
        t = ix.recent[0]
      assert.equal(t.status, expected)
      assert.equal(!!t.conflict, conflict)
      if (conflict) assert.equal(ix.plan.ready.length, 0)
    }
  }
})
test('memory retains each outstanding step, including older dates and entries beyond preview', () => {
  const data = fakeData()
  delete data.review
  const m = {
    id: 'm',
    source_id: 'codex',
    workspace: '佳明',
    title: '表盘项目记忆',
    rel_path: 'memory/topics/watch.md',
    captured_at: when(17),
  }
  data.hub.memory_docs = [m]
  const base = '## 2026-09-14 真机验证\n- [ ] 找一台实机核对界面字体'
  const edit = '\n## 2026-10-20 新版\n'
  for (const [s, n] of [
    [base, 1],
    [base + edit + '修正资源清单拼写', 1],
    [base + edit + '- [x] 找一台实机核对界面字体', 0],
    [base + edit + '- [ ] 重新导出安装包', 2],
    [base + edit + '已取消：找一台实机核对界面字体', 0],
    [base + edit + '### 归档\n- [ ] 旧项目不跟进\n> - [ ] 其他旧工作', 1],
  ]) {
    m.content = s
    const ix = api.index(data)
    assert.equal(ix.recent.length, n, s)
    if (n > 0) assert.equal(new Date(ix.recent.at(-1).updated_at).getMonth(), 8)
    else assert.equal(ix.memoryHistory.length, 1)
  }
  m.content = Array.from({ length: 13 }, (_, i) => '- [ ] 检测记录 ' + i).join('\n')
  assert.equal(api.index(data).recent.length, 13)
})

const hubTask = (id, agent = 'codex', extra = {}) => ({
  id,
  driver_agent: agent,
  title: id,
  summary: '',
  labels: [],
  updated_at: when(16),
  progress: 0,
  status: 'todo',
  priority: 'medium',
  blocked: false,
  ...extra,
})
test('count actual new ready steps, never multiply duplicate dependency edges', () => {
  function plan(blocked) {
    const data = fakeData()
    delete data.review
    data.sessions = []
    data.hub.tasks = [
      hubTask('A'),
      hubTask('B'),
      hubTask('A1'),
      hubTask('A2', 'workbuddy', blocked ? { waiting_on: '供应商' } : {}),
      hubTask('A3', 'codex', blocked ? { blocked: true, blocked_reason: '设备不可用' } : {}),
      hubTask('B1', 'dsh'),
      hubTask('B2', 'workbuddy'),
    ]
    data.hub.task_dependencies = ['A1', 'A2', 'A3', 'B1', 'B2', 'B2'].map((id) => ({
      task_id: id,
      depends_on_task_id: id[0],
    }))
    return api.index(data).plan
  }
  assert.deepEqual(
    plan(true).ready.map((t) => t.id),
    ['B', 'A'],
  )
  assert.deepEqual(
    plan(false).ready.map((t) => t.id),
    ['A', 'B'],
  )
  assert.equal(plan(true).benefit.get('A').length, 1)
})
test('parallel proposal compares targets across workers, allows a frozen read', () => {
  const run = (other) => {
    const data = fakeData()
    delete data.review
    data.hub.tasks = [
      hubTask('1', 'codex', { title: '更改 E:/demo/release.xlsx 的价格' }),
      hubTask('2', 'dsh', { title: other }),
    ]
    return api.localQuestion({ ...api.index(data), scope: '' }, '', '哪些能并行？')
  }
  assert.equal(run('更改 E:/demo/other.xlsx 的预算').items.length, 2)
  assert.equal(run('更改 e:\\demo\\release.xlsx 的预算').items.length, 1)
  assert.match(run('更改 E:/demo/release.xlsx 的预算').summary, /同一目标/)
  assert.equal(run('只读核对 E:/demo/release.xlsx 的预算').items.length, 1)
  assert.equal(run('只读核对固定快照 E:/demo/release.xlsx 的预算').items.length, 2)
})
test('project release hold survives an unrelated receipt and can be lifted explicitly', () => {
  const data = fakeData()
  delete data.review
  data.hub.projects = [{ id: 'p', name: '星河项目' }]
  data.hub.tasks = [
    hubTask('a', 'codex', { title: '发布星河项目', project_id: 'p', session_ref: 's-codex' }),
    hubTask('b', 'dsh', { title: '测试软件', project_id: 'p', session_ref: 's-dsh' }),
  ]
  data.activity.events = [{ ...evt('codex', 'decision', '测试继续，先别发版'), role: 'user' }, u]
  const before = api.index(data)
  assert.deepEqual(
    before.plan.ready.map((t) => t.id),
    ['b'],
  )
  assert.match(before.recent.find((t) => t.id === 'a').hold, /暂停/)
  data.activity.events.push({ ...evt('codex', 'decision', '可以发布了', when(18)), role: 'user' })
  assert.equal(api.index(data).plan.ready.length, 2)
})

test('Trellis receipt is local, single-stage and anchored to exact build number', () => {
  const result = (title, stage = 'published', workspace = 'E:/trellis') => {
    const data = fakeData()
    delete data.review
    data.extracted = [request(title)]
    for (const s of data.sessions) s.workspace = 'E:\\Trellis'
    data.activity.deliveries = [
      {
        repo: 'Poy-Coder/Trellis',
        workspace,
        version: '1.2.0',
        commit: 'b'.repeat(40),
        assets: {},
        stage,
        at: when(17),
      },
    ]
    return api.index(data).recent.find((t) => t.found?.key === 'request-1234').status
  }
  const exact = '发布 Trellis v1.2.0'
  assert.equal(result(exact), 'done')
  assert.equal(result('构建 Trellis v1.2.0 候选包', 'candidate'), 'done')
  for (const title of [
    exact + '-rc.1',
    exact + ' 并安装',
    exact + ' 等我验收',
    '发布 Trellis v1.20.0',
    '发布其他应用 v1.2.0',
    '发布版本',
  ]) {
    assert.notEqual(result(title), 'done')
  }
  for (const stage of ['candidate', 'verified', 'build_failed', 'publication_unverified'])
    assert.notEqual(result(exact, stage), 'done')
  assert.notEqual(result(exact, 'published', 'E:/another'), 'done')
})

test('sequence numbers cannot be compared with a timestamp when checking a receipt', () => {
  const title = '核对年度报表'
  const at = when(15)
  const reply = {
    ...evt('workbuddy', 'done', '已完成', when(17)),
    request: title,
    request_at: at,
    role: 'assistant',
    precision: 'event',
  }
  const data = fakeData([reply])
  delete data.review
  data.extracted = [{ ...request(title, 's-workbuddy', at), agent: 'workbuddy', topic_order: 17 }]
  const read = () => api.index(data).recent[0].status
  assert.equal(read(), 'done')
  for (const anchor of [when(13), when(16), 'invalid']) {
    reply.request_at = anchor
    assert.equal(read(), 'unsure')
  }
  reply.request_at = at
  reply.text = '已完成初稿，仍需修改'
  assert.equal(read(), 'unsure')
  reply.text = '已完成'
  reply.request = '核对季度报表'
  assert.equal(read(), 'unsure')
})

test('older windows keep request rounds separate, attach exact replies, and never override a user stop', () => {
  const title = '发布星河组件 v1.2.0'
  const first = {
    ...evt('codex', 'request', title, when(13)),
    historical: true,
    role: 'user',
    precision: 'event',
  }
  const second = { ...first, at: when(15) }
  const reply = {
    ...first,
    at: when(16),
    role: 'assistant',
    kind: 'done',
    text: '已发布星河组件 v1.2.0',
    request: title,
    request_at: second.at,
  }
  const data = fakeData([reply, first, second, second])
  data.sessions = []
  delete data.review
  let model = api.index(data)
  assert.equal(model.recent.length, 2)
  assert.deepEqual(
    model.recent.map((t) => t.status),
    ['done', 'unsure'],
  )
  data.local.flags[model.recent[0].id] = 'todo'
  assert.deepEqual(
    api.index(data).recent.map((t) => t.status),
    ['todo', 'unsure'],
  )
  data.local.flags = {}
  data.activity.events = [first, reply]
  const id = api.index(data).recent[0].id
  data.local.tracking = {
    revision: 0,
    since: 0,
    samples: [],
    rules: [
      {
        id: api.stable(JSON.stringify(['task', id])),
        state: 'closed',
        name: '',
        due: '',
        target: '',
      },
    ],
  }
  assert.equal(api.index(data).recent[0].status, 'unsure')
})
test('cancellation needs direct, exact human context, does not count as successful and can be undone', () => {
  const title = '复核字体显示问题'
  for (const kind of ['cancel', 'stop', 'defer']) {
    const data = fakeData([{ ...evt('codex', kind, title), role: 'user', precision: 'event' }])
    delete data.review
    data.extracted = [request(title)]
    const model = api.index(data)
    assert.equal(model.recent.length, 0)
    assert.equal(model.retiredWork.length, 1)
    const id = model.retiredWork[0].id
    data.local.flags[id] = 'todo'
    assert.equal(api.index(data).recent[0].status, 'todo')
    data.local.flags = {}
    data.activity.events[0].role = 'assistant'
    assert.equal(api.index(data).retiredWork.length, 0)
  }
})

test('a one-round hold stays with the original session and older request', () => {
  const data = fakeData()
  delete data.review
  data.hub.projects = [{ id: 'p', name: '星河项目' }]
  data.hub.tasks = ['a', 'b', 'c'].map((id, i) =>
    hubTask(id, i === 1 ? 'dsh' : 'codex', {
      title: '发布星河项目' + id,
      project_id: 'p',
      session_ref: i === 1 ? 's-dsh' : 's-codex',
      updated_at: i === 2 ? when(18) : when(16),
    }),
  )
  data.activity.events = [{ ...evt('codex', 'decision', '本次先不发布'), role: 'user' }]
  const ix = api.index(data)
  assert.deepEqual(
    ix.recent.filter((t) => t.hold).map((t) => t.id),
    ['a'],
  )
  assert.equal(ix.recent.find((t) => t.id === 'a').policySources[0].session, 's-codex')
  assert.deepEqual(ix.plan.ready.map((t) => t.id).sort(), ['b', 'c'])
})

test('a reported artifact order opens its own review without completing any task', () => {
  const data = fakeData()
  const o = {
    id: 'x1',
    revision: 2,
    target: { name: '预算表', agent: 'codex', goal: { kind: 'artifacts', files: [] } },
    status: 'review',
    updated_at: when(17),
  }
  data.hub.work_orders = [o]
  const alerts = () => api.index(data).alerts.filter((a) => a.panel.type === 'order')
  assert.deepEqual(
    alerts().map((a) => a.panel.id),
    ['x1'],
  )
  o.status = 'blocked'
  assert.equal(alerts()[0].kind, '工单受阻')
  o.status = 'done'
  assert.deepEqual(alerts(), [])
})

test('cross-client mirrors need the same dated step and exact file set, with both origins accessible', () => {
  const data = fakeData()
  const a = data.review.items[0]
  Object.assign(a, { workspace: 'E:/星河', files: ['E:/星河/年度报表.xlsx'] })
  const b = {
    ...a,
    key: 'review-copy',
    agent: 'dsh',
    session: 's-dsh',
    workspace: 'e:\\星河',
    files: ['e:\\星河\\年度报表.xlsx'],
  }
  data.review.items.push(b)
  for (const order of [
    [a, b],
    [b, a],
  ]) {
    data.review.items = order
    const ix = api.index(data)
    assert.equal(ix.recent.length, 1)
    assert.deepEqual(
      ix
        .taskSessions(ix.recent[0])
        .map((s) => s.agent)
        .sort(),
      ['codex', 'dsh'],
    )
    assert.equal(ix.inAgent(ix.recent[0], 'dsh'), true)
  }
  data.activity.events = [{ ...d, workspace: 'D:/另一个星河' }]
  assert.equal(api.index(data).recent[0].status, 'todo')
  data.activity.events = [
    { ...d, workspace: a.workspace },
    { ...d, agent: 'dsh', session: 's-dsh', workspace: b.workspace },
  ]
  assert.equal(api.index(data).recent[0].status, 'done')
  assert.equal(api.index(data).recent[0].corroboration.length, 1)
  data.activity.events = []
  for (const diff of [
    { day: '2026-12-15' },
    { files: [] },
    { files: ['E:/星河/新报表.xlsx'] },
    { workspace: 'D:/另一个星河' },
    { next: '核对年度报表封面' },
  ]) {
    data.review.items = [a, { ...b, ...diff }]
    assert.equal(api.index(data).recent.length, 2)
  }
  data.review.items = [a, b]
  data.local.flags['auto:' + JSON.stringify(['dsh', '', b.key])] = 'doing'
  assert.equal(api.index(data).recent.length, 2)
})

test('test completion wakes a requested decision once, never authorizes publishing', () => {
  const data = fakeData()
  delete data.review
  data.hub.projects = [{ id: 'p', name: '星河项目' }]
  const release = hubTask('r', 'codex', {
    title: '发布星河 v1.8.2',
    project_id: 'p',
    session_ref: 's-codex',
  })
  const check = hubTask('v', 'dsh', {
    title: '测试星河 v1.8.2',
    status: 'done',
    updated_at: when(18),
    project_id: 'p',
    session_ref: 's-dsh',
  })
  data.hub.tasks = [release, check]
  const decision = { ...evt('codex', 'decision', '先别发版'), role: 'user' }
  data.activity.events = [decision]
  assert.equal(api.index(data).recent.find((t) => t.id === 'r').afterTest, undefined)
  decision.text = '先别发版，测完叫我确认'
  const ix = api.index(data)
  const signal = ix.projects.scan.samples.find((s) => s.reason)
  assert.ok(signal)
  assert.equal(ix.recent.find((t) => t.id === 'r').afterTest.id, 'v')
  assert.equal(ix.plan.ready.length, 0)
  const tracking = (data.local.tracking = {
    revision: 1,
    rules: [],
    since: Date.parse(when(15)),
    samples: [{ ...signal, pending: true, changed: Date.parse(when(18)) }],
  })
  const messages = () => api.index(data).alerts.filter((a) => a.kind.includes('确认是否发布'))
  assert.equal(messages().length, 1)
  tracking.samples[0].pending = false
  for (let i = 0; i < 3; i++) assert.equal(messages().length, 0)
  check.title = '测试星河 v1.8.1'
  assert.equal(api.index(data).recent.find((t) => t.id === 'r').afterTest, undefined)
  check.title = '测试星河 v1.8.2'
  data.activity.events.push({ ...decision, text: '不用提醒我', at: when(18) })
  assert.equal(api.index(data).recent.find((t) => t.id === 'r').afterTest, undefined)
  assert.equal(api.index(data).plan.ready.length, 0)
})

test('复盘只在索引变化时取明细，读取失败保留上次结果并重试', async () => {
  let reads = 0
  const read = async () => ({ revision: 'ready', events: [{ text: '项目交付' + ++reads }] })
  const first = await api.withEvidence({ revision: 'ready' }, null, read)
  assert.equal(reads, 1)
  const same = await api.withEvidence({ revision: 'ready', changed: 0 }, first, read)
  assert.equal(same.events, first.events)
  assert.equal(reads, 1)
  const failed = await api.withEvidence({ revision: 'next' }, same, async () => {
    throw Error('busy')
  })
  assert.ok(failed.error)
  assert.equal(failed.events, first.events)
  assert.equal(failed.revision, undefined)
  const retried = await api.withEvidence({ revision: 'next' }, failed, async () => ({
    ...(await read()),
    revision: 'next',
  }))
  assert.equal(reads, 2)
  assert.equal(retried.events[0].text, '项目交付2')
})
