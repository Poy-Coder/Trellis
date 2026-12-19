import { useState } from 'react'
import { ArrowRight, Check, SlidersHorizontal } from 'lucide-react'
import { type Desk, type Task, prio, tasks, lanes, useDesk } from './store'
import type { Brief, Source } from './brief'
import { type ToolCall, type ToolName, runTool, taskOutline, projectOutline } from './managerTools'

export const toolNames: Record<ToolName, string> = {
  list_tasks: '查询任务',
  list_sessions: '查看会话',
  search_memory: '检索记忆',
  analyze_progress: '分析进度',
  build_report: '生成简报',
  locate_session: '定位会话',
  propose_task_change: '整理任务',
}
const fields = { status: '状态', priority: '优先级', labels: '分类标签' }
type Field = keyof typeof fields
export type Proposal = { task: Task; field: Field; value: string }
export type Result = Brief & { name: ToolName; proposal?: Proposal; outline?: string }
const literal = (s: string) => s.match(/[“「"《]([^”」"》]+)[”」"》]/)?.[1]
function option(s: string, choices: Record<string, string>) {
  return Object.keys(choices).find((k) => k === s || choices[k] === s)
}
function formatLabels(raw: string) {
  return [
    ...new Set(
      raw
        .split(/[、,，]/)
        .map((l) => l.trim())
        .filter(Boolean),
    ),
  ]
}
const titles = (s: string) => s.trim().toLocaleLowerCase()
function propose(d: Desk, scope: string, call: ToolCall): Result {
  const { name, args } = call
  const query = String(args.query || '').trim()
  if (!query || !Object.hasOwn(fields, String(args.field)) || typeof args.value !== 'string')
    throw Error('请写明任务标题、变更字段和新值。')
  const field = args.field as Field
  const value =
    field === 'labels' ? args.value : option(args.value, field === 'status' ? tasks : prio)
  if (value === undefined) throw Error('未识别该状态或优先级。')
  // Only resolve within the selected agent. Never use a model-supplied task id.
  const report = runTool(d, scope, { name: 'list_tasks', args: { query, agent: args.agent } })
  const agent = String(args.agent || '')
    .trim()
    .toLowerCase()
  const byId = d.agents.find((a) => a.id.toLowerCase() === agent && (!scope || a.id === scope))
  const matches = (scope || agent ? d.recent : d.overview).filter((t) => {
    const id = d.taskAgent(t)
    return (
      (!scope || id === scope) &&
      (!agent || (byId ? id === byId.id : !!id && titles(d.agentName(id)) === agent)) &&
      titles(t.title).includes(titles(query))
    )
  })
  const exact = matches.filter((t) => titles(t.title) === titles(query))
  const candidates = exact.length ? exact : matches
  if (candidates.length !== 1) {
    const note = candidates.length
      ? '有多项同名或相似任务，请在对应记录旁点「整理」。'
      : '未找到唯一匹配的任务标题，请提供准确标题。'
    return { ...report, name, summary: note, context: note + ' 没有生成修改。' }
  }
  const t = candidates[0]
  if (t.continuation && field !== 'status') {
    const note = '从接续记录识别的任务目前只支持标记进度。'
    return { ...report, name, summary: note, context: note }
  }
  const note = '已生成一项' + fields[field] + '修改预览，请核对后确认。尚未写入任何变更。'
  return { name, proposal: { task: t, field, value }, summary: note, items: [], context: note }
}

export function execute(
  d: Desk,
  scope: string,
  call: ToolCall,
  reference?: Source['panel'],
): Result {
  try {
    if (call.name === 'propose_task_change') return propose(d, scope, call)
    return { ...runTool(d, scope, call, reference), name: call.name }
  } catch (e) {
    const msg = '工具未完成。' + (e as Error).message
    return { summary: msg, context: msg, items: [], name: call.name }
  }
}
type Prior = { items: Source[]; scope: string; q: string }
export function localQuestion(d: Desk, scope: string, question: string, last?: Prior): Result {
  const q = question.trim(),
    quoted = literal(q)
  const prior = last?.scope === scope ? last : undefined
  const intent = q.replace(/[“「"《]([^”」"》]+)[”」"》]/g, '')
  const ordinal = intent.match(/第([一二三四五六七八九十]|\d+)(?:个|项|条|份)/)?.[1]
  const selected = ordinal
    ? prior?.items[(Number(ordinal) || '一二三四五六七八九十'.indexOf(ordinal) + 1) - 1]
    : undefined
  const agent = d.agents.find((a) =>
    [a.id, a.name].some((n) => n.length > 1 && intent.toLowerCase().includes(n.toLowerCase())),
  )
  const period = /今天|今日|日报/.test(intent)
    ? 'today'
    : /本周|这周|周报/.test(intent)
      ? 'week'
      : 'all'
  const keyword = quoted || selected?.title
  const tool = (name: ToolName, args: Record<string, unknown> = {}) =>
    execute(d, scope, { name, args: { agent: agent?.id, period, ...args } })
  if (ordinal && !selected) {
    const msg = '上一条回答中没有该编号的引用，请指定标题或重新查询。'
    return { name: 'list_tasks', items: [], summary: msg, context: msg }
  }
  if (
    /优先级|标为|标记|改成|改为|改到|移到|移至|设为|分类|标签/.test(q) &&
    /改|调|设|变更|移至|移到|标为|标记|归为|归到|清空|列为/.test(q)
  ) {
    const field: Field = /分类|标签/.test(q) ? 'labels' : /优先级/.test(q) ? 'priority' : 'status'
    const query =
      keyword ||
      d.recent
        .filter((t) => t.title.length > 1 && q.includes(t.title))
        .sort((a, b) => b.title.length - a.title.length)[0]?.title
    const end = q
      .split(/改为|改成|调为|调到|调整为|设为|标记为|移至|移到|标为|归为|归到|列为/)
      .at(-1)!
      .replace(/[。！!？?]$/, '')
      .trim()
    const value =
      field === 'labels'
        ? /清空/.test(q)
          ? ''
          : end === q
            ? undefined
            : end
        : field === 'priority'
          ? /紧急|最高/.test(end)
            ? 'urgent'
            : /高/.test(end)
              ? 'high'
              : /低/.test(end)
                ? 'low'
                : /中/.test(end)
                  ? 'medium'
                  : undefined
          : Object.entries(tasks).find(([, v]) => end.includes(v))?.[0]
    if (query && value !== undefined) return tool('propose_task_change', { query, field, value })
    const note = '可输入「把“任务标题”优先级改为高」，或在任务引用旁点「整理」。'
    return { name: 'propose_task_change', items: [], summary: note, context: note }
  }
  if (/怎么回|如何回|拟回复|起草回复|帮我回|回什么/.test(intent)) {
    const sessions = tool('list_sessions', { status: 'waiting', period: 'all', query: quoted })
    const rows = sessions.items.filter((r) => {
      const issue = d.plan.waiting.find(
        (g) => g.primary.panel.agent === r.agent && g.primary.panel.sid === r.panel.sid,
      )
      if (!issue) return false
      if (!selected) return true
      return selected.panel.type === 'task'
        ? selected.panel.id === issue.task?.id
        : selected.panel.type === 'session' &&
            r.panel.sid === selected.panel.sid &&
            r.agent === selected.panel.agent
    })
    const summary = rows.length
      ? '点「拟回复」核对已有决定，编辑后可复制到原会话。'
      : '当前范围找不到对应的待回复问题。'
    return { name: 'list_sessions', items: rows, context: summary, summary }
  }
  const project = [...d.projects.threads.values()]
    .filter(
      (t) =>
        !t.solo &&
        (t.tasks.some((v) => !scope || d.taskAgent(v) === scope) ||
          t.sessions.some((s) => !scope || s.agent === scope)) &&
        q.toLowerCase().includes(t.name.toLowerCase()),
    )
    .sort((a, b) => b.name.length - a.name.length)[0]
  const tracking =
    /(?:(?:需要?|要|等(?:待)?|待|由|让)(?:我|本人)|我(?:还)?(?:需要?|要|得|该))(?:亲自|先|来)?(?:确认|拍板|决定|验收|回复|授权|批准|选|审批|签字)/.test(
      intent,
    )
      ? 'decisions'
      : /需要我(?:来)?(?:介入|处理)|要我介入|哪些变化要看/.test(intent)
        ? 'intervene'
        : /约定|承诺|没落实|未落实|还没做|之前定了|说好|在盯|盯着|跟进哪些/.test(intent) &&
            !/记忆|如何回|为什么|之前的决定/.test(intent)
          ? 'promises'
          : /项目.*(?:跟进|进度|进展|概况|情况|会话|串|做到哪)|跨会话|不同会话|按项目|同一(?:个)?项目/.test(
                intent,
              ) ||
              (project && !selected && /进度|进展|做到哪|会话|继续做什么/.test(intent))
            ? 'projects'
            : ''
  if (tracking) {
    const query = keyword || project?.name
    const result = tool('analyze_progress', { focus: tracking, query, period })
    if (result.items.length && ['projects', 'promises'].includes(tracking) && period === 'all')
      result.outline = projectOutline(d, scope, agent?.id, query)
    return result
  }
  if (/并行|同时(做|启动|进行|推进)|分头|并发|分开做/.test(intent))
    return tool('analyze_progress', { focus: 'parallel', query: quoted, period: 'all' })
  const external = intent.match(/等待?(客户|供应商|同事|上游|甲方|乙方|财务|法务|合作方|第三方)/)
  if (external || /等待?(?:别人|外部|对方|反馈)/.test(intent))
    return tool('analyze_progress', { focus: 'feedback', query: quoted || external?.[1], period })
  if (/等谁|在等什么|需要等|还要等|哪些依赖|哪些前置|卡在哪|卡在什么|还缺什么|受制于/.test(intent))
    return tool('analyze_progress', { focus: 'waiting', query: quoted, period: 'all' })
  const next =
    /先做|先看|先处理|该做什么|做哪[个项]|优先处理|排个序|安排一下|从哪开始|下一件|接下来做|接着做什么|工作顺序/.test(
      intent,
    )
  const resume =
    /做到哪|到哪一步|上次.*(进度|进展|记录|专注|停在|到哪)|接着做|接着干|下一步|怎么继续|如何继续|怎么接|恢复上下文|接续简报|接续一下|之前的决定|为什么.*(排|先)|有(什么|哪些)变化/.test(
      intent,
    )
  if (next && !selected && !/为什么/.test(intent)) {
    return tool('analyze_progress', { focus: 'next', query: quoted, period: 'all' })
  }
  if (resume) {
    const named = d.recent
      .filter(
        (t) =>
          (!scope || d.taskAgent(t) === scope) && t.title.length > 1 && intent.includes(t.title),
      )
      .sort((a, b) => b.title.length - a.title.length)[0]
    const term =
      quoted ||
      named?.title ||
      intent
        .replace(agent?.name || '', '')
        .replace(agent?.id || '', '')
        .replace(
          /第([一二三四五六七八九十]|\d+)(?:个|项|条|份)|为什么.*$|帮我|请问|我想知道|告诉我|有(什么|哪些)变化|上次|最近|刚才|之前的决定|接续一下|做到哪[里儿]?|到哪一步|停在哪[里儿]?|到哪[里儿]?|怎么继续|如何继续|怎么接|接着做|接着干|下一步|该怎么做|做什么|是什么|恢复上下文|接续简报|进度|进展|记录|专注|任务|这[项个]|它|[的了啊呢吗我，。！？?\s]/g,
          '',
        )
        .trim()
    const ref =
      selected ||
      (!term && /它|这[项个]|刚才|为什么|^下一步/.test(intent) ? prior?.items[0] : undefined)
    return execute(
      d,
      scope,
      { name: 'analyze_progress', args: { focus: 'resume', agent: agent?.id, query: term } },
      ref?.panel,
    )
  }
  if (/定位|跳转|回到|打开|哪个会话|原会话/.test(q)) {
    if (selected?.session) {
      const msg = '点击右侧箭头，前往这条记录的原会话。'
      return { name: 'locate_session', items: [selected], summary: msg, context: msg }
    }
    const query =
      keyword ||
      q.replace(/帮我|定位|跳转到?|回到|打开|来源|原会话|的会话|会话|任务|[。？?]/g, '').trim()
    return tool('locate_session', { query })
  }
  if (/日报|周报|简报/.test(q) && !quoted)
    return tool('build_report', { period: period === 'week' ? 'week' : 'today' })
  if (/重复|同名/.test(q)) return tool('analyze_progress', { focus: 'duplicates', query: keyword })
  if (/没更新|无更新|未更新|停滞|没动|搁置/.test(q))
    return tool('analyze_progress', {
      focus: 'stale',
      days: Math.min(365, Number(q.match(/(\d+)\s*天/)?.[1]) || 3),
      query: keyword,
    })
  if (/记忆|笔记|偏好|决策/.test(q)) {
    const key =
      keyword ||
      q
        .replace(agent?.name || '', '')
        .replace(agent?.id || '', '')
        .replace(
          /帮我|查找|搜索|检索|查看|找出|关于|最近|哪些|有什么|相关|记忆库?|偏好|笔记|决策|记录|今天|今日|本周|这周|[里有的，。！？?\s]/g,
          '',
        )
    return tool('search_memory', { query: key, period: quoted ? 'all' : period })
  }
  if (/周期|定时|客户端任务/.test(intent))
    return tool('list_tasks', { kind: 'plans', query: keyword })
  if (/待确认|候选/.test(q)) return tool('list_tasks', { status: 'unsure', query: keyword })
  if (/暂存|已暂停|接着做|接续/.test(intent))
    return tool('list_tasks', { status: 'paused', query: keyword })
  if (/会话/.test(q) && !/任务/.test(q)) {
    const status = /活跃|正在|执行中|进行中/.test(q)
      ? 'active'
      : /失败/.test(q)
        ? 'failed'
        : /待回复|等待/.test(q)
          ? 'waiting'
          : /结束|已完成/.test(q)
            ? 'done'
            : 'all'
    return tool('list_sessions', { status, query: keyword })
  }
  if (/先看|优先处理|待处理|需要我|注意|跟进|提醒/.test(q))
    return tool('analyze_progress', { focus: 'attention', query: keyword })
  const status = /未完成|没完成|未做完|还没做|剩下/.test(q)
    ? 'open'
    : /待验收|待审核/.test(q)
      ? 'review'
      : /受阻|阻塞|卡住/.test(q)
        ? 'blocked'
        : /正在|进行中|在做|执行中/.test(q)
          ? 'doing'
          : /待办|未开始/.test(q)
            ? 'todo'
            : /做完|完成/.test(q)
              ? 'done'
              : ''
  if (
    !status &&
    !keyword &&
    period === 'all' &&
    /任务/.test(intent) &&
    /提取|导出|任务清单|(?:所有|全部|每个|各个|全量).{0,20}任务/i.test(intent)
  ) {
    const result = tool('list_tasks', { status: 'all' })
    if (result.items.length) result.outline = taskOutline(d, scope, agent?.id)
    return result
  }
  if (status || /列出任务|查看任务|查找任务|查询任务/.test(q))
    return tool('list_tasks', { status: status || 'all', query: keyword })
  if (/执行任务|帮我(发送|完成|取消|删除|分派|关闭|创建)|认领任务/.test(intent)) {
    const msg = '我可以帮你查进度、找记录、整理任务，无法执行或派发业务任务。'
    return { name: 'list_tasks', items: [], summary: msg, context: msg }
  }
  if (/失败|逾期|等我|回复|风险/.test(intent))
    return tool('analyze_progress', {
      focus: 'attention',
      query: intent.match(/失败|逾期|回复/)?.[0],
    })
  if (/进度|概况|概览|汇总|盘点|总结|情况/.test(intent) && !keyword) return tool('analyze_progress')
  const search =
    keyword ||
    q
      .replace(agent?.name || '', '')
      .replace(agent?.id || '', '')
      .replace(
        /帮我|查找|搜索|检索|查看|找出|关于|最近|哪些|有什么|相关|记录|任务|今天|今日|本周|这周|[，。！？?\s]/g,
        '',
      )
  if (!search) return tool('list_tasks')
  const sources = [
    tool('list_tasks', { query: search, limit: 4 }),
    tool('list_sessions', { query: search, limit: 4 }),
    tool('search_memory', { query: search, limit: 4 }),
  ]
  const items = sources.flatMap((s) => s.items)
  const summary = items.length
    ? sources.map((s) => s.summary).join('\n')
    : '没有匹配的记录。试试「哪些任务待验收」或用引号指定关键词。'
  return { name: 'list_tasks', summary, items, context: summary }
}

function progress(task: Task, status: string) {
  const p = task.progress
  return status === 'doing'
    ? Math.min(99, Math.max(10, p))
    : status === 'review'
      ? Math.min(100, Math.max(85, p))
      : status === 'done'
        ? 100
        : 0
}
export function ChangeCard({ plan, onDismiss }: { plan: Proposal; onDismiss: () => void }) {
  const { task: t } = plan
  const d = useDesk()
  const [field, setField] = useState(plan.field)
  const [value, setValue] = useState(plan.value)
  const [saved, setSaved] = useState(false)
  const labels = formatLabels(value)
  const allowed = field === 'status' ? tasks : prio
  const current =
    field === 'labels'
      ? t.labels.join('、') || '无'
      : field === 'priority'
        ? prio[t.priority]
        : lanes[t.status]
  const after = field === 'labels' ? labels.join('、') || '无' : allowed[value]
  const next = d.recent.find((a) => a.id === t.id)
  const stale =
    !next ||
    next.updated_at !== t.updated_at ||
    next.title !== t.title ||
    next.priority !== t.priority ||
    next.status !== t.status ||
    next.localState !== t.localState ||
    JSON.stringify(next.labels) !== JSON.stringify(t.labels)
  const caseError = field === 'labels' && (labels.length > 12 || labels.some((v) => v.length > 32))
  const changed =
    field === 'labels'
      ? JSON.stringify(t.labels) !== JSON.stringify(labels)
      : !!after && value !== t[field]
  async function apply() {
    if (!changed || caseError || stale || saved || d.busy) return
    const payload = {
      id: t.id,
      title: t.title,
      updated_at: t.updated_at,
      status: t.status,
      priority: t.priority,
      labels: t.labels,
      field,
      value: field === 'labels' ? labels : value,
      ...(t.found ? { source: t.found, flag: t.localState || '' } : {}),
    }
    const done =
      t.continuation && field === 'status'
        ? await d.save('classify', { id: t.id, state: value }, '任务已更新')
        : await d.save('manager-change', payload, '任务已更新')
    if (done) setSaved(true)
    else await d.sync()
  }
  return (
    <div className="changeCard">
      <div className="line">
        <SlidersHorizontal size={15} />
        <strong>{saved ? '修改已保存' : '核对任务变更'}</strong>
        <span className="spacer" />
        {d.agentName(d.taskAgent(t))} · {t.found ? '仅本地标记' : '中枢任务'}
      </div>
      <button className="changeTitle" onClick={() => d.open({ type: 'task', id: t.id })}>
        {t.title}
      </button>
      {!saved && (
        <div className="line">
          <select
            aria-label="变更字段"
            value={field}
            onChange={(e) => {
              const k = e.target.value as Field
              setField(k)
              setValue(k === 'labels' ? t.labels.join('，') : t[k])
            }}
          >
            {Object.entries(fields)
              .filter(([k]) => !t.continuation || k === 'status')
              .map(([k, v]) => (
                <option key={k} value={k}>
                  {v}
                </option>
              ))}
          </select>
          {field === 'labels' ? (
            <input
              aria-label="新标签"
              placeholder="用逗号分开，留空清除"
              value={value}
              onChange={(e) => setValue(e.target.value)}
            />
          ) : (
            <select aria-label="变更目标" value={value} onChange={(e) => setValue(e.target.value)}>
              {!Object.hasOwn(allowed, value) && <option value={value}>请选择</option>}
              {Object.entries(allowed).map(([k, v]) => (
                <option key={k} value={k}>
                  {v}
                </option>
              ))}
            </select>
          )}
        </div>
      )}
      <div className="delta">
        {fields[field]}　{current}
        <ArrowRight size={14} />
        <b>{after || '请选择'}</b>
        {!t.found && field === 'status' && changed && (
          <span>
            进度 {t.progress}% → {progress(t, value)}%
          </span>
        )}
      </div>
      {saved ? (
        <div className="line">
          <Check size={15} />
          已确认变更
        </div>
      ) : (
        <>
          <p>
            {stale
              ? '任务已更新，请重新查询后再操作。'
              : caseError
                ? '最多 12 个标签，每个最多 32 字。'
                : (field === 'labels' ? '将替换已有分类标签。' : '') +
                  (t.found
                    ? '仅保存在中枢，不写回客户端。' +
                      (field === 'status' ? '本地标记会覆盖来源进度和阻塞提示。' : '')
                    : '确认后会写入任务记录，不会向 Agent 派发指令。')}
          </p>
          <div className="line">
            <span className="spacer" />
            <button className="btn" disabled={d.busy} onClick={onDismiss}>
              取消
            </button>
            <button
              className="btn primary"
              disabled={d.busy || !changed || caseError || stale}
              onClick={apply}
            >
              确认修改
            </button>
          </div>
        </>
      )}
    </div>
  )
}
