// node --test tests/artifacts.test.mjs. Synthetic paths only, no desktop service.
import { strict as assert } from 'node:assert'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'
import { buildSync } from 'esbuild'

const { outputFiles } = buildSync({
  stdin: {
    resolveDir: fileURLToPath(new URL('../src/', import.meta.url)),
    contents:
      "export {artifactResults,scopedArtifacts,upkeepArtifacts} from './artifacts';export {artifactGroups,spaceGroups} from './artifactDrawers';export {compareFiles} from './workOrders';export {bytes} from './fileSize'",
  },
  bundle: true,
  write: false,
  format: 'esm',
  loader: { '.css': 'empty' },
  banner: {
    js: "const document={querySelector:()=>({content:'test'})};const fetch=()=>{throw Error('Unexpected network call')}",
  },
})
const {
  artifactResults,
  scopedArtifacts,
  upkeepArtifacts,
  artifactGroups,
  spaceGroups,
  compareFiles,
  bytes,
} = await import(
  'data:text/javascript;base64,' + Buffer.from(outputFiles[0].contents).toString('base64')
)
test('file summaries and snapshot accounting share binary size calculations', () => {
  assert.equal(bytes(null), '大小未知')
  assert.equal(bytes(0, 'binary'), '0 B')
  assert.equal(bytes(1023, 'binary'), '1023 B')
  assert.equal(bytes(2048), '2 KB')
  assert.equal(bytes(2048, 'binary'), '2.0 KiB')
  assert.equal(bytes(15 * 1024 * 1024, 'binary'), '15.0 MiB')
  assert.equal(bytes(1.5 * 1024 ** 3, 'binary'), '1.5 GiB')
})
const now = Date.parse('2026-12-17T00:00:00Z')
const first = { kind: 'memory', agent: 'writer', session: 's1', id: 'document', task: '' }
const second = { kind: 'session', agent: 'other', session: 's1', id: 's1', task: '' }
const direct = { kind: 'task', agent: 'writer', session: '', id: 'a', task: '' }
const row = (name, kind, days, size, sources = [first], candidate = false) => ({
  id: name,
  name,
  kind,
  size,
  sources,
  candidate,
  exists: true,
  modified_at: days === null ? null : new Date(now - days * 86400000).toISOString(),
})
const items = [
  row('article', 'output', 90, 2048, [second, first], true),
  row('report', 'output', 89, 4096, [direct]),
  row('unknown', 'output', null, null, [second]),
  row('tool', 'script', 95, 200, [first], true),
  row('debug', 'log', 20, 500, [second], true),
  row('draft', 'temp', 35, 524, [{ ...direct, kind: 'event', task: 'a' }], true),
  row('kept', 'log', 15, 300, [direct]),
]
test('maintenance uses current memory IDs, linked tasks and exact session identities', () => {
  const d = {
    docs: [
      {
        id: 'document',
        source_id: 'writer',
        workspace: 'app',
        rel_path: 'notes.md',
        title: '发布记录',
      },
    ],
    sessions: [],
    recent: [],
    jobs: [],
  }
  const u = {
    refs: [{ kind: 'memory', agent: 'writer', workspace: 'app', path: 'notes.md', id: 'old' }],
    automatic: [
      { kind: 'task', agent: 'writer', id: 'a' },
      { kind: 'session', agent: 'writer', id: 's1' },
    ],
  }
  const sources = [
    first,
    second,
    direct,
    { ...second, agent: 'writer' },
    { ...first, agent: 'other' },
  ]
  const file = row('shared', 'output', 3, 99, sources)
  const found = upkeepArtifacts(
    [file, { ...file, exists: false }, row('unrelated', 'output', 3, 22, [second])],
    d,
    u,
  )
  assert.equal(found.length, 1)
  assert.deepEqual(found[0].sources, [first, direct, sources[3]])
  const scoped = scopedArtifacts([file], '', {
    memory: 'document',
    agent: 'writer',
    task: 'memory-task',
  })
  assert.deepEqual(scoped[0].sources, [first])
})
test('candidate is limited to explicitly marked temp/log files; 90-day output review is separate', () => {
  const { stats, list, total } = artifactResults(items, 'candidate', '', 'largest', now)
  assert.deepEqual(
    list.map((r) => r.name),
    ['draft', 'debug'],
  )
  assert.equal(total, '1 KB')
  assert.deepEqual(
    stats.map((s) => s.count),
    [7, 3, 1, 2, 1, 1],
  )
  assert.deepEqual(
    artifactResults(items, 'old', '', 'oldest', now).list.map((r) => r.name),
    ['article'],
  )
  assert.equal(artifactResults(items, 'candidate', 'log', 'latest', now).total, '500 B')
})
test('old scripts are review-only at 90 days and count toward all scripts exactly once', () => {
  const rows = [
    row('scheduled.py', 'script', 90, 1024, [first], true),
    row('manual.ps1', 'script', 120, 2048),
    row('recent.cmd', 'script', 89, 512),
    row('missing.sh', 'script', null, 256),
    { ...row('invalid.js', 'script', 150, 128), modified_at: 'invalid' },
    row('report.csv', 'output', 95, 512),
    row('audit.log', 'log', 125, 100, [first], true),
  ]
  const { stats, list, total } = artifactResults(rows, 'old-script', '', 'oldest', now)
  assert.deepEqual(
    list.map((r) => r.name),
    ['manual.ps1', 'scheduled.py'],
  )
  assert.equal(total, '3 KB')
  const counts = Object.fromEntries(stats.map((stat) => [stat.id, stat.count]))
  assert.deepEqual(counts, { all: 7, output: 1, script: 5, candidate: 1, old: 1, 'old-script': 2 })
  assert.equal(stats.find((stat) => stat.id === 'old-script').size, total)
  assert.deepEqual(
    artifactResults(rows, 'candidate', '', 'latest', now).list.map((r) => r.name),
    ['audit.log'],
  )
  const before = artifactResults(rows, 'old-script', '', 'latest', now - 1)
  assert.deepEqual(
    before.list.map((r) => r.name),
    ['manual.ps1'],
  )
})
test('unknown size and dates never masquerade as empty or very old files', () => {
  const result = artifactResults(items, 'output', '', 'oldest', now)
  assert.equal(result.total, '≥ 6 KB')
  assert.deepEqual(
    result.list.map((r) => r.name),
    ['article', 'report', 'unknown'],
  )
  assert.equal(artifactResults([items[2]], 'all', '', 'latest', now).total, '大小未知')
})
test('scope and session must refer to the same agent on one source', () => {
  const rows = scopedArtifacts(items, '', { session: 's1', agent: 'writer' })
  assert.deepEqual(
    rows.map((r) => r.name),
    ['article', 'tool'],
  )
  assert.deepEqual(rows[0].sources, [first])
  assert.deepEqual(scopedArtifacts(items, 'writer', { session: 's1' }), rows)
  assert.deepEqual(scopedArtifacts(items, 'other', { session: 's1', agent: 'writer' }), [])
  assert.equal(items[0].sources.length, 2)
})
test('task references include events and verified linked sessions, dropping missing files', () => {
  const rows = scopedArtifacts([...items, { ...items[1], exists: false }], '', { task: 'a' }, [
    { id: 's1', agent: 'writer' },
  ])
  assert.deepEqual(
    rows.map((r) => r.name),
    ['article', 'report', 'tool', 'draft', 'kept'],
  )
  assert.deepEqual(rows[0].sources, [first])
})

test('session drawers preserve exact owner, share a session across source types and count disk usage once', () => {
  const a = {
    ...row('a.log', 'log', 3, 200, [first], true),
    policy: 'candidate',
    disk: 'D:',
    project: 'A',
  }
  const b = {
    ...row('b.pdf', 'output', 2, 500, [{ ...first, kind: 'task', id: 't' }]),
    policy: 'keep',
    disk: 'D:',
    project: 'A',
  }
  const c = {
    ...row('c.tmp', 'temp', 1, 100, [second]),
    policy: 'unknown',
    disk: 'C:',
    system: true,
  }
  const x = {
    ...a,
    id: 'x',
    shared: true,
    owner: '',
    group_ref: 'shared',
    sources: [first, second],
    policy: 'keep',
    candidate: false,
  }
  const sessions = [
    { id: 's1', agent: 'writer', title: '原会话' },
    { id: 's1', agent: 'other', title: '其他端' },
  ]
  const list = artifactGroups([a, a, b, c, x], sessions)
  assert.deepEqual(
    list.map((g) => [g.title, g.items.length]),
    [
      ['原会话', 2],
      ['其他端', 1],
      ['多个来源共同引用', 1],
    ],
  )
  const filtered = artifactGroups(scopedArtifacts([a, x], 'writer'), sessions)
  assert.equal(filtered[1].agent, '')
  assert.equal(filtered[1].session, undefined)
  const disk = spaceGroups([a, a, b, c, x])
  assert.deepEqual(
    disk.map((g) => [g.disk, g.total, g.review, g.keep, g.unknown]),
    [
      ['C:', 100, 0, 0, 100],
      ['D:', 900, 200, 700, 0],
    ],
  )
})
test('order reports are compared against a later inventory, with missing files treated as unverified', () => {
  const file = {
    id: 'a',
    name: 'a.tmp',
    stamp: 'v1',
    size: 20,
    policy: 'candidate',
    modified_at: '2026-12-13',
  }
  const job = {
    updated_at: '2026-12-17',
    status: 'review',
    target: { goal: { kind: 'artifacts', files: [file] } },
    outcomes: [{ id: 'a', result: 'kept' }],
  }
  const check = (date, items) => compareFiles(job, { checked_at: date, items })[0]
  assert.match(check('2026-12-17', [file]).state, /等待/)
  assert.match(check('2026-12-18', []).state, /未核实/)
  assert.match(check('2026-12-18', [file]).state, /未变/)
  assert.match(check('2026-12-18', [{ ...file, stamp: 'v2' }]).state, /身份或引用来源已变化/)
  assert.match(check('2026-12-18', [{ ...file, size: 19 }]).state, /已变化/)
  assert.equal(check('2026-12-18', [file]).outcome.result, 'kept')
})

test('storage change separates newly visible paths from growth and excludes duplicates or unknown sizes', () => {
  const rows = [
    { id: 'a', size: 100 },
    { id: 'a', size: 100 },
    { id: 'b', size: 200 },
    { id: 'c', size: 100 },
    { id: 'd', size: 200 },
  ]
  const prev = new Map([
    ['a', 75],
    ['c', null],
    ['d', 300],
  ])
  assert.deepEqual(
    spaceGroups(rows, prev).map((g) => [g.total, g.growth, g.added]),
    [[600, 25, 200]],
  )
  assert.equal(spaceGroups(rows)[0].added, 0)
})
