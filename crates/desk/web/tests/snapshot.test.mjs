import { strict as assert } from 'node:assert'
import { test } from 'node:test'
import { restoreSnapshot } from '../src/snapshot.ts'

test('reuses only omitted and unchanged sections, retaining removals and changed local flags', () => {
  const before = {
    sections: { sessions: '1', jobs: '1', feed_docs: '1', review: '2', rule_docs: '3' },
    hub: { memory_docs: [{ id: 'm' }] },
    sessions: [{ id: 's' }],
    jobs: [{ id: 'j' }],
    feed_docs: [{ id: 'f' }],
    review: { items: [] },
    rule_docs: [{ id: 'r' }],
    local: { flags: {} },
    capabilities: { revision: 5 },
  }
  const fresh = {
    sections: { sessions: '1', jobs: '2', feed_docs: '1', review: '2' },
    hub: { memory_docs: null },
    jobs: [],
    review: null,
    local: { flags: { t: 'done' } },
  }
  const current = restoreSnapshot(fresh, before)
  assert.equal(current.sessions, before.sessions)
  assert.equal(current.feed_docs, before.feed_docs)
  assert.equal(current.hub.memory_docs, before.hub.memory_docs)
  assert.equal(current.capabilities, before.capabilities)
  assert.equal(current.local.flags.t, 'done')
  assert.deepEqual(current.jobs, [])
  assert.equal(current.rule_docs, undefined)
  assert.equal(current.review, null)
  assert.equal(before.jobs.length, 1)
})

test('a full response from an older service replaces the last snapshot', () => {
  const legacy = { sessions: [], hub: { memory_docs: [] } }
  const data = restoreSnapshot(legacy, {
    sections: { sessions: '1' },
    sessions: [{ id: 'x' }],
    hub: { memory_docs: [{ id: 'a' }] },
  })
  assert.deepEqual(data.sessions, [])
  assert.deepEqual(data.hub.memory_docs, [])
})
