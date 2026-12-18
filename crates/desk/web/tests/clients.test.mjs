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
const { clients, logoFor, resumeCommand } = await import(
  'data:text/javascript;base64,' + Buffer.from(outputFiles[0].contents).toString('base64')
)

test('brand icons are local, including mapped sources with a recognized display name', () => {
  assert.equal(clients.size, 6)
  for (const [id, client] of clients) {
    assert.match(logoFor(id), /^\/agents\/[a-z-]+\.(svg|png)$/)
    assert.equal(logoFor('mapped-42', client.name), logoFor(id))
  }
  assert.equal(logoFor('mapped-1', 'DeepSeek Harness'), '/agents/dsh.png')
  assert.equal(logoFor('custom', 'https://invalid.example/logo.png'), undefined)
  assert.equal(logoFor('custom', '自建服务'), undefined)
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
