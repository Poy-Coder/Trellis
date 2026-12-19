// node --test tests/upkeep.test.mjs. Native TypeScript, synthetic fixtures only.
import { strict as assert } from 'node:assert'
import { test } from 'node:test'
import {
  assess,
  collectUpkeep,
  evidence,
  localDay,
  memoryRef,
  reviewDue,
  sameRef,
} from '../src/upkeepModel.ts'

const old = '2028-02-27T10:00:00Z'
const recent = '2028-02-28T08:30:00Z'
const desk = (extra = {}) => ({
  docs: [],
  jobs: [],
  recent: [],
  sessions: [],
  h: { projects: [] },
  ...extra,
})
const item = (extra = {}) => ({
  id: 'manual',
  title: '示例维护',
  kind: 'service',
  state: 'active',
  agent: 'alpha',
  owner: '',
  last: '',
  days: 0,
  note: '',
  updated: old,
  refs: [],
  history: [],
  ...extra,
})
const doc = (extra = {}) => ({
  id: 'snapshot-1',
  source_id: 'alpha',
  workspace: '演示甲',
  rel_path: 'notes/site.md',
  title: '个人网站',
  content: '',
  captured_at: old,
  ...extra,
})
const job = (extra = {}) => ({
  id: 'plan-1',
  agent: 'alpha',
  name: '示例健康检查',
  workspace: '演示甲',
  mode: 'recurring',
  status: 'running',
  updated_at: old,
  ...extra,
})
const task = (extra = {}) => ({
  id: 't1',
  title: '演示维护项',
  driver_agent: 'alpha',
  project_id: 'project-a',
  status: 'doing',
  blocked: false,
  labels: ['长期维护'],
  updated_at: old,
  ...extra,
})
const linked = (kind, id, agent = 'alpha') => item({ refs: [{ kind, id, agent }] })

const journal = (date, text, workspace = '巡检台') =>
  doc({
    id: date,
    title: date,
    workspace,
    rel_path: 'memory/' + date + '.md',
    content: workspace + ' ' + text,
  })
const thread = (id, title, updated_at, workspace = 'D:/apps/巡检台') => ({
  id,
  title,
  updated_at,
  workspace,
  state: 'done',
  agent: 'alpha',
})

test('a named profile and dated releases in the dedicated workspace form one reviewable project', () => {
  const profile = doc({
    title: '巡检台 —— 项目档案',
    content: '后端部署和版本记录。内部讨论内容不显示。',
    rel_path: 'memory/topics/overview.md',
  })
  const docs = [
    profile,
    journal('2028-01-12', '打包安装包 v1.0.0'),
    journal('2028-02-03', '打包安装包 v1.1.0'),
  ]
  const sessions = [{ ...thread('s', '无关标题', recent), topic: '修复启动器' }]
  const hints = collectUpkeep([], docs, [], [], sessions)
  assert.equal(hints.length, 1)
  const [hint] = hints
  assert.equal(hint.kind, 'project')
  assert.equal(hint.title, '巡检台')
  assert.match(hint.note, /多个版本/)
  assert.equal(hint.refs.length, 4)
  assert.equal(assess(desk({ docs, sessions }), hint).status, '待确认')
  assert.equal(reviewDue(hint), '')
  assert.doesNotMatch(JSON.stringify(hints), /内部讨论|D:|v1\.0\.0/)
  const next = [...docs].reverse().map((d) => ({ ...d, id: 'new-' + d.id, captured_at: recent }))
  for (const state of ['ignored', 'active', 'archived']) {
    const saved = { ...hint, state, title: '改名', suggested: false }
    assert.deepEqual(collectUpkeep([saved], next, [], []), [saved])
  }
})

test('one-off files, duplicate snapshots, repeated copies and same-day releases do not qualify', () => {
  const first = journal('2028-02-27', '打包安装包 v1.0.0 并修复错误')
  const one = thread('a', '发布 v1.0.0 安装包', old)
  const two = thread('b', '发布 v1.0.0 安装包', recent)
  for (const sessions of [
    [one],
    [one, two],
    [one, thread('b', '修复启动器', old)],
    [thread('a', '交付统计表.xlsx', old), thread('b', '修复公式并发布报告.pdf', recent)],
    [thread('a', '一次性交付安装包', old), thread('b', '修复笔误', recent)],
    [one, thread('b', '修复启动器', recent, 'E:/other/巡检台')],
    [one, { ...two, workspace: 'D:/other/巡检台', title: '修复启动器', agent: 'beta' }],
    [one, { ...two, workspace: '巡检台', title: '修复启动器', agent: 'beta' }],
  ])
    assert.deepEqual(collectUpkeep([], [], [], [], sessions), [])
  assert.deepEqual(
    collectUpkeep([], [first, { ...first, id: 'copy', captured_at: recent }], [], []),
    [],
  )
})

test('same dedicated root can suggest maintenance across clients without re-enabling a saved decision', () => {
  const rows = [
    { ...thread('a', '无关标题', old), topic: '导出 demo.prg 和 demo.iq' },
    { ...thread('b', '无关标题', recent), topic: '修复字体遮挡', agent: 'beta' },
  ]
  const suggest = (sessions, saved = [], activity) =>
    collectUpkeep(saved, [], [], [], sessions, [], undefined, activity)
  const [candidate] = suggest(rows)
  assert.equal(candidate?.refs.length, 2)
  assert.equal(candidate.suggested, true)
  assert.equal(suggest([rows[0], { ...rows[1], workspace: 'D:/other/巡检台' }]).length, 0)
  assert.equal(suggest([...rows, thread('stop', '现决定停止维护这个项目', recent)]).length, 1)
  assert.equal(suggest(rows.map((r) => ({ ...r, title: r.topic, topic: undefined }))).length, 0)
  const stop = { ...candidate, state: 'ignored', suggested: false }
  assert.deepEqual(suggest(rows, [stop]), [stop])
  const directive = {
    kind: 'decision',
    agent: 'alpha',
    session: 'a',
    role: 'user',
    at: recent,
    text: '这个项目以后持续维护',
  }
  const [automatic] = suggest([rows[0]], [], { events: [directive] })
  assert.equal(automatic.inferred, true)
  assert.equal(automatic.suggested, false)
  assert.equal(suggest([rows[0]], [], { events: [{ ...directive, role: 'assistant' }] }).length, 0)
  assert.equal(
    suggest(rows, [], { events: [{ ...directive, text: '现在停止维护这个项目' }] }).length,
    0,
  )
  assert.equal(
    suggest(rows, [], { events: [{ ...directive, text: '如果停止维护这个项目' }] }).length,
    1,
  )
})

test('a profile needs software evidence and maintenance intent or dated changes', () => {
  const profile = doc({ title: '演示工具 — 项目记忆', content: '源码和前端部署，持续维护。' })
  const history = '## 2028-01-03 打包安装包\n## 2028-02-10 修复启动失败'
  const collect = (d) => collectUpkeep([], [d], [], [])
  assert.equal(collect(profile).length, 1)
  assert.equal(collect({ ...profile, content: history }).length, 1)
  assert.deepEqual(collect({ ...profile, content: '无需长期维护。\n' + history }), [])
  assert.deepEqual(collect({ ...profile, content: '持续维护会议纪要.docx' }), [])
  assert.deepEqual(collect({ ...profile, title: '示例月报 — 项目档案' }), [])
  assert.deepEqual(collect({ ...profile, title: 'token=private — 项目档案' }), [])
})

test('a release history within one profile needs distinct dates and versions', () => {
  const collect = (day, version) =>
    collectUpkeep(
      [],
      [
        doc({
          title: '演示助手 — 项目档案',
          content: '## 2028-02-01 发布客户端 v1.0.0\n## ' + day + ' 发布客户端 v' + version,
        }),
      ],
      [],
      [],
    )
  assert.equal(collect('2028-02-08', '1.1.0').length, 1)
  assert.equal(collect('2028-02-01', '1.1.0').length, 0)
  assert.equal(collect('2028-02-08', '1.0.0').length, 0)
})

test('finished tasks count for their own Hub project, including after reassignment', () => {
  const projects = [{ id: 'project-a', name: '演示助手' }]
  const tasks = [
    task({ title: '发布客户端安装包', labels: [], status: 'done' }),
    task({
      id: 't2',
      title: '修复闪退',
      driver_agent: 'beta',
      labels: [],
      status: 'done',
      updated_at: recent,
    }),
  ]
  const [hint] = collectUpkeep([], [], [], tasks, [], projects)
  assert.equal(hint.title, '演示助手')
  assert.deepEqual(hint.refs, [{ kind: 'project', id: 'project-a', agent: '' }])
  const manual = linked('project', 'project-a', '')
  assert.deepEqual(collectUpkeep([manual], [], [], tasks, [], projects), [manual])
  tasks[1].project_id = 'other'
  assert.deepEqual(collectUpkeep([], [], [], tasks, [], projects), [])
})

test('a shared workspace does not turn multiple projects into one umbrella suggestion', () => {
  const docs = [
    doc({ title: '应用甲 — 项目档案', content: '持续维护小程序' }),
    doc({ title: '应用乙 — 项目档案', rel_path: 'b.md', content: '长期维护后端' }),
    journal('2028-01-12', '打包安装包', '演示甲'),
    journal('2028-01-20', '修复错误', '演示甲'),
  ]
  assert.deepEqual(
    collectUpkeep([], docs, [], [])
      .map((u) => u.title)
      .sort(),
    ['应用乙', '应用甲'],
  )
})

test('adopted project keeps manual fields and tracks new work without using up saved slots', () => {
  const docs = [journal('2028-02-10', '打包安装包'), journal('2028-02-12', '修复后端')]
  const s = { ...thread('old', '无关标题', old), topic: '部署后端' }
  const [candidate] = collectUpkeep([], docs, [], [], [s])
  const saved = {
    ...candidate,
    suggested: false,
    owner: '人工',
    note: '保留',
    days: 14,
    updated: old,
  }
  const sessions = [
    s,
    thread('new', '核对页面', recent),
    { ...thread('system', '系统任务', recent), detail: '自动维护记忆' },
    { ...thread('garden', '无关标题', recent), topic: 'Memory Gardener' },
    {
      ...thread('garden-task', '无关标题', recent),
      topic: 'Use the myagents-memory-gardener skill to maintain notes',
    },
    { ...thread('molt', '自动整理', recent), topic: 'Use the myagents-memory-molt skill' },
    thread('other', '同步', recent, 'E:/docs/其他'),
    { ...thread('new', '核对页面', recent), agent: 'beta' },
  ]
  const tasks = [
    task({ id: 'new-task', labels: [], session_ref: 'new' }),
    task({ id: 'foreign', labels: [], driver_agent: 'beta', session_ref: 'new' }),
    task({ id: 'case', labels: [], session_ref: 'NEW' }),
  ]
  const fresh = journal('2028-02-28', '升级客户端')
  const next = (u) => collectUpkeep([u], [...docs, fresh], [], tasks, sessions)
  const [row] = next(saved)
  assert.equal(next(saved).length, 1)
  assert.deepEqual(row.automatic.map((r) => r.id).sort(), [fresh.id, 'new', 'new-task'].sort())
  assert.deepEqual({ ...row, automatic: undefined }, { ...saved, automatic: undefined })
  assert.equal(saved.automatic, undefined)
  assert.equal(
    next({ ...saved, title: '保留人工名称' })[0].automatic.some((r) => r.id === fresh.id),
    true,
  )
  for (const state of ['ignored', 'paused', 'archived'])
    assert.equal(next({ ...saved, state })[0].automatic, undefined)
})

test('two project roots with the same name stay separate even with a named session', () => {
  const u = item({
    kind: 'project',
    title: '巡检台',
    refs: [{ kind: 'session', agent: 'alpha', id: 'old' }],
  })
  const sessions = [
    thread('old', '启动', old),
    thread('new', '确认', recent),
    thread('foreign', '巡检台：升级', recent, 'E:/other/巡检台'),
  ]
  assert.deepEqual(
    collectUpkeep([u], [], [], [], sessions)[0].automatic.map((r) => r.id),
    ['new'],
  )
})

test('review dates use local calendar days across leap days, year boundaries and clock changes', () => {
  assert.equal(localDay(new Date(2028, 1, 29, 0, 1)), '2028-02-29')
  assert.equal(localDay(new Date(2028, 1, 29, 23, 59)), '2028-02-29')
  const due = (last, days) => reviewDue(item({ last, days }))
  assert.equal(due('2028-02-28', 1), '2028-02-29')
  assert.equal(due('2027-02-28', 1), '2027-03-01')
  assert.equal(due('2027-12-31', 2), '2028-01-02')
  assert.equal(due('2026-03-07', 2), '2026-03-09')
  assert.equal(due('2026-10-31', 2), '2026-11-02')
  const updated = new Date(2028, 1, 1, 0, 5).toISOString()
  assert.equal(reviewDue(item({ days: 30, updated })), '2028-02-01')
  for (const extra of [
    { days: 0 },
    { suggested: true },
    ...['paused', 'archived', 'ignored'].map((state) => ({ state })),
  ]) {
    assert.equal(reviewDue(item({ last: '2028-01-01', days: 7, ...extra })), '')
  }
})

test('the day a review falls due counts as due, future dates do not', (t) => {
  t.mock.timers.enable({ apis: ['Date'], now: new Date(2028, 1, 29, 12) })
  const check = (days) => assess(desk(), item({ last: '2028-02-27', days }))
  assert.equal(check(1).late, true)
  assert.equal(check(2).status, '复核到期')
  assert.equal(check(2).flag, true)
  assert.equal(check(3).late, false)
  assert.equal(check(3).flag, false)
})

test('memory links follow a new snapshot only inside the original agent, workspace and path', () => {
  const ref = memoryRef(doc())
  const next = doc({ id: 'snapshot-2', captured_at: recent })
  const other = [
    doc({ source_id: 'beta' }),
    doc({ id: 'snapshot-2', workspace: '演示乙' }),
    doc({ id: 'sibling', rel_path: 'notes/another.md' }),
  ]
  for (const m of other) assert.equal(sameRef(ref, memoryRef(m)), false)
  assert.equal(sameRef(ref, memoryRef(next)), true)
  assert.equal(sameRef(ref, { ...ref, kind: 'session' }), false)
  const u = item({ refs: [ref] })
  const [link] = evidence(desk({ docs: [...other, next] }), u)
  assert.deepEqual(link.panel, { type: 'memory', id: 'snapshot-2', ref })
  assert.equal(link.at, recent)
  assert.equal(link.ref.id, 'snapshot-1')
  const absent = assess(desk({ docs: other }), u)
  assert.equal(absent.missing, true)
  assert.equal(absent.flag, true)
  assert.equal(absent.links[0].panel, undefined)
  assert.deepEqual(absent.links[0].ref, ref)
})

test('reused snapshot IDs cannot override conflicting workspace or path metadata', () => {
  const original = memoryRef(doc())
  for (const change of [{ workspace: '演示乙' }, { rel_path: 'notes/unrelated.md' }]) {
    const wrong = doc(change)
    assert.equal(sameRef(original, memoryRef(wrong)), false)
    assert.equal(evidence(desk({ docs: [wrong] }), item({ refs: [original] }))[0].missing, true)
  }
})

test('same topic is scoped by agent and workspace, ambiguous owners are not inferred', () => {
  const owner = (id, name, extra = {}) =>
    doc({
      id,
      title: '分工说明',
      rel_path: id + '.md',
      content: name + '负责维护演示内容。',
      ...extra,
    })
  const documents = [
    doc(),
    doc({ id: 'b', workspace: '演示乙' }),
    doc({ id: 'c', source_id: 'beta' }),
    owner('a1', '甲组'),
    owner('b1', '乙组', { workspace: '演示乙' }),
    owner('b2', '丙组', { workspace: '演示乙' }),
    owner('c1', '丁组', { source_id: 'beta' }),
  ]
  const hints = collectUpkeep([], documents, [], [])
  assert.equal(new Set(hints.map((u) => u.id)).size, 3)
  assert.deepEqual(
    hints.map((u) => [u.agent, u.refs[0].workspace, u.owner]).sort(),
    [
      ['alpha', '演示甲', '甲组'],
      ['alpha', '演示乙', ''],
      ['beta', '演示甲', '丁组'],
    ].sort(),
  )
  assert.ok(hints.every((u) => u.suggested && u.kind === 'site' && u.refs.length === 1))
})

test('adopted and ignored suggestions stay deduplicated after snapshot and title changes', () => {
  const next = doc({ id: 'snapshot-2', captured_at: recent, content: '新的示例说明' })
  const [hint] = collectUpkeep([], [doc()], [], [])
  const refreshed = collectUpkeep([], [next, doc()], [], [])
  assert.equal(refreshed.length, 1)
  assert.equal(refreshed[0].id, hint.id)
  assert.equal(refreshed[0].refs.length, 1)
  for (const state of ['active', 'ignored']) {
    const saved = { ...hint, suggested: false, state, title: '人工改名', updated: recent }
    assert.deepEqual(collectUpkeep([saved], [next], [], []), [saved])
    const foreign = doc({ source_id: 'beta', id: 'alien' })
    const rows = collectUpkeep([saved], [next, foreign], [], [])
    assert.equal(rows.length, 2)
    assert.equal(rows.find((u) => u.suggested).agent, 'beta')
  }
  const manual = { ...hint, id: 'manual', suggested: false }
  assert.deepEqual(collectUpkeep([manual], [next], [], []), [manual])
})

test('only recurring maintenance plans and open explicitly tagged tasks are suggested once', () => {
  const jobs = [
    job(),
    job({ id: 'single', mode: 'once' }),
    job({ id: 'finished', status: 'done' }),
    job({ id: 'other', name: '起草示例简介' }),
  ]
  const tasks = [
    task(),
    task({ id: 'closed', status: 'done' }),
    task({ id: 'untagged', labels: [] }),
  ]
  const hints = collectUpkeep([], [], jobs, tasks)
  assert.deepEqual(hints.map((u) => u.refs[0].id).sort(), ['plan-1', 't1'])
  const saved = item({ refs: hints.flatMap((u) => u.refs) })
  assert.deepEqual(collectUpkeep([saved], [], jobs, tasks), [saved])
  const ignored = { ...saved, state: 'ignored' }
  assert.deepEqual(collectUpkeep([ignored], [], jobs, tasks), [ignored])
})

test('a gateway plan joins only one matching service in its own workspace and agent', () => {
  const service = doc({ title: '示例网关', content: '周期维护' })
  const other = { ...service, id: 'other', workspace: '演示乙' }
  const foreign = { ...service, id: 'foreign', source_id: 'beta' }
  const plan = job({ name: '网关巡检', workspace: 'sandbox/演示甲' })
  const hints = collectUpkeep([], [service, other, foreign], [plan], [])
  assert.equal(hints.length, 3)
  const merged = hints.filter((u) => u.refs.some((r) => r.kind === 'job'))
  assert.equal(merged.length, 1)
  assert.equal(merged[0].agent, 'alpha')
  assert.deepEqual(
    merged[0].refs.find((r) => r.kind === 'memory'),
    memoryRef(service),
  )
})

test('matching folder names under separate roots do not merge plans or infer the wrong owner', () => {
  const service = doc({ title: '示例网关', content: '甲组负责维护网关。' })
  const plans = ['sandbox-a/演示甲', 'sandbox-b\\演示甲'].map((workspace, n) =>
    job({ id: 'plan-' + n, name: '网关巡检', workspace }),
  )
  const hints = collectUpkeep([], [service], plans, [])
  assert.equal(hints.length, 3)
  assert.ok(hints.every((u) => u.refs.length === 1))
  assert.deepEqual(
    hints.filter((u) => u.refs[0].kind === 'job').map((u) => u.owner),
    ['', ''],
  )
  assert.equal(hints.find((u) => u.refs[0].kind === 'memory').owner, '甲组')
})

test('reassigning a globally identified Hub task does not suggest it a second time', () => {
  const saved = linked('task', 't1')
  const reassigned = task({ driver_agent: 'beta' })
  assert.deepEqual(collectUpkeep([saved], [], [], [reassigned]), [saved])
  assert.deepEqual(evidence(desk({ recent: [reassigned] }), saved)[0].panel, {
    type: 'task',
    id: 't1',
  })
})

test('a blocked plan stays flagged even after a successful run, independent of another agent', () => {
  const plan = job({ status: 'blocked', last: { ok: true, at: recent } })
  const u = linked('job', plan.id)
  const d = desk({ jobs: [job({ agent: 'beta' }), plan] })
  const state = assess(d, u)
  assert.equal(state.links[0].caption, '计划受阻 · 上次成功')
  assert.deepEqual(state.issue.panel, { type: 'job', id: plan.id, agent: 'alpha' })
  assert.equal(state.latest.at, recent)
  assert.equal(state.flag, true)
  assert.equal(state.status, '计划受阻')
  for (const inactive of ['paused', 'archived', 'ignored']) {
    assert.equal(assess(d, { ...u, state: inactive }).flag, false)
  }
  assert.equal(assess(desk({ jobs: [job({ last: { ok: false } })] }), u).flag, true)
  assert.equal(assess(desk({ jobs: [job()] }), u).flag, false)
})

test('session links retain their agent when session IDs are shared', () => {
  const u = linked('session', 's1')
  const own = { agent: 'alpha', id: 's1', state: 'waiting', title: '演示待办', updated_at: old }
  const other = { ...own, agent: 'beta', state: 'done', updated_at: recent }
  const state = assess(desk({ sessions: [other, own] }), u)
  assert.equal(state.status, '待回复')
  assert.deepEqual(state.issue.panel, { type: 'session', sid: 's1', agent: 'alpha' })
  assert.equal(assess(desk({ sessions: [other] }), u).missing, true)
})

test('project evidence includes only its own tasks and distinguishes open from blocked', () => {
  const h = { projects: [{ id: 'project-a', name: '演示项目' }] }
  const other = task({ id: 'outside', project_id: 'project-b', blocked: true })
  const open = task({ updated_at: recent })
  const blocked = task({ id: 'blocked', blocked: true })
  const done = task({ id: 'done', status: 'done' })
  const u = linked('project', 'project-a', '')
  const report = assess(desk({ h, recent: [other, open, blocked, done] }), u)
  assert.deepEqual(
    report.issue.children.map((t) => t.id),
    ['t1', 'blocked', 'done'],
  )
  assert.equal(report.issue.caption, '2 项未完成 · 1 项受阻')
  assert.equal(report.latest.at, recent)
  assert.equal(report.flag, true)
  const cleared = assess(desk({ h, recent: [other, done] }), u)
  assert.equal(cleared.flag, false)
  assert.equal(cleared.links[0].caption, '0 项未完成')
  assert.equal(assess(desk(), u).missing, true)
})

test('a more recent successful event cannot mask a different blocked task or a missing source', () => {
  const u = item({
    refs: [
      { kind: 'task', id: 't1', agent: 'alpha' },
      { kind: 'job', id: 'plan-1', agent: 'alpha' },
      { kind: 'session', id: 'unavailable', agent: 'alpha' },
    ],
  })
  const d = desk({
    recent: [task({ blocked: true })],
    jobs: [job({ last: { ok: true, at: recent } })],
  })
  const state = assess(d, u)
  assert.equal(state.latest.ref.kind, 'job')
  assert.deepEqual(state.issue.panel, { type: 'task', id: 't1' })
  assert.equal(state.status, '任务受阻')
  assert.equal(state.missing, true)
  assert.equal(state.flag, true)
  const paused = task({ pause: { note: '演示暂存' } })
  const next = assess({ ...d, recent: [paused] }, u)
  assert.equal(next.links[0].caption, '已暂存')
  assert.equal(next.status, '缺少来源')
  assert.equal(next.flag, true)
})

test('suggestions expose a safe topic and references without copying arbitrary source text', () => {
  const m = doc({ title: '个人网站：内部示例细节', content: '只用于构造测试的虚构正文' })
  const unsafePlan = job({ name: '巡检 example.invalid' })
  const unsafeTask = task({ title: '维护 sample/notes.md' })
  const hints = collectUpkeep([], [m], [unsafePlan], [unsafeTask])
  assert.equal(hints.length, 1)
  assert.equal(hints[0].title, '个人网站')
  assert.doesNotMatch(JSON.stringify(hints), /内部示例细节|虚构正文|example\.invalid|sample\/notes/)
  assert.equal(assess(desk({ docs: [m] }), hints[0]).status, '待确认')
})
