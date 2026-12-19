import { useState } from 'react'
import { GitCompareArrows } from 'lucide-react'
import { request, time } from './store'
import { pickRef, type Version } from './documentVersions'

type Diff =
  | { kind: 'same' }
  | { kind: 'text'; left: number; right: number; shared: number }
  | { kind: 'office'; areas: { name: string; changed: number; left: number; right: number }[] }

function Findings({ result }: { result: Diff }) {
  if (result.kind === 'same') return <strong>两份文件的字节完全相同。</strong>
  if (result.kind === 'text')
    return (
      <>
        <strong>
          仅 A 有 {result.left} 行 · 两份共有 {result.shared} 行 · 仅 B 有 {result.right} 行
        </strong>
        <div>
          按非空原文行核对，重复行分别计数，忽略行序和换行格式。HTML 比对源代码，CSV 按文本行统计。
        </div>
      </>
    )
  return (
    <>
      {result.areas.length ? (
        <>
          <strong>这些部分有差异</strong>
          <ul>
            {result.areas.map((a) => (
              <li key={a.name}>
                <b>{a.name}</b>{' '}
                {[
                  a.changed ? a.changed + ' 个组件有改动' : '',
                  a.left ? '仅 A 有 ' + a.left + ' 个组件' : '',
                  a.right ? '仅 B 有 ' + a.right + ' 个组件' : '',
                ]
                  .filter(Boolean)
                  .join(' · ')}
              </li>
            ))}
          </ul>
        </>
      ) : (
        <strong>包内组件一致，文件本身的字节不同。</strong>
      )}
      <div>
        比较 Office 内部组件，格式、排序或保存方式也会造成差异。组件数无法说明具体改了几处内容。
      </div>
    </>
  )
}

export function canSummarize(ext: string) {
  return /^(?:md|markdown|mdown|txt|html?|csv|tsv|doc[xm]|xls[xm]|ppt[xm]|ppsx)$/.test(ext)
}

// Choosing a comparison pair never selects either file for an assignment.
export function DifferenceButton({ open, toggle }: { open: boolean; toggle: () => void }) {
  return (
    <button className="btn dvDiffToggle" aria-expanded={open} onClick={toggle}>
      <GitCompareArrows size={15} />
      {open ? '收起对照' : '对照两份'}
    </button>
  )
}
export function VersionDifference({ versions }: { versions: Version[] }) {
  const [left, chooseLeft] = useState(1),
    [right, chooseRight] = useState(0)
  const [result, show] = useState<Diff>()
  const [error, fail] = useState('')
  const [busy, check] = useState(false)
  const a = versions[left],
    b = versions[right]
  const office = /^(?:doc|xls|ppt|pps)/.test(a.file.document.ext)
  const oversized = [a, b].some((v) => (v.file.size ?? 0) > (office ? 16 : 4) * 1024 * 1024)
  function selector(label: string, value: number, choose: (n: number) => void) {
    return (
      <label>
        {label}
        <select
          aria-label={'对照版本 ' + label}
          value={value}
          title={versions[value].file.path}
          disabled={busy}
          onChange={(e) => {
            choose(Number(e.target.value))
            show(undefined)
            fail('')
          }}
        >
          {versions.map(({ file: f, label: tag }, i) => (
            <option key={f.id} value={i}>
              {tag === '备份目录' ? '备份目录 / ' : ''}
              {f.name} · {time(f.modified_at || undefined)}
            </option>
          ))}
        </select>
      </label>
    )
  }
  async function compare() {
    check(true)
    fail('')
    show(undefined)
    try {
      show(
        await request<Diff>('artifact-diff', {
          files: [pickRef(a), pickRef(b)],
          folder: a.file.folder || b.file.folder,
        }),
      )
    } catch (e) {
      fail(e instanceof Error ? e.message : '未能读取两份文件，请重新核对')
    } finally {
      check(false)
    }
  }
  return (
    <section className="dvDiff" aria-label="版本差异">
      <div className="dvPair">
        {selector('A', left, chooseLeft)}
        {selector('B', right, chooseRight)}
        <button className="btn" onClick={compare} disabled={busy || left === right || oversized}>
          {busy ? '正在对照…' : '在本机查看差异'}
        </button>
      </div>
      <div>
        {left === right
          ? '请选两份不同文件。'
          : oversized
            ? '超出对照上限，每份最多 ' + (office ? 16 : 4) + ' MiB。'
            : '点击后仅在本机读取这两份文件，不保存或发送正文。对照不会勾选文件。'}
      </div>
      {error && (
        <p className="dvIssue" role="alert">
          {error}
        </p>
      )}
      {result && (
        <div className="dvFindings" role="status">
          <Findings result={result} />
        </div>
      )}
    </section>
  )
}
