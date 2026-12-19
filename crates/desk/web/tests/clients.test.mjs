import { strict as assert } from 'node:assert'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'
import { buildSync } from 'esbuild'

const { outputFiles } = buildSync({
  entryPoints: [fileURLToPath(new URL('../src/clients.ts', import.meta.url))],
  bundle: true,
  write: false,
  format: 'esm',
})
function forPlatform(platform) {
  const js =
    'const navigator = {platform:' + JSON.stringify(platform) + '};\n' + outputFiles[0].text
  return import('data:text/javascript;base64,' + Buffer.from(js).toString('base64'))
}
const { clients, logoFor, resumeCommand, supportsMcp, manualLookup } = await forPlatform('Win32')

test('brand icons are local, including mapped sources with a recognized display name', () => {
  assert.equal(clients.size, 8)
  for (const [id, client] of clients) {
    assert.ok(client.summary && client.location, id)
    assert.equal(!!client.setup, supportsMcp(id), id)
    assert.match(logoFor(id), /^\/agents\/[a-z-]+\.(svg|png)$/)
    assert.equal(logoFor('mapped-42', client.name), logoFor(id))
  }
  assert.equal(logoFor('mapped-1', 'DeepSeek Harness'), '/agents/dsh.png')
  assert.equal(logoFor('mapped-2', '腾讯 WorkBuddy'), '/agents/workbuddy.png')
  assert.equal(logoFor('mapped-3', 'Doubao Work'), '/agents/doubao.png')
  assert.equal(logoFor('custom', 'https://invalid.example/logo.png'), undefined)
  assert.equal(logoFor('custom', '自建服务'), undefined)
})

test('desktop clients have platform-specific discovery hints and independent capabilities', async () => {
  const mac = await forPlatform('MacIntel')
  for (const [registry, prefix] of [
    [clients, '%LOCALAPPDATA%'],
    [mac.clients, '~/Library/Application Support'],
  ]) {
    const wb = registry.get('workbuddy')
    const db = registry.get('doubao')
    assert.match(wb.location, /\.workbuddy\/workbuddy\.db/)
    assert.match(wb.scanHint, /TRELLIS_WORKBUDDY_HOME/)
    assert.match(db.scanHint, /TRELLIS_DOUBAO_HOME/)
    assert.ok(db.location.startsWith(prefix + '/DoubaoWork/'))
    assert.ok(db.alternateLocation.startsWith(prefix + '/Doubao/'))
    for (const path of [db.location, db.alternateLocation])
      assert.ok(path.endsWith('/agent_mode/workspace/.sessions'))
    for (const entry of [wb, db]) {
      assert.equal(entry.locate.by, 'title')
      assert.equal(entry.history, true)
      assert.equal(entry.resume, undefined)
    }
  }
  assert.equal(supportsMcp('workbuddy'), true)
  assert.equal(supportsMcp('doubao'), false)
  assert.equal(supportsMcp('custom'), false)
  assert.equal(supportsMcp('mapped-2'), false)
  assert.equal(supportsMcp('mcp-invalid'), false)
  assert.equal(supportsMcp('mcp-0123456789abcdef0123456789abcdef'), true)
  assert.equal(clients.get('dsh').locate.by, 'id')
  assert.equal(clients.has('mapped-2'), false)
})

test('resume hints only contain a fixed executable and a valid ID for that client', () => {
  const id = '9c50b9ac-d9a7-4720-a259-f0002058174c'
  assert.equal(resumeCommand({ agent: 'claude-code', id }), 'claude --resume ' + id)
  assert.equal(resumeCommand({ agent: 'gemini-cli', id }), 'gemini --resume ' + id)
  assert.equal(resumeCommand({ agent: 'opencode', id: 'ses_ABC-123' }), 'opencode -s ses_ABC-123')
  for (const agent of clients.keys()) {
    for (const invalid of ['--help', id + ' extra', 'ses_a|bad', 'ses_b\nmore', '../other'])
      assert.equal(resumeCommand({ agent, id: invalid }), undefined)
  }
  assert.equal(resumeCommand({ agent: 'mapped-42', id }), undefined)
})

test('direct navigation suppresses fallback, while activation uses the original task title', () => {
  for (const agent of ['workbuddy', 'doubao']) {
    const s = { agent, id: 'source-id', title: '原始标题', topic: '最新任务' }
    assert.equal(manualLookup(s), undefined)
    assert.equal(manualLookup(s, { mode: 'invoked', term: s.title }), undefined)
    assert.equal(manualLookup(s, { mode: 'activated' }).term, s.title)
    assert.equal(manualLookup(s, { mode: 'manual', term: '回退查询' }).term, '回退查询')
    assert.equal(manualLookup({ ...s, title: '' }, { mode: 'manual' }).term, s.id)
  }
  const dsh = manualLookup(
    { agent: 'dsh', title: '子任务', id: 'child' },
    { mode: 'manual', parent: true, term: 'parent' },
  )
  assert.equal(dsh.term, 'parent')
  assert.match(dsh.hint, /主会话 ID/)
})
