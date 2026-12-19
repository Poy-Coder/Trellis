import { test } from 'node:test'
import { strict as assert } from 'node:assert'
import { buildSync } from 'esbuild'
import { fileURLToPath } from 'node:url'
const { outputFiles } = buildSync({
  stdin: {
    resolveDir: fileURLToPath(new URL('../src/', import.meta.url)),
    contents: "export * from './followThrough';export {rounds} from './workSignals'",
  },
  bundle: true,
  write: false,
  format: 'esm',
})
const { watchRun, rounds, reviewGaps, followText, reconcile, checklistText } = await import(
  'data:text/javascript;base64,' + Buffer.from(outputFiles[0].contents).toString('base64')
)
const s = {
  agent: 'codex',
  id: '1',
  state: 'active',
  title: '已完成且验收',
  updated_at: new Date(2000).toISOString(),
}
const ev = (at, kind, flags = []) => ({ at, turn: 'a', kind, flags })
const start = ev(1000, 'user', ['release', 'private'])
const row = (...more) => rounds([s], { 1: [start, ...more] })[0]
test('quiet run becomes actionable once, clears on activity or a later reply', () => {
  const r = row(ev(2000, 'activity', ['edit']))
  assert.equal(watchRun(s, r, 601999), undefined)
  assert.equal(watchRun(s, r, 602000).kind, '进度待核对')
  assert.equal(watchRun(s, r, 602000).attention, false)
  assert.equal(watchRun(s, r, 902000).attention, true)
  assert.equal(watchRun(s, r, 608000).at, 2000)
  assert.equal(watchRun(s, row(ev(610000, 'activity')), 620000), undefined)
  assert.equal(watchRun(s, row(ev(605000, 'answer')), 1300000), undefined)
  assert.equal(watchRun(s, row(ev(4000, 'user', ['hold'])), 830000), undefined)
  assert.equal(watchRun(s, r, 86402001), undefined)
  assert.equal(watchRun(s, { ...r, turn: undefined }, 630000), undefined)
})
test('separate reported checks, unmet conditions and actual approval', () => {
  const a = ev(2000, 'answer', ['release', 'verified']),
    end = ev(3000, 'end')
  assert.deepEqual(reviewGaps(row(a, end)), ['回报未提及公开范围'])
  assert.deepEqual(reviewGaps(row({ ...a, flags: [...a.flags, 'private'] }, end)), [])
  assert.deepEqual(reviewGaps(row(ev(1800, 'user', ['hold']), a, end)), [])
  assert.match(followText(row(ev(1700, 'user', ['gate']), a, end)), /前置条件/)
  assert.doesNotMatch(followText(row(a, end)), /已完成且验收/)
})
test('only explicit native lists match, without overwriting user choices', () => {
  const client = { ...s, agent: 'workbuddy', state: 'done' }
  const task = (status, extra = {}) => ({
    status,
    found: {
      agent: client.agent,
      session: '1',
      source: 'WorkBuddy 任务',
      status,
      updated_at: s.updated_at,
    },
    ...extra,
  })
  const data = [
    task('done'),
    task('doing', { blocked: true }),
    task('todo'),
    task('todo', { pause: {} }),
    task('doing', { localState: 'done' }),
    task('todo', {
      found: { agent: client.agent, session: '1', source: '用户请求', status: 'todo' },
    }),
  ]
  const before = structuredClone(data)
  const [g] = reconcile([client, s], () => data)
  assert.equal(g.open.length, 2)
  assert.equal(g.closed.length, 1)
  assert.equal(g.blocked.length, 1)
  assert.equal(g.kind, '先查阻塞或冲突')
  assert.match(checklistText(g), /只查仍未结清的 2 项/)
  assert.deepEqual(
    reconcile([client], () => data, 'codex'),
    [],
  )
  assert.deepEqual(data, before)
  assert.equal(reconcile([client], () => [task('todo')])[0].kind, '本轮结束，清单未结')
  assert.equal(reconcile([client], () => [task('done')])[0].open.length, 0)
})
