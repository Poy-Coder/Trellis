import { strict as assert } from 'node:assert'
import { test } from 'node:test'
import { buildSync } from 'esbuild'
import { fileURLToPath } from 'node:url'

const { outputFiles } = buildSync({
  entryPoints: [fileURLToPath(new URL('../src/documentVersions.ts', import.meta.url))],
  bundle: true,
  write: false,
  format: 'esm',
})
const {
  asVersion,
  documentFamilies,
  batches,
  versionKey,
  identicalExtras,
  sameSize,
  folderChoices,
} = await import(
  'data:text/javascript;base64,' + Buffer.from(outputFiles[0].contents).toString('base64')
)
const doc = (name, dir = 'D:/project/outputs', edit = {}) => ({
  id: dir + '/' + name,
  path: dir + '/' + name,
  name,
  stamp: 'test',
  size: 500,
  owner: 'codex',
  thread: 's1',
  group_ref: 'group',
  project: 'p',
  exists: true,
  modified_at: '2026-12-12T10:00:00Z',
  document: {
    ext: name
      .replace(/\.(?:bak|old|backup)$/i, '')
      .split('.')
      .at(-1)
      .toLowerCase(),
    state: 'unknown',
    guard: '',
    revision: 'a',
  },
  ...edit,
})
test('office, Markdown, HTML and other public documents follow the same conservative grouping', () => {
  for (const ext of [
    'md',
    'markdown',
    'html',
    'htm',
    'docx',
    'doc',
    'ppt',
    'pptx',
    'xlsx',
    'xls',
    'xlsm',
    'csv',
    'pdf',
    'odt',
  ]) {
    const files = [
      '方案',
      '方案 (1)',
      '方案（2）',
      '方案_修订版',
      '方案-最终版',
      '方案-副本',
      '方案 的副本',
      '方案-v2.1',
      '方案（修订版）',
      '方案-final',
      '方案_备份_20261119',
      '方案_副本 (1)',
      'Copy of 方案',
      '方案v3',
      '方案 (v5)',
    ].map((stem) => doc(stem + '.' + ext))
    const groups = documentFamilies(files)
    assert.equal(groups.length, 1, ext)
    assert.equal(
      groups[0].versions.length,
      files.length,
      JSON.stringify(files.map((f) => asVersion(f).title)),
    )
    assert.equal(groups[0].title, '方案.' + ext)
  }
})
test('business dates, numbered parts, other folders and different formats are independent', () => {
  const unrelated = [
    '月报_202610.xlsx',
    '月报_202611.xlsx',
    '客户_20261201.md',
    '客户_20261202.md',
    '客户.md',
    '客户 (2026).md',
    '客户-1.md',
    '客户-2.md',
    '客户-英文版.md',
    '客户-中文版.md',
    '图表.xlsx',
    '图表.pdf',
    'book.html',
    'book2.html',
    '~$客户-v2.md',
  ]
  assert.deepEqual(documentFamilies(unrelated.map((s) => doc(s))), [])
  const byDate = ['客户-20261201', '客户-20261202', '客户-修订版-20261201', '客户-20261201-v3']
  const groups = documentFamilies(byDate.map((s) => doc(s + '.pdf')))
  assert.equal(groups.length, 1)
  assert.equal(groups[0].versions.length, 3)
  assert.deepEqual(documentFamilies([doc('客户.md', 'D:/a'), doc('客户-v2.md', 'D:/b')]), [])
  assert.deepEqual(documentFamilies([doc('客户.md', '/vol/A'), doc('客户-v2.md', '/vol/a')]), [])
})
test('a wrapper or backup folder may hold the only known copy', () => {
  const files = [
    doc('预算.xlsx.bak'),
    doc('预算.xlsx', 'D:/project/outputs/备份'),
    doc('预算.xlsx'),
  ]
  assert.equal(documentFamilies(files)[0].versions.length, 3)
  assert.equal(documentFamilies(files.slice(0, 1))[0].lone, true)
  assert.equal(documentFamilies(files.slice(0, 1))[0].title, '预算.xlsx.bak')
  assert.equal(documentFamilies(files.slice(1, 2))[0].directory, 'D:/project/outputs/备份')
  assert.equal(documentFamilies([doc('预算.xlsx')]).length, 0)
  assert.equal(documentFamilies([doc('预算.xlsx', 'D:/work/备份-2026-12-18')])[0].lone, true)
  assert.equal(documentFamilies([doc('实习月报_备份.docx')])[0].lone, true)
  assert.equal(
    documentFamilies([doc('实习月报_备份.docx', undefined, { exists: false })]).length,
    0,
  )
})
test('different sources stay visible but never get batched together', () => {
  const base = doc('宣传稿.docx')
  const next = doc('宣传稿-定稿.docx', undefined, { thread: 's2' })
  const delta = doc('宣传稿(1).docx', undefined, { owner: 'workbuddy' })
  const group = documentFamilies([base, base, next, delta])[0]
  assert.equal(group.versions.length, 3)
  assert.equal(batches(group.versions).length, 3)
  assert.equal(group.completed, false)
  base.document.state = 'completed'
  assert.equal(documentFamilies([base, next])[0].completed, true)
  next.document.state = 'active'
  assert.equal(documentFamilies([base, next])[0].completed, false)
  assert.notEqual(versionKey(asVersion(base)), versionKey(asVersion({ ...base, stamp: 'new' })))
  assert.notEqual(
    versionKey(asVersion(base)),
    versionKey(asVersion({ ...base, document: { ...base.document, revision: 'b' } })),
  )
})
test('multiple revisions are sorted by actual modification time without using names to choose survivors', () => {
  const group = documentFamilies([
    doc('材料-v3.pptx'),
    doc('材料-草稿.pptx', undefined, { modified_at: '2026-12-13T00:00:00Z' }),
  ])[0]
  assert.equal(group.versions[0].file.name, '材料-草稿.pptx')
  assert.equal(group.versions.length, 2)
  assert.equal(group.size, 1000)
})

test('explicit annotated copies need an original in that folder and keep business dates', () => {
  const labels = [
    '计划.bak-20261218-重排前',
    '计划.bak-20261218-加注前',
    '计划-v2-重绘图表',
    '计划-v3改进说明',
  ]
  const docs = labels.map((name) => doc(name + '.docx'))
  assert.deepEqual(documentFamilies(docs), [])
  const families = documentFamilies([
    ...docs,
    doc('计划.docx'),
    doc('计划-v2-英文版.docx'),
    doc('计划-v2-20261218.docx'),
    doc('计划-v2-内部.docx'),
    doc('计划-v2-公开.docx'),
    doc('计划-20261218.docx', 'D:/b'),
  ])
  assert.equal(families.length, 1)
  assert.equal(families[0].versions.length, 5)
  assert.equal(families[0].versions.filter((v) => v.backup).length, 2)
  assert.deepEqual(documentFamilies([doc('计划-v2-重绘图表.docx'), doc('计划.docx', 'D:/b')]), [])
})
test('comparison shortcut leaves a reference in each equal set and never chooses protected or busy items', () => {
  const files = [
    '表.xlsx',
    '表(1).xlsx',
    '表(2).xlsx',
    '表(3).xlsx',
    '表(4).xlsx',
    '表-v5.xlsx',
    '表-v6.xlsx',
  ].map((n) => doc(n))
  const id = files.map((f) => f.id)
  files[2].document.guard = 'active'
  files[5].document.guard = 'kept'
  files[5].kept = true
  files[0].size = files[1].size = files[2].size = files[3].size = 500
  files[4].size = files[5].size = 900
  files[6].size = 901
  const versions = files.map((f) => asVersion(f))
  assert.equal(sameSize(versions).length, 6)
  assert.deepEqual(
    identicalExtras(versions, [id.slice(0, 4), id.slice(4, 6)], new Set([id[3]])).map(
      (v) => v.file.id,
    ),
    [id[1], id[4]],
  )
  assert.deepEqual(identicalExtras(versions, [[id[0], 'not-in-current-group']], new Set()), [])
  const onlyFinal = ['表(1).xlsx', '表-最终版.xlsx', '表-v2.xlsx'].map((n) => asVersion(doc(n)))
  assert.deepEqual(identicalExtras(onlyFinal, [onlyFinal.map((v) => v.file.id)], new Set()), [
    onlyFinal[0],
  ])
  const many = Array.from({ length: 30 }, (_, i) => asVersion(doc('表(' + i + ').xlsx')))
  assert.equal(identicalExtras(many, [many.map((v) => v.file.id)], new Set()).length, 16)
})
test('a supplementary or missing document cannot authorize further browsing', () => {
  const base = doc('文章.md')
  const choices = folderChoices([
    base,
    doc('表.xlsx'),
    doc('汇报.pptx', 'C:/prim/backup', { folder: { id: base.id, stamp: 'test' } }),
    doc('a.md', 'D:/lost', { exists: false }),
    doc('x.md', 'C:/p/.config/old'),
    doc('y.md', 'C:/node_modules'),
    doc('z.md', 'E:'),
    doc('temp.md', '/tmp', { stamp: '' }),
  ])
  assert.deepEqual([...choices], [['D:/project/outputs', { id: base.id, stamp: 'test' }]])
})
