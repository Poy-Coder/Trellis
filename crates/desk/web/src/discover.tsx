import { useEffect, useState } from 'react'
import {
  ArrowRight,
  FolderSearch,
  Database,
  ShieldCheck,
  ChevronDown,
  Copy,
  Trash2,
} from 'lucide-react'
import { useDesk, request, copy, type Panel, type Profile } from './store'
import type { ModelProfile } from './modelSettings'
import { bytes } from './fileSize'
import './discover.css'
type FileRow = { path: string; size: number }
type Probe = { roots: string[]; files: FileRow[]; partial: boolean }
type Plan = Pick<Profile, 'mode' | 'kind' | 'list' | 'fields'> & {
  columns: string[]
  score: number
}
type Found = { path: string; kind: string; plans: Plan[]; sample: string }
type Test = { sessions: number; tasks: number; memories: number; titles: string[] }
const roles: Record<string, string> = { sessions: '会话', tasks: '任务', memories: '记忆' }
const columns: Record<string, string> = {
  title: '标题',
  id: '记录编号',
  session: '关联会话',
  updated: '更新时间',
  state: '状态',
  workspace: '工作区',
  detail: '摘要或正文',
}
const leaf = (p: string) => p.split(/[\\/]/).at(-1)
const label = (p: Plan) =>
  p.kind === 'sqlite' ? '表 ' + p.list : p.list === '$' ? '根记录' : p.list
export function Discover({ p }: { p: Panel }) {
  const d = useDesk()
  const previous = d.data.mappings?.find((v) => v.id === p.id)
  const [name, setName] = useState(previous?.profile.name || p.agent || '')
  const [path, setPath] = useState(previous?.profile.path || p.sid || '')
  const [files, setFiles] = useState<Probe>()
  const [found, setFound] = useState<Found>(),
    [plan, setPlan] = useState<Plan>()
  const [preview, setPreview] = useState<Test>()
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState(''),
    [answer, setAnswer] = useState('')
  const [models, setModels] = useState<ModelProfile[]>([])
  const [modelId, setModelId] = useState('')
  const ready = models.find((m) => m.id === modelId) || models[0]
  const [review, setReview] = useState(false),
    [remove, setRemove] = useState(false)
  const [sample, setSample] = useState(false)
  const profile =
    plan && found
      ? {
          name: name.trim(),
          path: found.path,
          kind: plan.kind,
          mode: plan.mode,
          fields: plan.fields,
          list: plan.list,
        }
      : undefined
  function invalidate() {
    setPreview(undefined)
    setAnswer('')
    setReview(false)
    setRemove(false)
  }
  function reset() {
    invalidate()
    setError('')
    setFound(undefined)
    setPlan(undefined)
    setSample(false)
  }
  function choose(v?: Plan) {
    invalidate()
    setPlan(v)
    setError('')
  }
  async function load(file: string) {
    reset()
    const inspected = await request<Found>('source-inspect', { path: file })
    setFound(inspected)
    const old = previous?.profile
    const match = old && old.path === file && inspected.plans.find((q) => q.list === old.list)
    setPlan(match && old ? { ...match, ...old } : inspected.plans[0])
    if (!inspected.plans.length)
      setError('文件可读，但没有可直接映射的记录。可换用历史索引或客户端导出文件。')
  }
  async function run(work: () => Promise<void>) {
    if (busy) return
    setBusy(true)
    setError('')
    try {
      await work()
    } catch (e) {
      setError((e as Error).message)
    } finally {
      setBusy(false)
    }
  }
  function probe() {
    run(async () => {
      reset()
      setFiles(undefined)
      const result = await request<Probe>('source-search', { path, name })
      setFiles(result)
      if (result.files.length) await load(result.files[0].path)
    })
  }
  useEffect(() => {
    request<{ profiles: ModelProfile[] }>('manager-info', { profiles: true })
      .then((r) => setModels(r.profiles.filter((m) => m.configured && m.trusted)))
      .catch(() => {})
    if (previous || p.sid || p.agent) probe()
  }, [])
  const proposal = plan
    ? [
        '将 ' + label(plan) + ' 作为' + roles[plan.mode] + '来源。',
        plan.fields.title ? '标题取自 ' + plan.fields.title + '。' : '请选择可用的标题字段。',
        plan.fields.id
          ? '用 ' + plan.fields.id + ' 区分记录。'
          : '没有编号时按标题生成本地标识，同名记录可能合并。',
        !plan.fields.updated ? '未提供更新时间，使用文件修改时间。' : '',
        !plan.fields.state && plan.mode !== 'memories'
          ? '未提供状态的记录将标成未上报或待确认。'
          : '',
      ].join('')
    : ''
  const prompt =
    found && plan
      ? [
          '请根据这些文件结构帮我接入一个新的桌面 Agent。用简明中文说明适合的集合、用途、字段对应、缺失信息和验证步骤。只根据所给资料分析，不执行命令或修改文件。',
          'Agent 名称 ' + name,
          '文件类型 ' + found.kind,
          '建议 ' + proposal,
          '集合及字段 ' +
            JSON.stringify(
              found.plans.slice(0, 8).map((v) => ({ list: v.list, columns: v.columns })),
            ),
          sample && found.sample ? '已选择的本机摘录 ' + found.sample : '',
        ]
          .filter(Boolean)
          .join('\n')
          .slice(0, 2900)
      : ''
  const disabled = busy || d.busy
  return (
    <div className="discoverBody">
      <div className="discoverNote">
        <ShieldCheck size={17} />
        <span>只读检查本机文件。仅在你确认后保存 Trellis 字段映射，不更改 Agent 的配置。</span>
      </div>
      <fieldset disabled={disabled}>
        <label>
          Agent 名称
          <input
            placeholder="例如 Nova"
            aria-label="新 Agent 名称"
            maxLength={48}
            value={name}
            onChange={(e) => {
              setName(e.target.value)
              invalidate()
            }}
          />
        </label>
        <label>
          本机文件或目录
          <input
            value={path}
            aria-label="本机文件或目录"
            placeholder={
              d.h.server.demo
                ? '只读取演示目录 demo-feeds'
                : '留空按名称查找，或粘贴任意本机绝对路径'
            }
            onChange={(e) => {
              reset()
              setFiles(undefined)
              setPath(e.target.value)
            }}
            onKeyDown={(e) => {
              if (e.key === 'Enter') probe()
            }}
          />
        </label>
        <div className="line">
          <button className="btn primary" onClick={probe}>
            <FolderSearch size={15} />
            {busy ? '处理中…' : '只读检查'}
          </button>
          <span>可读取 JSON、JSONL、SQLite 和 UTF-8 文本</span>
        </div>
        {files && (
          <>
            <div className="line fileCount">
              找到 {files.files.length} 个候选文件{files.partial ? ' · 已限制列表长度' : ''}
              {files.roots.length > 0 && (
                <span title={files.roots.join('\n')}> · {files.roots.length} 处来源</span>
              )}
            </div>
            {!files.files.length ? (
              <p>没有找到可读文件。请粘贴该客户端的数据目录或导出文件路径，可检查其他本机磁盘。</p>
            ) : (
              <details className="sourceFiles" open={!found}>
                <summary>
                  <ChevronDown size={14} />
                  {found ? leaf(found.path) : '选择要检查的本机文件'}
                </summary>
                <div>
                  {files.files.map((f) => (
                    <button
                      key={f.path}
                      title={f.path}
                      className={'filePick ' + (found?.path === f.path ? 'chosen' : '')}
                      onClick={() => run(() => load(f.path))}
                    >
                      <span className="grow ellipsis">
                        {leaf(f.path)}
                        <small className="ellipsis">{f.path}</small>
                      </span>
                      <small>{bytes(f.size)}</small>
                    </button>
                  ))}
                </div>
              </details>
            )}
          </>
        )}
        {found && plan && profile && (
          <>
            <div className="mappingTitle">
              <Database size={17} />
              建议接入方案
              <span className="spacer" />
              <button
                title="复制接入方案"
                className="textBtn"
                onClick={() => copy(proposal + '\n' + JSON.stringify(profile, null, 2), d.toast)}
              >
                <Copy size={14} />
                复制方案
              </button>
            </div>
            <p className="sourcePath">{found.path}</p>
            <div className="discoverGrid">
              <label>
                集合
                <select
                  aria-label="集合"
                  value={plan.list}
                  onChange={(e) => choose(found.plans.find((x) => x.list === e.target.value))}
                >
                  {found.plans.map((v) => (
                    <option key={v.list} value={v.list}>
                      {label(v)}
                    </option>
                  ))}
                </select>
              </label>
              <label>
                记录用途
                <select
                  aria-label="记录用途"
                  value={plan.mode}
                  onChange={(e) => choose({ ...plan, mode: e.target.value })}
                >
                  {Object.entries(roles).map(([k, v]) => (
                    <option value={k} key={k}>
                      {v}
                    </option>
                  ))}
                </select>
              </label>
            </div>
            <p>{proposal}</p>
            {found.kind === 'sqlite' && <p>使用只读主库快照。尚未写回主库的记录可能暂不可见。</p>}
            {found.sample && (
              <details>
                <summary>本机文本预览</summary>
                <pre>{found.sample}</pre>
              </details>
            )}
            <details open={!plan.fields.title}>
              <summary>核对字段映射 · {plan.columns.length} 个可选字段</summary>
              <div className="discoverGrid">
                {Object.entries(columns).map(([k, v]) => (
                  <label key={k}>
                    {v}
                    <select
                      aria-label={v + '字段'}
                      value={plan.fields[k] || ''}
                      onChange={(e) =>
                        choose({ ...plan, fields: { ...plan.fields, [k]: e.target.value } })
                      }
                    >
                      <option value="">不映射</option>
                      {plan.columns.map((c) => (
                        <option key={c} value={c}>
                          {c}
                        </option>
                      ))}
                    </select>
                  </label>
                ))}
              </div>
            </details>
            {ready?.configured && (
              <details onToggle={(e) => setReview(e.currentTarget.open)}>
                <summary>请 {ready.model} 分析结构 · 发送前核对</summary>
                {review && (
                  <>
                    <select
                      aria-label="接入建议模型"
                      value={ready.id}
                      disabled={busy}
                      onChange={(e) => {
                        setModelId(e.target.value)
                        setAnswer('')
                        setSample(false)
                      }}
                    >
                      {models.map((m) => (
                        <option key={m.id} value={m.id}>
                          {m.name} · {m.model}
                        </option>
                      ))}
                    </select>
                    <div className="sub">{ready.base_url}</div>
                    {found.sample && (
                      <label className="line">
                        <input
                          type="checkbox"
                          checked={sample}
                          onChange={(e) => setSample(e.target.checked)}
                        />
                        附带上方文本预览
                      </label>
                    )}
                    <pre>{prompt}</pre>
                    <button
                      className="btn"
                      onClick={() =>
                        run(async () => {
                          const r = await request<{ reply: string }>('manager-ask', {
                            question: prompt,
                            scope: '接入方案',
                            purpose: 'setup',
                            profile_id: ready.id,
                            model: ready.model,
                            identity: ready.identity,
                          })
                          setAnswer(r.reply)
                        })
                      }
                    >
                      确认发给模型
                    </button>
                    {answer && <div className="advice">{answer}</div>}
                  </>
                )}
              </details>
            )}
            <div className="line testLine">
              <button
                className="btn"
                disabled={!name.trim() || !plan.fields.title}
                onClick={() =>
                  run(async () => {
                    setPreview(await request<Test>('source-preview', { profile }))
                  })
                }
              >
                试读记录
                <ArrowRight size={14} />
              </button>
              <span>每个集合最多同步 500 条</span>
            </div>
            {preview && (
              <div className="sampleList">
                <strong>
                  试读成功 · {preview.sessions} 个会话 · {preview.tasks} 项任务 · {preview.memories}{' '}
                  条记忆
                </strong>
                {preview.titles.map((title, i) => (
                  <p key={i} className="ellipsis">
                    {title}
                  </p>
                ))}
                <button
                  className="btn primary"
                  onClick={() =>
                    d.save('source-save', { profile }, '已保存只读映射', () => {
                      d.close()
                      d.go('settings')
                    })
                  }
                >
                  确认接入
                </button>
              </div>
            )}
          </>
        )}
        {error && <p className="dangerText">{error}</p>}
        {previous && (
          <button
            className="textBtn dangerText unlinkSource"
            onClick={() =>
              remove
                ? d.save('source-remove', { id: p.id }, '已移除映射，原文件未改动', d.close)
                : setRemove(true)
            }
          >
            <Trash2 size={14} />
            {remove ? '确认仅移除本地映射' : '移除映射'}
          </button>
        )}
      </fieldset>
    </div>
  )
}
