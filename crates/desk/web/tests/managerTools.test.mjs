// Run with node --test tests/managerTools.test.mjs from crates/desk/web.
// Bundle only the query code and its store in memory, without a browser or a Hub.
import { strict as assert } from 'node:assert'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'
import { buildSync } from 'esbuild'

const { outputFiles } = buildSync({
  stdin: {
    resolveDir: fileURLToPath(new URL('../src/', import.meta.url)),
    contents: "export {runTool} from './managerTools'; export {index} from './store'",
  },
  bundle: true,
  write: false,
  format: 'esm',
  banner: {
    js: [
      "const document = {querySelector: () => ({content: 'test'})}",
      'const fetch = () => {throw Error("Network not permitted in local queries")}',
      'class Date extends globalThis.Date {',
      '  constructor(...a) {super(...(a.length ? a : [2026, 11, 17, 12]))}',
      '  static now() {return +new Date()}',
      '}',
    ].join('\n'),
  },
})
const { runTool, index } = await import(
  'data:text/javascript;base64,' + Buffer.from(outputFiles[0].contents).toString('base64')
)

const when = (day) => new Date(2026, 11, day, 10).toISOString()
const task = (id, title, status, day, agent = 'writer') => ({
  id,
  title,
  status,
  driver_agent: agent,
  session_ref: 'same-id',
  updated_at: when(day),
  labels: [],
  blocked: false,
  summary: '',
})
function desk(extra = []) {
  const agents = [
    { id: 'writer', name: '作者' },
    { id: 'reader', name: '审校' },
  ]
  const data = {
    hub: {
      agents,
      inbox: [],
      memory_docs: [],
      projects: [],
      tasks: [
        {
          ...task('t-page', '排版校对', 'doing', 17),
          blocked: true,
          priority: 'high',
          labels: ['审查', ' ', '发布'],
          blocked_reason: '请核对 t-page，原文 C:\\Private Folder\\doc.md。',
        },
        task('t-old', '排版 校对', 'todo', 13),
        task('t-final', '完稿', 'done', 14),
        task('t-test', '提交审阅', 'review', 15),
        task('t-pending', '重写序言', 'unsure', 13),
        task('t-other', '范围外文稿', 'review', 17, 'reader'),
        ...extra,
      ],
    },
    extracted: [],
    jobs: [],
    feeds: [],
    local: {
      notes: [],
      marks: [],
      flags: {},
      links: [
        { agent: 'writer', session: 'same-id', task: 't-other' },
        { agent: 'reader', session: 'same-id', task: 't-page' },
      ],
    },
    sessions: agents.map(({ id }, i) => ({
      id: 'same-id',
      agent: id,
      updated_at: when(17),
      title: i ? '范围外会话' : '新书编辑',
      state: i ? 'failed' : 'waiting',
      workspace: '/private/project',
      detail: '',
    })),
    feed_docs: agents.map(({ id }, i) => ({
      id: 'doc-' + id,
      source_id: id,
      captured_at: when(17),
      title: i ? '范围外记忆' : '编辑手册',
      rel_path: '/private/notes.md',
      content: '正文'.repeat(320) + '格式约定。详见 /private/data.md。' + '末尾'.repeat(200),
    })),
  }
  const fail = () => assert.fail('Unexpected side effect')
  return { ...index(data), scope: '', open: fail, save: fail, sync: fail }
}
const ask = (name, args = {}) => runTool(desk(), 'writer', { name, args })

test('strict ownership survives manual links and identical IDs across agents', () => {
  for (const name of [
    'list_tasks',
    'list_sessions',
    'analyze_progress',
    'build_report',
    'search_memory',
  ]) {
    const answer = ask(name)
    assert.ok(answer.items.length)
    assert.ok(
      answer.items.every((s) => s.agent === 'writer' && (!s.session || s.session.agent === 'writer')),
    )
    assert.doesNotMatch(answer.context, /范围外|审校|t-page|same-id|Private|doc\.md|data\.md|notes\.md/i)
  }
  assert.equal(ask('locate_session', { query: '范围外文稿' }).items.length, 0)
  assert.throws(() => ask('list_tasks', { agent: 'reader' }))
  assert.throws(() => ask('list_tasks', { agent: '未接入' }))
  assert.throws(() => ask('locate_session', { query: '  ' }))
  assert.throws(() => ask('propose_task_change'))
  assert.throws(() => ask('list_tasks', { status: 'anything' }))
  assert.throws(() => runTool({ ...desk(), scope: 'reader' }, 'writer', { name: 'list_tasks', args: {} }))
})

test('count all matches before limiting and distinguish unknown requests from open tasks', () => {
  const rows = ask('list_tasks', { agent: '作者', status: 'open', limit: 1 })
  assert.match(rows.summary, /未完成任务共 3 项/)
  assert.equal(rows.items.length, 1)
  assert.match(rows.items[0].detail, /高优先级 · 标签 审查、发布/)
  assert.match(rows.context, /\[1\] 作者/)
  assert.equal(ask('list_tasks', { status: 'blocked' }).items.length, 1)
  assert.equal(ask('list_tasks', { status: 'unsure' }).items.length, 1)
  assert.equal(ask('list_sessions', { status: 'waiting' }).items.length, 1)
  assert.equal(ask('list_sessions', { status: 'failed' }).items.length, 0)
  assert.equal(ask('list_tasks', { query: '.*' }).items.length, 0)
  const many = desk(Array.from({ length: 16 }, (_, i) => task('x-' + i, '记录 ' + i, 'todo', 17)))
  const all = runTool(many, '', { name: 'list_tasks', args: { agent: 'WRITER', limit: 99 } })
  assert.equal(all.items.length, 12)
  assert.match(all.context, /\[12\] 作者/)
  assert.ok(all.context.length <= 8000)
})

test('report uses local midnight and week begins Monday, excluding prior Sunday', () => {
  assert.match(ask('build_report').summary, /任务共 1 项/)
  assert.match(ask('build_report', { period: 'week' }).summary, /任务共 3 项/)
  assert.match(ask('analyze_progress').summary, /任务共 4 项/)
  assert.match(ask('analyze_progress', { focus: 'attention' }).summary, /3 条待处理提醒/)
  const duplicates = ask('analyze_progress', { focus: 'duplicates' })
  assert.match(duplicates.summary, /1 组同名记录，共 2 条/)
  const stale = ask('analyze_progress', { focus: 'stale', days: 3 })
  assert.deepEqual(
    stale.items.map((s) => s.title),
    ['排版 校对'],
  )
})

test('memory excerpts center on the match and location returns clickable panels without opening them', () => {
  const memories = ask('search_memory', { query: '格式约定' })
  assert.equal(memories.items.length, 1)
  assert.ok(memories.items[0].detail.length <= 180)
  assert.match(memories.context, /格式约定/)
  assert.doesNotMatch(memories.context, /private|data\.md/)
  for (const query of ['排版校对', 'same-id', '新书编辑']) {
    const { items } = ask('locate_session', { query })
    assert.equal(items.length, 1)
    assert.deepEqual(items[0].panel, { type: 'session', agent: 'writer', sid: 'same-id' })
    assert.deepEqual(items[0].session, { type: 'locate', agent: 'writer', sid: 'same-id' })
  }
})
