import { useEffect, useRef, useState } from 'react'
import { ArrowRight, CheckCircle2, FlaskConical, Plus, RefreshCw, ShieldCheck } from 'lucide-react'
import { request, time, useDesk } from './store'
import { mcpAgents } from './clients'
import { ReviewForm, ReviewRecord, type Review } from './methodReviews'
import './workMethods.css'

export type Recipe = {
  transfer?: { when: string; principle: string; boundary: string }
  title: string
  keyword: string
  metric: 'seconds' | 'rework'
  steps: string
  verify: string
  avoid: string
}
type Sample = {
  task: string
  actor: string
  baseline: number | null
  actual: number | null
  checked: boolean
  at: number
  invalid: boolean
  accepted: boolean
  gain: boolean
}
type Card = {
  id: string
  owner: string
  project: string
  mode: 'trial' | 'shared' | 'paused'
  recipe: Recipe
  round: number
  version: string
  samples: Sample[]
  wins: number
  ready: boolean
}
type Model = {
  id: string
  revision: string
  name: string
  model: string
  available: boolean
  base_url: string
  reason?: string
}
type State = {
  choices?: Model[]
  learning?: {
    enabled: boolean
    paused?: boolean
    profile?: Model
    preflight?: boolean
    recognition?: boolean
    recognition_stats?: Record<string, number>
    counts?: Record<string, number>
    checks?: Record<string, number>
  }
  enabled: boolean
  automatic?: boolean
  items: Card[]
  reviews?: Review[]
  policy: { days: number; required: number; seconds: number; percent: number }
}
export type Run = (args: Record<string, unknown>, success?: string) => Promise<boolean>

const example: Recipe = {
  title: '先分币种核小计，再核汇率',
  keyword: '核对预算',
  metric: 'rework',
  steps: '先按原币种逐项核对小计，找出不一致的组，再检查汇率日期和舍入规则。',
  verify: '分组小计与原表相符，换算后合计与目标表一致。',
  avoid: '缺少原币种明细，或汇率口径还没确定。',
}
const fields = [
  ['title', '方法名称', 40],
  ['keyword', '任务词或标签', 24],
  ['steps', '怎么做', 160],
  ['verify', '怎样核验', 90],
  ['avoid', '何时不用', 90],
] as const
const metricName = (r: Recipe) => (r.metric === 'rework' ? '返工次数' : '耗时（秒）')
function RecipeDetails({ recipe: r }: { recipe: Recipe }) {
  return (
    <dl className="wmDetails">
      <dt>匹配</dt>
      <dd>
        {r.transfer ? '任务摘要' : '任务标题'}含「{r.keyword}」或带同名标签 · 对比{metricName(r)}
      </dd>
      {r.transfer && (
        <>
          <dt>适用条件</dt>
          <dd>{r.transfer.when}</dd>
          <dt>检查原则</dt>
          <dd>{r.transfer.principle}</dd>
          <dt>适用边界</dt>
          <dd>{r.transfer.boundary}</dd>
        </>
      )}
      {fields.slice(2).map(([name, label]) => (
        <div key={name}>
          <dt>{label}</dt>
          <dd>{r[name]}</dd>
        </div>
      ))}
    </dl>
  )
}

function TrialForm({
  seed,
  review,
  source,
  cancel,
  run,
  busy,
}: {
  seed: boolean
  review?: Review
  source?: Card
  cancel?: () => void
  run: Run
  busy: boolean
}) {
  const d = useDesk()
  const agents = mcpAgents(d.h.agents)
  const initial = source?.recipe ?? review?.response?.proposal ?? (seed ? example : undefined)
  return (
    <form
      className="box wmBlock wmForm"
      onSubmit={async (e) => {
        e.preventDefault()
        const values = new FormData(e.currentTarget)
        const read = (name: string) => String(values.get(name) ?? '').trim()
        const recipe = Object.fromEntries([
          ...fields.map(([k]) => [k, read(k)]),
          ['metric', read('metric')],
        ])
        if (
          await run(
            review
              ? {
                  action: 'adopt',
                  id: review.id,
                  version: review.version,
                  owner: read('owner'),
                  recipe,
                }
              : { action: 'create', project: read('project'), owner: read('owner'), recipe },
            '已保存，仅试用端可见',
          )
        )
          cancel?.()
      }}
    >
      <h3>{source ? '在其他项目试用' : review ? '核对并编辑候选方法' : '添加试用方法'}</h3>
      {source && (
        <p>
          只复制下面的做法，不复制原项目的摘录、试用结果或共享状态。请按新场景调整任务词和核验条件。
        </p>
      )}
      {review && (
        <p>只有下方的方法会提供给试用端。原始摘录和提炼理由留在本机，试用成绩从零开始。</p>
      )}
      <p>只写通用做法。请去掉姓名、客户资料、路径、链接和执行指令。保存后不会更改授权。</p>
      <div className="wmGrid">
        <label>
          中枢项目
          <select
            required
            name="project"
            disabled={!!review}
            defaultValue={review?.project ?? (d.h.projects.length === 1 ? d.h.projects[0].id : '')}
          >
            <option value="" disabled>
              请选择项目
            </option>
            {d.h.projects
              .filter((p) => p.id !== source?.project)
              .map((p) => (
                <option key={p.id} value={p.id}>
                  {p.name}
                </option>
              ))}
          </select>
        </label>
        <label>
          试用客户端
          <select
            required
            name="owner"
            defaultValue={review?.reviewer ?? (agents.some((a) => a.id === d.scope) ? d.scope : '')}
          >
            <option value="" disabled>
              选择能通过 MCP 接入的客户端
            </option>
            {agents.map((a) => (
              <option key={a.id} value={a.id}>
                {d.agentName(a.id)}
              </option>
            ))}
          </select>
        </label>
        {fields.map(([key, label, n], i) => (
          <label key={key} className={i >= 2 ? 'wmWide' : ''}>
            {label}
            <input
              required
              name={key}
              maxLength={n}
              defaultValue={initial?.[key] ?? ''}
              placeholder={example[key]}
            />
          </label>
        ))}
        <label>
          对比指标
          <select name="metric" defaultValue={initial?.metric ?? example.metric}>
            <option value="rework">返工次数</option>
            <option value="seconds">耗时（秒）</option>
          </select>
        </label>
      </div>
      <div className="capFlex">
        <button className="btn primary" disabled={busy}>
          保存试用
        </button>
        {cancel && (
          <button type="button" className="btn" disabled={busy} onClick={cancel}>
            取消
          </button>
        )}
      </div>
    </form>
  )
}

function sampleLabel(s: Sample) {
  if (s.invalid) return '任务已变更'
  if (!s.checked) return '核验未通过'
  if (!s.gain) return '改善未达标'
  if (!s.accepted) return '等待验收'
  return '验收通过'
}

function Results({ card }: { card: Card }) {
  const d = useDesk()
  const unit = card.recipe.metric === 'seconds' ? '秒' : '次'
  return (
    <div className="wmResults">
      <p>旧方法 → 新方法 · 数值由 Agent 回报，请核对两次工作的范围是否一致</p>
      {card.samples.map((s) => {
        const task = d.hubTasks.get(s.task)
        return (
          <div key={s.task} className="wmResult">
            <div>
              {task ? (
                <button className="textBtn" onClick={() => d.open({ type: 'task', id: task.id })}>
                  {task.title}
                </button>
              ) : (
                '任务不在当前列表'
              )}
              <small>
                {d.agentName(s.actor)} · {time(new Date(s.at * 1000).toISOString())}
              </small>
            </div>
            <span>
              {s.baseline !== null && s.actual !== null ? (
                <>
                  {s.baseline} {unit} <ArrowRight size={13} /> {s.actual} {unit}
                </>
              ) : (
                '无对照值'
              )}
            </span>
            <span className={s.gain && s.accepted ? 'wmGood' : ''}>{sampleLabel(s)}</span>
          </div>
        )
      })}
    </div>
  )
}
const status = (c: Card) =>
  c.mode === 'paused'
    ? '已暂停'
    : c.mode === 'shared'
      ? c.ready
        ? '已共享'
        : '有效记录不足'
      : c.ready
        ? '待你复核'
        : '仅试用端可见'

function Method({
  card: c,
  review,
  required,
  run,
  busy,
}: {
  card: Card
  review?: Review
  required: number
  run: Run
  busy: boolean
}) {
  const d = useDesk()
  const [confirm, setConfirm] = useState<'share' | 'remove' | 'retry' | null>(null)
  const [copying, setCopying] = useState(false)
  const confirmArea = useRef<HTMLDivElement>(null)
  useEffect(() => {
    if (confirm) confirmArea.current?.scrollIntoView({ block: 'nearest' })
  }, [confirm])
  const project = d.projectName(c.project) || '原项目'
  const canShare = c.mode === 'trial' && c.ready
  const retry = c.mode === 'paused' || (c.mode === 'shared' && !c.ready)
  const act = (action: string, message: string) =>
    run({ id: c.id, version: c.version, action }, message)
  const pending = c.samples.filter((s) => s.gain && !s.accepted).length
  const reason = c.samples.find((s) => !s.gain)
  return (
    <article className="box wmBlock wmCard">
      <div className="capFlex">
        <span className={'wmBadge ' + (retry ? 'paused' : c.ready ? 'ready' : '')}>
          {status(c)}
        </span>
        <p>
          {project} · {d.agentName(c.owner)} 试用 · 第 {c.round} 轮
        </p>
        <span className="spacer" />
        <strong className={c.ready ? 'wmGood' : ''}>
          {c.wins} 项达标{!c.ready && ' / 需 ' + required + ' 项'}
        </strong>
      </div>
      <h3>{c.recipe.title}</h3>
      <RecipeDetails recipe={c.recipe} />
      {review && (
        <details>
          <summary>查看提炼出处和原始候选</summary>
          <ReviewRecord review={review} />
          {review.response?.proposal && (
            <>
              <b>{review.response.proposal.title}</b>
              <RecipeDetails recipe={review.response.proposal} />
            </>
          )}
        </details>
      )}
      {c.samples.length > 0 && (
        <details className="wmEvidence" open={confirm === 'share' || undefined}>
          <summary>
            查看 {c.samples.length} 条对照记录{pending > 0 ? ' · ' + pending + ' 项待验收' : ''}
          </summary>
          <Results card={c} />
        </details>
      )}
      {!confirm &&
        (retry ? (
          <p>
            {reason ? sampleLabel(reason) + '，已停止推荐。' : '当前已停止推荐。'}{' '}
            重新试用后需收集新的对照。
          </p>
        ) : canShare ? (
          <p>已满足试用条件。核对方法和对照值后，你可以决定是否共享。</p>
        ) : c.mode === 'trial' ? (
          <p>
            下次由 {d.agentName(c.owner)}{' '}
            认领匹配的中枢任务时，会收到这条方法。等待可比实测，无需补录。
          </p>
        ) : (
          <p>同项目的其他 Agent 在获准读取匹配任务后，也能看到这条方法。</p>
        ))}
      {copying ? (
        <TrialForm seed={false} source={c} run={run} busy={busy} cancel={() => setCopying(false)} />
      ) : confirm ? (
        <div ref={confirmArea} className="wmConfirm" role="group" aria-label="确认操作">
          {confirm === 'share' ? (
            <>
              <strong>确认共享给「{project}」中的其他 Agent？</strong>
              <p>
                请检查上方的名称、匹配条件、步骤、核验与限制，确保无私密信息且对照可比。方法会进入匹配任务的接续包，对照记录和原任务内容不会随附。
              </p>
              <button
                className="btn primary"
                disabled={busy}
                onClick={() => act('share', '已共享给同项目的匹配任务')}
              >
                确认共享
              </button>
            </>
          ) : confirm === 'remove' ? (
            <>
              <p>
                移除这条方法、关联的复盘摘录及全部轮次的对照记录？原任务会保留，移除后无法撤销。
              </p>
              <button
                className="btn red"
                disabled={busy}
                onClick={() => act('remove', '已移除方法和对照记录')}
              >
                确认移除
              </button>
            </>
          ) : (
            <>
              <p>重新从零开始统计，只向原试用端推荐。此前的任务不能重复计入。</p>
              <button
                className="btn primary"
                disabled={busy}
                onClick={() => act('retry', '已开始新一轮试用')}
              >
                开始新一轮
              </button>
            </>
          )}
          <button className="btn" disabled={busy} onClick={() => setConfirm(null)}>
            取消
          </button>
        </div>
      ) : (
        <div className="capFlex">
          {canShare && (
            <button className="btn primary" disabled={busy} onClick={() => setConfirm('share')}>
              <ShieldCheck size={16} />
              复核后共享
            </button>
          )}
          {retry ? (
            <button className="btn" disabled={busy} onClick={() => setConfirm('retry')}>
              重新试用
            </button>
          ) : (
            <button className="btn" disabled={busy} onClick={() => act('pause', '已暂停推荐')}>
              暂停推荐
            </button>
          )}
          {!retry && d.h.projects.length > 1 && (
            <button className="btn" disabled={busy} onClick={() => setCopying(true)}>
              在其他项目试用
            </button>
          )}
          <button className="textBtn" disabled={busy} onClick={() => setConfirm('remove')}>
            移除
          </button>
        </div>
      )}
    </article>
  )
}

function CheckTools({ state, run, busy }: { state: State; run: Run; busy: boolean }) {
  const [selection, select] = useState('')
  const [preflight, setPreflight] = useState(true)
  const [recognition, setRecognition] = useState(false)
  const { profile, enabled, counts = {}, checks = {}, preflight: checking } = state.learning ?? {}
  const choices = state.choices ?? []
  const model = choices.find((m) => m.id === selection && m.available)
  const stats = state.learning?.recognition_stats || {}
  const failed = (counts.failed || 0) + (checks.failed || 0) + (stats.failed || 0)
  const paused =
    enabled &&
    (state.learning?.paused ??
      (!profile || counts.unavailable || checks.unavailable || stats.unavailable))
  return (
    <section className="box wmBlock wmChecks">
      <div className="capFlex">
        <ShieldCheck size={18} />
        <h3>交付前检查</h3>
        <small>
          {paused ? '调用已暂停' : enabled ? (checking ? '已启用' : '仅复盘') : '未启用'}
        </small>
        <span className="spacer" />
        {enabled && (
          <button
            className="btn"
            disabled={busy}
            onClick={() => run({ action: 'learning', enabled: false }, '已停用，队列已清空')}
          >
            停用并清空队列
          </button>
        )}
      </div>
      {enabled && (
        <>
          <b>
            {profile?.name} {profile?.model}
          </b>
          <div className="capFlex">
            近七天 · 待补查 {checks.asked || 0} · 补查后有回报 {checks.supplied || 0} · 仍无依据{' '}
            {checks.unconfirmed || 0} · 已提炼 {counts.trial || 0} · 调用失败 {failed}
          </div>
        </>
      )}
      {state.learning?.recognition && (
        <p>
          辅助识别已开启 · 已核对 {stats.checked || 0} 项 · 只展示线索，不合并任务、不改项目或记忆。
        </p>
      )}
      {!!paused && (
        <p role="alert">请核对原客户端的模型配置，再重新选择。失败的调用不会自动重发。</p>
      )}
      <details>
        <summary>{enabled ? '调整检查范围和模型' : '配置工作经验助手'}</summary>
        {!choices.length ? (
          <p>演示模式不调用真实模型。正式模式下可从本机配置选择，或先在管理助手中添加可用模型。</p>
        ) : (
          <>
            <select
              aria-label="检查模型"
              value={selection}
              onChange={(e) => select(e.target.value)}
            >
              <option value="">选择本机模型</option>
              {choices.map((m) => (
                <option key={m.id} value={m.id} disabled={!m.available}>
                  {m.name} · {m.model} · {m.base_url} {m.available ? '' : m.reason}
                </option>
              ))}
            </select>
            <label>
              <input
                type="checkbox"
                checked={preflight}
                onChange={(e) => setPreflight(e.target.checked)}
              />{' '}
              查找重复要求并在交付前核对证据
            </label>
            <label>
              <input
                type="checkbox"
                checked={recognition}
                onChange={(e) => setRecognition(e.target.checked)}
              />{' '}
              辅助识别任务、项目与规则冲突
            </label>
            {recognition && (
              <p>
                额外发送开启后 Codex 新请求短句，每条最多附同工作区 4
                条过滤后的旧请求。规则仅发送动作类别。每天最多 2
                批，计入总限额。只给线索，不改归属或原文。
              </p>
            )}
            <p>
              经验复用会发送启用后新派的任务摘要、方法原则，以及验收后的执行回报、核验短句和适用方法。
              {preflight ? '查重会附上最近最多 24 条同项目本端已验收任务的过滤摘要。' : ''}
              内容可能含业务细节并产生费用。每 24 小时最多 12 次，切换会清空原队列。
            </p>
            {model && (
              <p>
                <b>{model.model}</b> · {model.base_url}
              </p>
            )}
            <button
              className="btn primary"
              disabled={!model || busy}
              onClick={async () => {
                if (
                  model &&
                  (await run(
                    {
                      action: 'learning',
                      enabled: true,
                      id: model.id,
                      revision: model.revision,
                      transfer: true,
                      preflight,
                      recognition,
                    },
                    '已启用工作经验助手',
                  ))
                )
                  select('')
              }}
            >
              确认范围并启用
            </button>
          </>
        )}
      </details>
    </section>
  )
}

export function WorkMethods() {
  const d = useDesk()
  const [query, setQuery] = useState('')
  const [state, setState] = useState<State>()
  const [form, setForm] = useState<'blank' | 'example' | 'review' | null>(null)
  const [busy, setBusy] = useState(true)
  const [error, setError] = useState('')
  useEffect(() => {
    let active = true
    request<State>('work-methods', { action: 'view', list_models: true })
      .then((data) => {
        if (active) setState(data)
      })
      .catch((e) => {
        if (active) setError(String(e.message || e))
      })
      .finally(() => {
        if (active) setBusy(false)
      })
    return () => {
      active = false
    }
  }, [])
  // Keep the visible page current without interrupting an edit or racing a write.
  const revision = useRef(0)
  useEffect(() => {
    if (!state?.enabled || busy || form) return
    let active = true
    let loading = false
    async function sync() {
      if (loading || document.hidden) return
      loading = true
      const before = revision.current
      try {
        const data = await request<State>('work-methods', { action: 'view', list_models: true })
        if (active && before === revision.current) setState(data)
      } catch {
        // Transient connection errors can retry on the next tick.
      } finally {
        loading = false
      }
    }
    const timer = window.setInterval(sync, 5000)
    document.addEventListener('visibilitychange', sync)
    return () => {
      active = false
      window.clearInterval(timer)
      document.removeEventListener('visibilitychange', sync)
    }
  }, [state?.enabled, busy, form])
  const run: Run = async (args, success) => {
    if (busy) return false
    revision.current++
    setBusy(true)
    setError('')
    try {
      const data = await request<State>('work-methods', { ...args, list_models: true })
      setState(data)
      if (!data.enabled) setForm(null)
      if (
        !data.enabled ||
        args.action === 'adopt' ||
        args.action === 'create' ||
        args.action === 'remove'
      )
        setQuery('')
      if (success) d.toast(success)
      return true
    } catch (e) {
      const message = e instanceof Error ? e.message : String(e)
      setError(message)
      d.toast(message)
      return false
    } finally {
      setBusy(false)
    }
  }
  const refresh = (
    <button className="btn" disabled={busy} onClick={() => run({ action: 'view' })}>
      <RefreshCw size={15} className={busy ? 'spin' : ''} />
      刷新记录
    </button>
  )
  if (!state)
    return (
      <div className="capFlex">
        {busy ? (
          '正在读取工作方法…'
        ) : (
          <>
            <span role="alert">{error}</span>
            {refresh}
          </>
        )}
      </div>
    )
  const { policy: p, enabled: on, automatic, items, reviews = [] } = state
  const pending = reviews.filter((r) => !r.method && !r.automatic)
  const following = reviews.filter((r) => !r.method && r.automatic)
  const rules = (
    <>
      <p>
        同一项目里，Agent 接到同类任务时，接续包最多附一条适用的方法。不会带上其他 Agent
        的聊天、记忆或对照记录。
      </p>
      <div className="wmSteps">
        <div>
          <b>1　先在一个客户端试用</b>
          <p>随任务积累时，Agent 提交的自检经验在任务验收后进入试用。手动模式可逐条核对候选。</p>
        </div>
        <div>
          <b>2　比较两种做法</b>
          <p>
            {p.days} 天内有 {p.required} 项不同任务验收通过，每项都省时至少 {p.percent}% 且{' '}
            {p.seconds} 秒，或少返工至少 1 次。
          </p>
        </div>
        <div>
          <b>3　你确认后才共享</b>
          <p>只推荐给有权读取匹配任务的 Agent。核验失败或效果未达标，就暂停推荐。</p>
        </div>
      </div>
    </>
  )
  const sorted = items
    .filter((c) =>
      [d.projectName(c.project) ?? '', ...fields.map(([key]) => c.recipe[key])].some((v) =>
        v.toLowerCase().includes(query.trim().toLowerCase()),
      ),
    )
    .sort((a, b) => Number(b.mode === 'trial' && b.ready) - Number(a.mode === 'trial' && a.ready))
  return (
    <div className="wmPage" aria-busy={busy}>
      <section className="box wmBlock wmIntro">
        <div className="capFlex">
          <span className="wmIcon">
            <FlaskConical size={19} />
          </span>
          <h2>本机方法{items.length ? ' · ' + items.length : ''}</h2>
          <span className={'wmBadge ' + (on ? 'ready' : '')}>{on ? '实验已开启' : '默认关闭'}</span>
          <span className="spacer" />
          <button
            className="btn"
            disabled={busy}
            onClick={() =>
              run(
                { action: 'toggle', enabled: !on },
                on ? '已停止推荐和记录，保留已有方法' : '实验已开启，未导入任何历史记忆',
              )
            }
          >
            {on ? '关闭实验' : '开启手动模式'}
          </button>
          {on && (
            <>
              {refresh}
              {!form && state.reviews && (
                <button className="btn" disabled={busy} onClick={() => setForm('review')}>
                  请 Agent 复盘
                </button>
              )}
              {!form && (
                <button className="btn" disabled={busy} onClick={() => setForm('blank')}>
                  <Plus size={16} />
                  添加方法
                </button>
              )}
            </>
          )}
        </div>
        {automatic !== undefined && !state.learning?.enabled && (
          <div className="wmAutomatic">
            <div>
              <b>{automatic ? '正在随任务积累' : '验收后自动试用'}</b>
              <p>仅在原项目和原客户端试用，跨客户端共享须经你确认。</p>
              {automatic && <p>停止后，待验收的候选改为手动核对，已有方法继续可用。</p>}
            </div>
            <button
              className={automatic ? 'btn' : 'btn primary'}
              disabled={busy}
              onClick={() =>
                run(
                  { action: 'toggle', enabled: true, automatic: !automatic },
                  automatic ? '已切换为手动模式' : '已开启，适用于之后的新交付',
                )
              }
            >
              {automatic ? '停止随任务积累' : '开启随任务积累'}
            </button>
          </div>
        )}
        <details className="wmGuide">
          <summary>试用门槛、共享范围与数据保留</summary>
          {rules}
          <p>
            只支持通过 MCP 接入的中枢任务。打开实验后，必要时请重新连接客户端。Agent
            认领或读取任务接续包时会得到匹配方法，可以自行决定是否采用。
          </p>
          <p>
            Agent 有同口径实测时，随 report_progress 提交
            work_method。没有对照可提交带核验依据的候选，无需补造数据。Trellis
            不会自动计时或从旧聊天里提取做法。每项任务只计一次，每轮展示近 {p.days} 天最近 32 条。
          </p>
          <p>
            关闭后暂停工单、推荐和回报，保留记录，重开后未撤销的工单和仍有效的共享会恢复。可先撤销工单或暂停方法。已经送达
            Agent 的内容无法收回。
          </p>
        </details>
      </section>
      <CheckTools state={state} run={run} busy={busy} />
      {error && (
        <div className="capFlex wmError" role="alert">
          {error}
          {!on && refresh}
        </div>
      )}
      {on && form === 'review' && (
        <ReviewForm busy={busy} run={run} cancel={() => setForm(null)} automatic={!!automatic} />
      )}
      {on && following.length > 0 && (
        <details className="box wmBlock wmReview">
          <summary>{following.length} 条经验随原任务验收，无需单独处理</summary>
          {following.map((r) => (
            <ReviewRecord key={r.id} review={r} busy={busy} run={run} />
          ))}
        </details>
      )}
      {on && form && form !== 'review' && (
        <TrialForm seed={form === 'example'} busy={busy} run={run} cancel={() => setForm(null)} />
      )}
      {on &&
        pending.map((r) => (
          <article key={r.id + r.version} className="box wmBlock wmReview">
            <ReviewRecord review={r} busy={busy} run={run} />
            {r.response?.proposal && (
              <details>
                <summary>核对并试用 · {r.response.proposal.title}</summary>
                <TrialForm review={r} seed={false} busy={busy} run={run} />
              </details>
            )}
          </article>
        ))}
      {on && items.length > 0 && (
        <input
          type="search"
          aria-label="查找本机方法"
          placeholder="按项目、任务词、做法或适用条件查找方法"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
        />
      )}
      {on && !!items.length && !sorted.length && <p>没有匹配的方法，请换个关键词。</p>}
      {on &&
        sorted.map((card) => (
          <Method
            key={card.id + card.version}
            card={card}
            review={reviews.find((r) => r.method === card.id)}
            required={p.required}
            busy={busy}
            run={run}
          />
        ))}
      {!items.length && !pending.length && !form && (
        <section className="box wmBlock wmExample">
          <div className="capFlex">
            <span className="wmBadge">示例 · 不计入结果</span>
            <h3>{example.title}</h3>
            <span className="spacer" />
            {on && (
              <button className="btn" disabled={busy} onClick={() => setForm('example')}>
                用此示例试用
              </button>
            )}
          </div>
          <RecipeDetails recipe={example} />
          <p className="capFlex">
            <CheckCircle2 size={15} />
            共享后，其他 Agent 只能得到上面的方法和使用提示。
          </p>
        </section>
      )}
    </div>
  )
}
