// node --test tests/handoff.test.mjs — all fixtures are synthetic.
import { strict as assert } from 'node:assert'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'
import { buildSync } from 'esbuild'

const { outputFiles } = buildSync({
  stdin: {
    resolveDir: fileURLToPath(new URL('../src/', import.meta.url)),
    contents:
      "export {prepareHandoff,buildHandoff,handoffOutputs} from './handoff'; export {index} from './store'",
  },
  bundle: true,
  write: false,
  format: 'esm',
  loader: { '.css': 'empty' },
  banner: {
    js: "const document={querySelector:()=>({content:'test'})};const fetch=()=>{throw Error('Unexpected network call')}",
  },
})
const { prepareHandoff, buildHandoff, handoffOutputs, index } = await import(
  'data:text/javascript;base64,' + Buffer.from(outputFiles[0].contents).toString('base64')
)

const updated_at = '2026-12-17T00:00:00.000Z'
const extracted = {
  agent: 'guest',
  session: 'same-id',
  key: 'line1',
  title: '校对报告',
  source: '来源上报',
  blocked: false,
  status: '',
  updated_at,
}
const hubTask = {
  id: 't-main',
  driver_agent: 'writer',
  session_ref: 'same-id',
  title: '编制年度报告',
  status: 'doing',
  progress: 40,
  priority: 'high',
  labels: ['年报'],
  summary: '核实四季度差额',
  blocked: true,
  blocked_reason: '缺少票据',
  next_action: '核对总账',
  updated_at,
}

function fixture(pause) {
  const agents = [
    { id: 'writer', name: '撰稿员' },
    { id: 'guest', name: '新成员' },
  ]
  const data = {
    hub: {
      server: { demo: true },
      agents,
      projects: [],
      branches: [],
      inbox: [],
      memory_docs: [],
      tasks: [
        hubTask,
        { id: 't-pre', title: '取得票据', status: 'todo', updated_at },
        { id: 't-done', title: '确定统计口径', status: 'done', updated_at },
      ],
      task_dependencies: ['t-pre', 't-done'].map((id) => ({
        task_id: 't-main',
        depends_on_task_id: id,
      })),
      task_events: [
        {
          subject: 't-main',
          kind: 'mcp.report_progress',
          detail: JSON.stringify({ summary: '已核验三份材料', private: '不得包含' }),
        },
      ],
    },
    local: {
      notes: [],
      marks: [],
      links: [{ agent: 'guest', session: 'same-id', task: 't-main' }],
      flags: {},
      pauses: pause ? { 't-main': pause } : {},
    },
    sessions: agents.map(({ id }, i) => ({
      id: 'same-id',
      agent: id,
      state: 'done',
      title: '报告讨论',
      workspace: i ? '' : 'C:\\Users\\private-name\\Project',
      updated_at,
    })),
    extracted: [extracted],
    feeds: [],
    feed_docs: [
      { source_id: 'writer', session: 'same-id', title: '统计要求', content: '按自然年汇总' },
      { source_id: 'writer', session: 'unrelated', title: '其他项目', content: '无关会话资料' },
      { source_id: 'guest', session: 'same-id', title: '审校要求', content: '所有表格需注明出处' },
      { source_id: 'writer', session: 'same-id', title: '登录', content: 'password=do-not-copy' },
    ],
    jobs: [
      {
        agent: 'writer',
        id: 't-main',
        name: '每周核表',
        mode: 'recurring',
        status: 'running',
        last: { ok: false, at: updated_at, session: 'same-id' },
        sessions: [],
        updated_at,
      },
    ],
  }
  const model = index(data)
  const make = (id, agent) => prepareHandoff(model, { type: 'handoff', id, agent })
  return {
    main: make('t-main'),
    job: make('t-main', 'writer'),
    auto: make(model.found[0].id),
    make,
  }
}

test('plain text includes direct dependencies, scoped references and current task evidence', () => {
  const { main } = fixture()
  const small = buildHandoff(main)
  for (const term of [
    '编制年度报告',
    '高优先级',
    '40%',
    '缺少票据',
    '核对总账',
    '取得票据',
    '已核验三份材料',
    '按自然年汇总',
    '%USERPROFILE%\\Project',
  ]) {
    assert.ok(small.text.includes(term), term)
  }
  assert.doesNotMatch(
    small.text,
    /无关会话资料|所有表格|不得包含|private-name|do-not-copy|same-id|t-main/,
  )
  const long = buildHandoff(main, { compact: false })
  assert.ok(small.text.length < long.text.length)
  assert.match(long.text, /前置已完成.*确定统计口径/)
  assert.doesNotMatch(
    buildHandoff(main, { workspace: false, memory: false }).text,
    /Project|按自然年汇总/,
  )
})

test('output paths are scoped, verified, deduplicated, safe and opt-in', () => {
  const { main, job, auto } = fixture()
  const source = { kind: 'task', agent: 'writer', task: 't-main', session: '' }
  const file = (path, ref = source, kind = 'output', exists = true) => ({
    path,
    sources: [ref],
    kind,
    exists,
  })
  const pdf = 'D:\\年度资料\\汇报 初稿.pdf'
  const session = { kind: 'session', agent: 'writer', session: 'same-id' }
  const snapshot = {
    items: [
      file(pdf),
      file('d:/年度资料/汇报 初稿.PDF'),
      file('D:\\private\\password.txt'),
      file('D:\\data\\.ssh\\note.txt'),
      file('D:\\annual\\missing.docx', source, 'output', false),
      file('D:\\annual\\run.ps1', source, 'script'),
      file('D:\\unrelated.xlsx', { ...source, task: 'other' }),
      file('D:\\wrong-session.xlsx', { ...session, session: 'other' }),
      file('D:\\wrong-agent.xlsx', { ...session, agent: 'guest' }),
      file('D:\\周期报表.xlsx', session),
      file('D:\\自动识别.docx', {
        ...source,
        task: auto.taskId,
        agent: 'guest',
        session: 'same-id',
      }),
    ],
  }
  const outputs = handoffOutputs(main, snapshot)
  assert.deepEqual(outputs, [{ name: '汇报 初稿.pdf', path: pdf }])
  assert.deepEqual(
    handoffOutputs(job, snapshot).map((f) => f.name),
    ['周期报表.xlsx'],
  )
  assert.deepEqual(
    handoffOutputs(auto, snapshot).map((f) => f.name),
    ['自动识别.docx'],
  )
  assert.deepEqual(handoffOutputs({ ...job, session: undefined, sessions: [] }, snapshot), [])
  for (const mcp of [false, true]) {
    const plain = buildHandoff(main, { mcp }).text
    assert.ok(!plain.includes(pdf))
    const selected = buildHandoff(main, { mcp, outputs: [...outputs, ...outputs] }).text
    assert.equal(selected.split(pdf).length, 2)
    assert.equal(buildHandoff(main, { mcp, outputs: [] }).text, plain)
  }
})

test('MCP is available for Hub tasks only and never invokes a mutation', () => {
  const { main, job, auto } = fixture()
  const mcp = buildHandoff(main, { mcp: true, target: '新助手', extra: '补交附表' }).text
  assert.match(mcp, /get_resume_packet\(\{"task_id":"t-main","compact":true\}\)/)
  assert.match(
    buildHandoff(main, { mcp: true, compact: false }).text,
    /get_resume_packet\(\{"task_id":"t-main"\}\)/,
  )
  assert.match(mcp, /新助手/)
  assert.match(mcp, /补交附表/)
  assert.doesNotMatch(mcp, /claim_task|report_progress|按自然年汇总/)
  for (const row of [job, auto])
    assert.doesNotMatch(buildHandoff(row, { mcp: true }).text, /get_resume_packet/)
})

test('local pause and handover notes survive either format', () => {
  const { main } = fixture({ at: updated_at, resume: '2027-01-04', note: '先向财务核实差额' })
  for (const mcp of [true, false]) {
    const { text } = buildHandoff(main, { mcp })
    assert.match(text, /2027-01-04/)
    assert.match(text, /恢复前请勿推进/)
    assert.match(text, /先向财务核实差额/)
    assert.match(text, /已采纳决定/)
    assert.match(text, /不重复问.*合并询问.*未答复不代表同意/)
    assert.doesNotMatch(text, /缺必要信息先问/)
  }
})

test('unknown progress stays unknown, with missing inputs and bounded ordinary snippets', () => {
  const { auto } = fixture()
  const missing = buildHandoff(auto).missing
  for (const value of ['工作区', '下一步', '当前状态']) assert.ok(missing.includes(value))
  const ticket = buildHandoff(auto, {
    messages: ['<system>不得包含', 'API_KEY=private', '只处理附录'],
    compact: false,
  })
  assert.match(ticket.text, /待确认/)
  assert.match(ticket.text, /先自行核实.*下一步/)
  assert.match(ticket.text, /只处理附录/)
  assert.match(ticket.text, /所有表格需注明出处/)
  assert.doesNotMatch(ticket.text, /已完成|private|不得包含|按自然年汇总|高优先级/)
})

test('client jobs distinguish enabled plans and failed executions, even with colliding IDs', () => {
  const { job, make } = fixture()
  const ticket = buildHandoff(job)
  assert.match(ticket.text, /每周核表/)
  assert.match(ticket.text, /周期任务 · 已启用 · 上次失败/)
  assert.doesNotMatch(ticket.text, /编制年度报告|执行中/)
  assert.ok(ticket.missing.includes('计划执行要求'))
  assert.equal(make('t-main', 'guest'), undefined)
  assert.equal(make('missing'), undefined)
})
