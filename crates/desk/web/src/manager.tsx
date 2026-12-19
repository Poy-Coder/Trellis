import { useEffect, useRef, useState } from 'react'
import {
  ArrowUp,
  ArrowUpRight,
  ChevronRight,
  MessagesSquare,
  ListChecks,
  Sparkles,
  NotebookText,
  Inbox,
  RotateCcw,
  ShieldCheck,
  LoaderCircle,
  ClipboardCopy,
} from 'lucide-react'
import Markdown from 'react-markdown'
import gfm from 'remark-gfm'
import { useDesk, request, copy, age } from './store'
import { Title, Logo } from './common'
import { scopedSignals } from './attention'
import { NextUp } from './focus'
import { type Source } from './brief'
import { assess, kinds, upkeepRefs } from './upkeepModel'
import { type ToolCall } from './managerTools'
import { capabilityQuestion } from './capabilityModel'
import {
  toolNames,
  execute,
  localQuestion,
  ChangeCard,
  type Result,
  type Proposal,
} from './managerActions'

import { useManagerModels } from './useManagerModels'
import type { ModelProfile as Info } from './modelSettings'
type Message = {
  id: number
  q: string
  reply: string
  items: Source[]
  by: string
  identity?: string
  scope: string
  note?: string
  results: Result[]
}
type Turn = { reply: string } | { ticket: string; calls: ToolCall[] }
const examples = [
  '哪些约定还没落实？',
  '哪些变化需要我介入？',
  '各项目进展如何？',
  '上次做到哪了？',
  '提取所有任务',
  '今日日报',
  '本周周报',
  '哪些能并行？',
  '3 天没更新的任务',
  '长期维护有哪些？',
  '哪些技能有同名版本？',
]
const shortcuts = [
  { icon: Inbox, label: '先看什么', q: '哪些事项需要我优先处理？', key: 'attention' },
  { icon: ListChecks, label: '盘点进度', q: '汇总各 Agent 的任务进度', key: 'tasks' },
  { icon: MessagesSquare, label: '核对会话', q: '哪些请求还待确认？', key: 'sessions' },
  { icon: NotebookText, label: '回顾记忆', q: '最近有哪些记忆？', key: 'memory' },
]
function Evidence({ row, i }: { row: Source; i: number }) {
  const { agentName, open, recent, plan } = useDesk()
  const [edit, setEdit] = useState<Proposal>()
  const task = row.panel.type === 'task' ? recent.find((t) => t.id === row.panel.id) : undefined
  const waiting = task
    ? plan.byTask.get(task.id)
    : row.panel.type === 'session' &&
      plan.waiting.find(
        (g) => g.primary.panel.agent === row.panel.agent && g.primary.panel.sid === row.panel.sid,
      )
  return (
    <div className="evidenceGroup">
      <div className="evidence">
        <button className="evidenceMain" onClick={() => open(row.panel)} title={row.title}>
          <span className="num">{i + 1}</span>
          <Logo id={row.agent} size={23} />
          <div className="grow">
            <strong className="ellipsis">{row.title}</strong>
            <div className="sub ellipsis">
              {agentName(row.agent)} · {row.label} · {age(row.at)}
            </div>
            {row.detail && <div className="ellipsis snippet">{row.detail}</div>}
          </div>
          <ChevronRight size={15} />
        </button>
        {waiting && !waiting.later && waiting.primary.kind === '待回复' && (
          <button
            className="textBtn adjust"
            onClick={() => open({ ...waiting.primary.panel, type: 'reply' })}
          >
            拟回复
          </button>
        )}
        {task && (
          <button
            className="textBtn adjust"
            onClick={() => open({ type: 'checkpoint', id: task.id })}
          >
            简报
          </button>
        )}
        {(task || row.panel.type === 'job') && (
          <button
            className="textBtn adjust"
            title="生成交接工单"
            onClick={() =>
              open({ type: 'handoff', id: row.panel.id, agent: task ? undefined : row.agent })
            }
          >
            工单
          </button>
        )}
        {task && (
          <button
            className="textBtn adjust"
            onClick={() =>
              setEdit(
                task.continuation
                  ? { task, field: 'status', value: task.status }
                  : { task, field: 'priority', value: task.priority },
              )
            }
          >
            整理
          </button>
        )}
        {row.session && (
          <button className="ico" title="打开原会话" onClick={() => open(row.session!)}>
            <ArrowUpRight size={16} />
          </button>
        )}
      </div>
      {edit && <ChangeCard plan={edit} onDismiss={() => setEdit(undefined)} />}
    </div>
  )
}
function Reply({ entry: m }: { entry: Message }) {
  const { toast, agentName } = useDesk()
  const [more, setMore] = useState(false)
  const [dismissed, setDismissed] = useState<number[]>([])
  return (
    <article className="exchange">
      <div className="question">{m.q}</div>
      <div className="managerReply">
        <div className="replyHeader">
          <Sparkles size={16} />
          <strong>{m.by}</strong>
          {m.scope && <small>{agentName(m.scope)}</small>}
          {m.identity && !m.results.length && <small>本轮未查询工作台</small>}
          <button className="ico" onClick={() => copy(m.reply, toast)} title="复制回答">
            <ClipboardCopy size={15} />
          </button>
        </div>
        {m.results.length > 0 && (
          <div className="toolTrail">
            {m.results.map((r, i) => (
              <span key={i}>
                {r.items.some(i => i.panel.type === 'capability') ? '技能与插件' : toolNames[r.name]}
                {r.items.length ? ' · ' + r.items.length : ''}
              </span>
            ))}
          </div>
        )}
        {m.note && <p className="managerNotice">{m.note}</p>}
        {m.identity ? (
          <div className="prose">
            <Markdown
              remarkPlugins={[gfm]}
              skipHtml
              disallowedElements={['a', 'img', 'input']}
              unwrapDisallowed
            >
              {m.reply}
            </Markdown>
          </div>
        ) : (
          <div className="localReply">{m.reply}</div>
        )}
        {!m.identity &&
          m.results.map(
            (r, i) =>
              r.outline && (
                <details className="taskOutline" key={i}>
                  <summary>查看完整清单 · 按{r.name==='analyze_progress'?'项目':' Agent '}分组</summary>
                  <button className="textBtn" onClick={() => copy(r.outline!, toast)}>
                    <ClipboardCopy size={14} />
                    复制完整清单
                  </button>
                  <pre>{r.outline}</pre>
                </details>
              ),
          )}
        {m.results.map((r, i) =>
          r.proposal && !dismissed.includes(i) ? (
            <ChangeCard
              key={i}
              plan={r.proposal}
              onDismiss={() => setDismissed((v) => [...v, i])}
            />
          ) : null,
        )}
        {!!m.items.length && (
          <div className="evidenceList">
            {m.items.slice(0, more ? m.items.length : 4).map((r, i) => (
              <Evidence key={i} row={r} i={i} />
            ))}
            {m.items.length > 4 && (
              <button className="textBtn" onClick={() => setMore(!more)}>
                {more ? '收起' : '查看全部 ' + m.items.length + ' 条引用'}
              </button>
            )}
          </div>
        )}
      </div>
    </article>
  )
}
export function Manager() {
  const d = useDesk()
  const active = d.page === 'assistant'
  const [log, setLog] = useState<Message[]>([])
  const [scope, setScope] = useState('')
  const [drafts, setDrafts] = useState(() => new Map<string, string>())
  const q = drafts.get(scope) || ''
  const setQ = (value: string) => setDrafts((old) => new Map(old).set(scope, value))
  const visibleLog = log.filter((m) => m.scope === scope)
  const [include, setInclude] = useState(false)
  const [waiting, setWaiting] = useState('')
  const run = useRef(0)
  const blocked = !!waiting
  const models = useManagerModels(active, blocked)
  const { info } = models
  const area = useRef<HTMLDivElement>(null),
    input = useRef<HTMLTextAreaElement>(null)
  const live = useRef(d)
  live.current = d
  const serial = useRef(0)
  useEffect(() => {
    setInclude(false)
  }, [scope, info?.identity])
  useEffect(() => {
    if (!active || !area.current) return
    const node = area.current
    const last = node.querySelector<HTMLElement>('.exchange:last-child')
    node.scrollTop = last ? last.offsetTop - 8 : 0
    if (!blocked) input.current?.focus()
  }, [log, active, waiting, scope])
  const history = info
    ? log
        .filter((m) => m.identity === info.identity && m.scope === scope)
        .slice(-3)
        .flatMap((m) => [
          { role: 'user', content: m.q.slice(0, 1000) },
          { role: 'assistant', content: m.reply.slice(0, 1000) },
        ])
    : []
  function publish(
    question: string,
    results: Result[],
    remote?: { info: Info; reply: string },
    note?: string,
  ) {
    const next: Message = {
      id: ++serial.current,
      q: question,
      by: remote?.info.model || '本机汇总',
      identity: remote?.info.identity,
      scope,
      reply: remote?.reply || results.map((r) => r.summary).join('\n\n'),
      items: results.flatMap((r) => r.items),
      note,
      results,
    }
    setLog((v) => [...v.slice(-29), next])
    setQ('')
  }
  async function submit(question: string, profile: Info) {
    const serial = ++run.current
    setWaiting(question)
    setQ(question)
    let ticket: string | undefined
    let pending: string[] = []
    const results: Result[] = []
    const cancel = (id: string) => request('manager-cancel', { ticket: id }).catch(() => {})
    try {
      // A user enables this destination once. A turn can only query the
      // selected scope or create a preview. Mutations require a separate click.
      for (let round = 0; round <= 3; round++) {
        const res: Turn = await request<Turn>('manager-ask', {
          model: profile.model,
          profile_id: profile.id,
          identity: profile.identity,
          ...(ticket
            ? { ticket, results: pending }
            : {
                question,
                scope: scope ? d.agentName(scope) : '全部 Agent',
                history: include ? history : [],
              }),
        })
        if (run.current !== serial) {
          if ('ticket' in res) void cancel(res.ticket)
          return
        }
        if ('reply' in res) {
          publish(question, results, { info: profile, reply: res.reply })
          return
        }
        ticket = res.ticket
        const next = res.calls.map((call) => execute(live.current, scope, call))
        let offset = results.reduce((n, r) => n + r.items.length, 0)
        pending = next.map((r) => {
          const text = r.context.replace(/^\[(\d+)\]/gm, (_, n) => '[' + (Number(n) + offset) + ']')
          offset += r.items.length
          return text
        })
        results.push(...next)
      }
      throw Error('已达到工具查询次数上限')
    } catch (e) {
      if (ticket) void cancel(ticket)
      if (run.current !== serial) return
      const message = (e as Error).message.slice(0, 140)
      if (/模型设置已变更|确认启用此模型|完善服务地址/.test(message)) models.deactivate()
      publish(
        question,
        results.length
          ? results
          : [localQuestion(live.current, scope, question, visibleLog.at(-1))],
        undefined,
        '模型请求未完成，以下是本机结果。' + message,
      )
    } finally {
      if (run.current === serial) setWaiting('')
    }
  }
  function ask(raw: string) {
    if (blocked || !raw.trim()) return
    const v = raw.trim()
    const local = capabilityQuestion(d, scope, v)
    if (local) {
      publish(v, [{ ...local, name:'list_tasks' }])
      return
    }
    if (
      /长期维护|在维护|负责维护|维护项|服务器.{0,8}(?:状态|复核|维护)|个人主页.{0,6}(?:维护|状态)|维护.{0,6}(?:项目|复核|什么|哪些)/.test(
        v,
      )
    ) {
      const owner = d.upkeep.find((u) => u.owner && v.includes(u.owner))?.owner
      const keyword =
        v.match(/[「“"]([^」”"]+)[」”"]/)?.[1] || v.match(/个人主页|服务器|网关|进程|网站/)?.[0]
      const list = d.upkeep
        .filter(
          (u) =>
            u.state === 'active' &&
            (!scope || u.agent === scope || upkeepRefs(u).some((r) => r.agent === scope)) &&
            (!owner || u.owner === owner) &&
            (!keyword || [u.title, u.owner, kinds[u.kind]].some((t) => t.includes(keyword))),
        )
        .map((u) => ({ u, info: assess(d, u) }))
        .sort(
          (a, b) =>
            Number(b.info.flag) - Number(a.info.flag) ||
            Number(!!a.u.suggested) - Number(!!b.u.suggested),
        )
      const found = list.filter((r) => r.u.suggested).length,
        flags = list.filter((r) => r.info.flag).length
      const summary =
        (owner ? owner + '的' : '') +
        '长期维护中，已纳入 ' +
        (list.length - found) +
        ' 项，另有 ' +
        found +
        ' 项建议。' +
        (flags ? '其中 ' + flags + ' 项需要关注。' : '') +
        '以下按本机记录汇总，未检查实时运行状态。'
      const items: Source[] = list.slice(0, 25).map(({ u, info }) => ({
        title: u.title,
        agent: u.agent,
        panel: { type: 'upkeep', id: u.id },
        label: (u.suggested ? '建议 · ' : '') + kinds[u.kind],
        detail: [u.owner, info.issue?.caption || info.status, info.due && '复核 ' + info.due]
          .filter(Boolean)
          .join(' · '),
        at: info.latest?.at || u.updated,
      }))
      publish(v, [{ name: 'list_tasks', context: '', summary, items }])
      return
    }
    // Setup and artifact lookup stay local until an explicit preview is approved.
    if (/接入|识别.*agent|配置.*agent|agent.*配置/i.test(v)) {
      const path = v.match(/[a-zA-Z]:[\\/][^\n"」”]+/)?.[0]?.trim()
      const name =
        v.match(/[「“"]([^」”"]+)[」”"]/)?.[1] ||
        v
          .replace(path || '', '')
          .replace(/帮我|请|配置|接入|识别|一个|新的?|桌面|本机|查找|\bagent\b|[，：。？?]/gi, '')
          .trim()
      d.open({ type: 'discover', agent: name?.includes(':') ? '' : name, sid: path })
      setQ('')
      return
    }
    if (
      /清理|产物|文件在哪|保存在哪|放在哪|找回文件|输出文件|(?:文章|报表|文稿|初稿|[年月周]报|材料|稿件|文档|文件|[Pp][Pp][Tt]).{0,6}(?:在哪|位置|放哪|存哪|找不到)/.test(
        v,
      )
    ) {
      const query =
        v.match(/[「“"]([^」”"]+)[」”"]/)?.[1] ||
        v.match(/(月报|周报|年报|报表|文章|初稿|PPT)(?=.{0,6}(?:在哪|位置|放哪|存哪|找不到))/i)?.[1]
      d.go('artifacts', scope, { query, source: v.includes('记忆') ? 'memory' : '' })
      setQ('')
      return
    }
    if (info) void submit(v, info)
    else publish(v, [localQuestion(d, scope, v, visibleLog.at(-1))])
  }
  const match = (id?: string) => !scope || id === scope
  const totals = [
    scopedSignals(d.plan.waiting, scope).length,
    d.recent.filter((t) => t.status !== 'unsure' && match(d.taskAgent(t))).length,
    (scope ? d.recent : d.overview).filter((t) => t.status === 'unsure' && match(d.taskAgent(t)))
      .length,
    d.docs.filter((m) => match(m.source_id)).length,
  ]
  return (
    <section className="manager">
      <Title title="管理助手">
        <div className="line">
          {models.buttons}
          <button className="btn" onClick={() => d.open({ type: 'discover' })}>
            接入助手
          </button>
          {log.length > 0 && (
            <button
              className="ico"
              title="新对话，仅清空当前窗口"
              disabled={blocked}
              onClick={() => {
                setInclude(false)
                setLog([])
                setDrafts(new Map())
              }}
            >
              <RotateCcw size={16} />
            </button>
          )}
          <select
            aria-label="助手范围"
            disabled={blocked}
            value={scope}
            onChange={(e) => setScope(e.target.value)}
          >
            <option value="">全部 Agent</option>
            {d.agents.map((a) => (
              <option key={a.id} value={a.id}>
                {a.name}
              </option>
            ))}
          </select>
        </div>
      </Title>
      <div className="managerStream" ref={area}>
        {active && visibleLog.length === 0 && !waiting && (
          <div className="welcome">
            <NextUp scope={scope} assistant />
            <div className="quickGrid">
              {shortcuts.map(({ icon: Icon, label, q, key }, i) => (
                <button
                  key={key}
                  className={'box quick ' + key}
                  disabled={blocked}
                  onClick={() => ask(q)}
                >
                  <span>
                    <Icon size={19} />
                  </span>
                  <div className="grow">
                    <strong>{label}</strong>
                    <div className="sub">
                      {totals[i]}{' '}
                      {['条待处理提醒', '项已识别任务', '条请求待确认', '条可查记忆'][i]}
                    </div>
                  </div>
                  <ArrowUpRight size={16} />
                </button>
              ))}
            </div>
            <div className="quickLinks examples">
              {examples.map((v) => (
                <button key={v} disabled={blocked} onClick={() => ask(v)}>
                  {v}
                </button>
              ))}
            </div>
          </div>
        )}
        {visibleLog.map((m) => (
          <Reply entry={m} key={m.id} />
        ))}
        {waiting && (
          <div className="exchange">
            <div className="question">{waiting}</div>
            <div className="line">
              <LoaderCircle size={17} className="spin" />
              正在整理相关记录…
              <button
                className="textBtn"
                onClick={() => {
                  ++run.current
                  setWaiting('')
                }}
              >
                停止后续查询
              </button>
            </div>
          </div>
        )}
      </div>
      <div className="managerFoot">
        {visibleLog.length > 0 && (
          <div className="quickLinks">
            {shortcuts.map((v) => (
              <button disabled={blocked} key={v.key} onClick={() => ask(v.q)}>
                {v.label}
              </button>
            ))}
          </div>
        )}
        <div className="compose">
          <textarea
            disabled={blocked}
            rows={2}
            maxLength={3000}
            ref={input}
            aria-label="询问管理助手"
            value={q}
            onChange={(e) => setQ(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing) {
                e.preventDefault()
                ask(q)
              }
            }}
            placeholder={info ? '向管理助手提问…' : '试试「现在先做什么」或「上次做到哪了」…'}
          />
          <div className="line">
            {models.selector}
            {info && history.length > 0 && (
              <label className="modelHistory" title="仅附带同一模型和范围最近最多 3 轮问答">
                <input
                  type="checkbox"
                  disabled={blocked}
                  aria-label="附带最近对话"
                  checked={include}
                  onChange={(e) => setInclude(e.target.checked)}
                />
                附带最近 {history.length / 2} 轮
              </label>
            )}
            <span className="spacer" />
            <span className="sendHelp">Enter 提问</span>
            <button
              aria-label="提问"
              className="sendAsk"
              disabled={blocked || !q.trim()}
              onClick={() => ask(q)}
            >
              <ArrowUp size={19} />
            </button>
          </div>
        </div>
        <div className="privacy">
          <ShieldCheck size={13} />
          {info
            ? '问题与查询结果会自动发给 ' + info.model + ' · 修改任务需确认'
            : models.error
              ? '模型配置暂不可用 · ' + models.error
              : models.legacy
                ? '请更新配套 Hub 后使用外部模型'
                : '使用本机工具，不向模型发送数据'}
        </div>
      </div>
      {models.modal}
    </section>
  )
}
