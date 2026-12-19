import { useEffect, useRef, useState } from 'react'
import { ArrowRight, CheckCircle2, FlaskConical, Plus, RefreshCw, ShieldCheck } from 'lucide-react'
import { request, time, useDesk } from './store'
import { clients, supportsMcp } from './clients'
import './workMethods.css'

type Recipe = {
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
type State = {
  enabled: boolean
  items: Card[]
  policy: { days: number; required: number; seconds: number; percent: number }
}
type Run = (args: Record<string, unknown>, success?: string) => Promise<boolean>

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
        任务标题含「{r.keyword}」或带同名标签 · 对比{metricName(r)}
      </dd>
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
  cancel,
  run,
  busy,
}: {
  seed: boolean
  cancel: () => void
  run: Run
  busy: boolean
}) {
  const d = useDesk()
  const agents = d.h.agents.filter((a) => clients.has(a.id) && supportsMcp(a.id) && a.id === a.kind)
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
            { action: 'create', project: read('project'), owner: read('owner'), recipe },
            '已保存，仅试用端可见',
          )
        )
          cancel()
      }}
    >
      <h3>添加试用方法</h3>
      <p>只写通用做法。请去掉姓名、客户资料、路径、链接和执行指令。保存后不会更改授权。</p>
      <div className="wmGrid">
        <label>
          中枢项目
          <select
            required
            name="project"
            defaultValue={d.h.projects.length === 1 ? d.h.projects[0].id : ''}
          >
            <option value="" disabled>
              请选择项目
            </option>
            {d.h.projects.map((p) => (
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
            defaultValue={agents.some((a) => a.id === d.scope) ? d.scope : ''}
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
              defaultValue={seed ? example[key] : ''}
              placeholder={example[key]}
            />
          </label>
        ))}
        <label>
          对比指标
          <select name="metric" defaultValue={example.metric}>
            <option value="rework">返工次数</option>
            <option value="seconds">耗时（秒）</option>
          </select>
        </label>
      </div>
      <div className="capFlex">
        <button className="btn primary" disabled={busy}>
          保存试用
        </button>
        <button type="button" className="btn" disabled={busy} onClick={cancel}>
          取消
        </button>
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
        const task = d.h.tasks.find((t) => t.id === s.task)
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
  required,
  run,
  busy,
}: {
  card: Card
  required: number
  run: Run
  busy: boolean
}) {
  const d = useDesk()
  const [confirm, setConfirm] = useState<'share' | 'remove' | 'retry' | null>(null)
  const confirmArea = useRef<HTMLDivElement>(null)
  useEffect(() => {
    if (confirm) confirmArea.current?.scrollIntoView({ block: 'nearest' })
  }, [confirm])
  const project = d.h.projects.find((p) => p.id === c.project)?.name || '原项目'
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
      {confirm ? (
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
              <p>移除这条方法及全部轮次的对照记录？原任务会保留，移除后无法撤销。</p>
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
          <button className="textBtn" disabled={busy} onClick={() => setConfirm('remove')}>
            移除
          </button>
        </div>
      )}
    </article>
  )
}

export function WorkMethods() {
  const d = useDesk()
  const [state, setState] = useState<State>()
  const [form, setForm] = useState<'blank' | 'example' | null>(null)
  const [busy, setBusy] = useState(true)
  const [error, setError] = useState('')
  useEffect(() => {
    let active = true
    request<State>('work-methods', { action: 'view' })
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
  const run: Run = async (args, success) => {
    if (busy) return false
    setBusy(true)
    setError('')
    try {
      const data = await request<State>('work-methods', args)
      setState(data)
      if (!data.enabled) setForm(null)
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
  const { policy: p, enabled: on, items } = state
  const compact = !!(on && (items.length || form))
  const rules = (
    <>
      <p>
        同一项目里，新 Agent 接到同类任务时，最多看到一条你确认过的方法。不会带上其他 Agent
        的聊天、记忆或对照记录。
      </p>
      <div className="wmSteps">
        <div>
          <b>1　先在一个客户端试用</b>
          <p>由你添加，或由 Agent 随任务交付提议。任务词须匹配标题或标签。</p>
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
  const sorted = [...items].sort(
    (a, b) => Number(b.mode === 'trial' && b.ready) - Number(a.mode === 'trial' && a.ready),
  )
  return (
    <div className="wmPage" aria-busy={busy}>
      <section className="box wmBlock wmIntro">
        <div className="capFlex">
          <span className="wmIcon">
            <FlaskConical size={19} />
          </span>
          <h2>{compact ? '本机方法 · ' + items.length : '把好方法留给下一次'}</h2>
          <span className={'wmBadge ' + (on ? 'ready' : '')}>{on ? '实验已开启' : '默认关闭'}</span>
          <span className="spacer" />
          <button
            className={on ? 'btn' : 'btn primary'}
            disabled={busy}
            onClick={() =>
              run(
                { action: 'toggle', enabled: !on },
                on ? '已停止推荐和记录，保留已有方法' : '实验已开启，未导入任何历史记忆',
              )
            }
          >
            {on ? '关闭实验' : '开启实验'}
          </button>
          {on && (
            <>
              {refresh}
              {!form && (
                <button className="btn primary" disabled={busy} onClick={() => setForm('blank')}>
                  <Plus size={16} />
                  添加方法
                </button>
              )}
            </>
          )}
        </div>
        {!compact && rules}
        <details className="wmGuide">
          <summary>
            {compact ? '查看试用门槛、共享范围和数据保留方式' : '怎么开始？哪些数据会保留？'}
          </summary>
          {compact && rules}
          <p>
            只支持通过 MCP 接入的中枢任务。打开实验后，必要时请重新连接客户端。Agent
            认领或读取任务接续包时会得到匹配方法，可以自行决定是否采用。
          </p>
          <p>
            Agent 有同口径实测时，随 report_progress 提交
            work_method。没有对照就跳过，无需追问。Trellis
            不会自动计时或从旧聊天里提取做法。每项任务只计一次，每轮展示近 {p.days} 天最近 32 条。
          </p>
          <p>
            关闭后停止推荐和回报，保留记录，重开后仍有效的共享会恢复。可先暂停或移除单条方法。已经送达
            Agent 的内容无法收回。
          </p>
        </details>
      </section>
      {error && (
        <div className="capFlex wmError" role="alert">
          {error}
          {!on && refresh}
        </div>
      )}
      {on && form && (
        <TrialForm seed={form === 'example'} busy={busy} run={run} cancel={() => setForm(null)} />
      )}
      {on &&
        sorted.map((card) => (
          <Method
            key={card.id + card.version}
            card={card}
            required={p.required}
            busy={busy}
            run={run}
          />
        ))}
      {!items.length && !form && (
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
