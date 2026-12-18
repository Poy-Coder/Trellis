// node --test tests/artifacts.test.mjs. Synthetic paths only, no desktop service.
import { strict as assert } from 'node:assert'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'
import { buildSync } from 'esbuild'

const { outputFiles } = buildSync({
  stdin: {
    resolveDir: fileURLToPath(new URL('../src/', import.meta.url)),
    contents: "export {artifactResults,scopedArtifacts,upkeepArtifacts} from './artifacts'",
  },
  bundle: true,
  write: false,
  format: 'esm',
  loader: { '.css': 'empty' },
  banner: {
    js: "const document={querySelector:()=>({content:'test'})};const fetch=()=>{throw Error('Unexpected network call')}",
  },
})
const { artifactResults, scopedArtifacts, upkeepArtifacts } = await import(
  'data:text/javascript;base64,' + Buffer.from(outputFiles[0].contents).toString('base64')
)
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
