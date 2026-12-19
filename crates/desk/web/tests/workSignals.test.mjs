import { test } from 'node:test'
import { strict as assert } from 'node:assert'
import { buildSync } from 'esbuild'
import { fileURLToPath } from 'node:url'
const { outputFiles } = buildSync({
  entryPoints: [fileURLToPath(new URL('../src/workSignals.ts', import.meta.url))],
  bundle: true,
  write: false,
  format: 'esm',
})
const { rounds, canFold, guidance, corroborated, attachWork } = await import(
  'data:text/javascript;base64,' + Buffer.from(outputFiles[0].contents).toString('base64')
)
const session = (id, props = {}) => ({
  agent: 'codex',
  id,
  title: '暂停发布并升级',
  state: 'done',
  workspace: 'E:/项目甲',
  ...props,
})
const e = (at, kind, flags = [], turn = 'r') => ({ at, kind, flags, turn })
const req = e(1, 'user', ['release', 'private', 'single'])
const ans = e(2, 'answer', ['release', 'private', 'verified'])
const end = e(3, 'end')
const trace = [req, ans, end]
const local = { marks: [], notes: [], links: [] }
test('titles cannot create, stop or verify requests', () => {
  assert.deepEqual(rounds([session('a')], { a: [ans, end] }), [])
  const [r] = rounds([session('a')], { a: trace })
  assert.equal(r.intent, 'release')
  assert.equal(corroborated(r), true)
  assert.equal(r.hold, false)
  assert.equal(rounds([session('a', { agent: 'other' })], { a: trace }).length, 0)
})
test('never infer confirmation from a different turn or later revision', () => {
  for (const events of [
    [req, end],
    [req, { ...ans, turn: 'other' }, end],
    [req, ans, e(3, 'user'), e(4, 'end')],
    [req, { ...ans, flags: [...ans.flags, 'gap'] }, end],
    [req, ans, e(3, 'failed')],
    [req, e(2, 'user', ['hold']), ans, end],
  ]) {
    assert.equal(corroborated(rounds([session('a')], { a: events })[0]), false)
  }
})
test('prior verified checks require same dedicated folder, scope, timing and unmodified instructions', () => {
  const prior = (workspace, at = 4, extra = []) =>
    rounds([session('a'), session('b', { workspace })], {
      a: trace,
      b: [e(at, 'user', ['release', ...extra], 'b')],
    }).find((r) => r.session.id === 'b')
  assert.deepEqual(prior('e:/项目甲').carried, ['private'])
  assert.deepEqual(prior('e:/项目乙').carried, [])
  assert.deepEqual(prior('e:/项目甲', 2).carried, [])
  for (const key of ['hold', 'override', 'private'])
    assert.deepEqual(prior('E:/项目甲', 4, [key]).carried, [])
})
test('manual decisions, strong signals and competing evidence stay visible', () => {
  const data = { local, work_signals: { a: trace } }
  const task = {
    id: 'x',
    found: { session: 'a', topic_order: 1, source: '用户请求', agent: 'codex' },
    priority: 'medium',
    status: 'unsure',
  }
  attachWork(data, [session('a')], [task])
  assert.ok(canFold(task, data))
  for (const patch of [
    { priority: 'high' },
    { blocked: true },
    { localState: 'todo' },
    { status: 'review' },
    { conflict: [] },
    { hold: '暂停' },
    { due: '2026-12-19' },
    { fileUpdate: {} },
  ]) {
    assert.ok(!canFold({ ...task, ...patch }, data))
  }
  assert.ok(
    !canFold(task, {
      local: { ...local, marks: [{ agent: 'codex', session: 'a', pinned: true }] },
    }),
  )
  assert.equal(task.status, 'unsure')
})
test('report latest observed activity, including an interrupted background run', () => {
  const [job, follow] = rounds([session('a')], {
    a: [
      e(1, 'activity', ['tool']),
      e(2, 'interrupted'),
      e(3, 'user', ['upgrade', 'gate'], 'z'),
      e(4, 'activity', ['edit'], 'z'),
    ],
  })
  assert.equal(job.status, 'interrupted')
  assert.match(guidance(job).join(''), /中断/)
  assert.equal(follow.activity.at, 4)
  assert.match(guidance(follow).join(''), /前置条件/)
})
