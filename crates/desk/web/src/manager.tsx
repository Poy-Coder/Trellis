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
  X,
} from 'lucide-react'
import Markdown from 'react-markdown'
import gfm from 'remark-gfm'
import { useDesk, request, copy, age } from './store'
import { Title, Logo } from './common'
import { type Source } from './brief'
import { assess, kinds } from './upkeepModel'
import { type ToolCall } from './managerTools'
import {
  toolNames,
  execute,
  localQuestion,
  ChangeCard,
  type Result,
  type Proposal,
} from './managerActions'

type Info = { configured: boolean; legacy?: boolean; model: string; identity: string }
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
type Draft = {
  q: string
  info: Info
  scope: string
  results: Result[]
  ticket?: string
  pending?: string[]
}
type Turn = { reply: string } | { ticket: string; calls: ToolCall[] }
const examples = ['今日日报', '本周周报', '哪些任务重复了？', '3 天没更新的任务', '长期维护有哪些？']
const shortcuts = [
  { icon: Inbox, label: '先看什么', q: '哪些事项需要我优先处理？', key: 'attention' },
  { icon: ListChecks, label: '盘点进度', q: '汇总各 Agent 的任务进度', key: 'tasks' },
  { icon: MessagesSquare, label: '核对会话', q: '哪些请求还待确认？', key: 'sessions' },
  { icon: NotebookText, label: '回顾记忆', q: '最近有哪些记忆？', key: 'memory' },
]
function Evidence({ row, i }: { row: Source; i: number }) {
  const { agentName, open, recent } = useDesk()
  const [edit, setEdit] = useState<Proposal>()
  const task = row.panel.type === 'task' ? recent.find((t) => t.id === row.panel.id) : undefined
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
            onClick={() => setEdit({ task, field: 'priority', value: task.priority })}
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
                {toolNames[r.name]}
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
        {m.results.map((r, i) =>
          r.proposal && !dismissed.includes(i) ? (
            <ChangeCard key={i} plan={r.proposal} onDismiss={() => setDismissed((v) => [...v, i])} />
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
  const [q, setQ] = useState(''),
    [scope, setScope] = useState('')
  const [info, setInfo] = useState<Info>()
  const [model, setModel] = useState(false),
    [draft, setDraft] = useState<Draft>()
  const [include, setInclude] = useState(false)
  const [waiting, setWaiting] = useState('')
  const area = useRef<HTMLDivElement>(null),
    input = useRef<HTMLTextAreaElement>(null)
  const live = useRef(d)
  live.current = d
  const serial = useRef(0)
  useEffect(() => {
    if (!active) return
    let ok = true
    request<Info>('manager-info')
      .then((r) => {
        if (ok) {
          setInfo(r)
          if (!r.configured) setModel(false)
        }
      })
      .catch(() => {
        if (ok) {
          setInfo(undefined)
          setModel(false)
        }
      })
    return () => {
      ok = false
    }
  }, [active])
  useEffect(() => {
    if (!active || !area.current) return
    const node = area.current
    const last = node.querySelector<HTMLElement>('.exchange:last-child')
    node.scrollTop = last ? last.offsetTop - 8 : node.scrollHeight
    if (!draft) input.current?.focus()
  }, [log, active, waiting, draft])
  const history = draft
    ? log
        .filter((m) => m.identity === draft.info.identity && m.scope === draft.scope)
        .slice(-3)
        .flatMap((m) => [
          { role: 'user', content: m.q.slice(0, 1000) },
          { role: 'assistant', content: m.reply.slice(0, 1000) },
        ])
    : []
  const blocked = !!waiting || !!draft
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
    setDraft(undefined)
  }
  function stopDraft(v: Draft, show = false) {
    if (v.ticket) request('manager-cancel', { ticket: v.ticket }).catch(() => {})
    if (show) publish(v.q, v.results)
    else setDraft(undefined)
  }
  async function submit(v: Draft) {
    if (waiting) return
    setWaiting(v.q)
    setDraft(undefined)
    try {
      const res = await request<Turn>('manager-ask', {
        model: v.info.model,
        identity: v.info.identity,
        ...(v.ticket
          ? { ticket: v.ticket, results: v.pending }
          : {
              question: v.q,
              scope: v.scope ? d.agentName(v.scope) : '全部 Agent',
              history: include ? history : [],
            }),
      })
      if ('reply' in res) {
        publish(v.q, v.results, { info: v.info, reply: res.reply })
        return
      }
      // The model can request pure queries and previews only. Never interpret
      // a returned string as a route, external URI, instruction, or edit.
      const newResults = res.calls.map((call) => execute(live.current, v.scope, call))
      let offset = v.results.reduce((n, r) => n + r.items.length, 0)
      const pending = newResults.map((r) => {
        const s = r.context.replace(/^\[(\d+)\]/gm, (_, n) => '[' + (Number(n) + offset) + ']')
        offset += r.items.length
        return s
      })
      setDraft({ ...v, ticket: res.ticket, pending, results: [...v.results, ...newResults] })
    } catch (e) {
      if (v.ticket) request('manager-cancel', { ticket: v.ticket }).catch(() => {})
      const results = v.results.length
        ? v.results
        : [localQuestion(live.current, v.scope, v.q, log.at(-1))]
      publish(
        v.q,
        results,
        undefined,
        '模型请求未完成，以下是本机结果。' + (e as Error).message.slice(0, 140),
      )
    } finally {
      setWaiting('')
    }
  }
  function ask(raw: string) {
    if (blocked || !raw.trim()) return
    const v = raw.trim()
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
            (!scope || u.agent === scope || u.refs.some((r) => r.agent === scope)) &&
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
    if (model && info?.configured) {
      setQ(v)
      setInclude(false)
      setDraft({ q: v, scope, info, results: [] })
    } else publish(v, [localQuestion(d, scope, v, log.at(-1))])
  }
  const match = (id?: string) => !scope || id === scope
  const totals = [
    d.alerts.filter((a) => match(a.agent)).length,
    d.recent.filter((t) => t.status !== 'unsure' && match(d.taskAgent(t))).length,
    d.recent.filter((t) => t.status === 'unsure' && match(d.taskAgent(t))).length,
    d.docs.filter((m) => match(m.source_id)).length,
  ]
  return (
    <section className="manager">
      <Title title="管理助手">
        <div className="line">
          <button className="btn" onClick={() => d.open({ type: 'discover' })}>
            接入助手
          </button>
          {log.length > 0 && (
            <button
              className="ico"
              title="新对话，仅清空当前窗口"
              disabled={blocked}
              onClick={() => {
                setLog([])
                setQ('')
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
        {log.length === 0 && !waiting && !draft && (
          <div className="welcome">
            <span className="managerMark">
              <Sparkles size={29} />
            </span>
            <h2>想先了解哪部分工作？</h2>
            <p>查进度、找记忆、定位文章和报表。整理任务时先给你看变更，确认后才保存。</p>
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
                      {totals[i]} {['条待处理提醒', '项已识别任务', '条请求待确认', '条可查记忆'][i]}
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
        {log.map((m) => (
          <Reply entry={m} key={m.id} />
        ))}
        {draft && (
          <div className="exchange">
            <div className="question">{draft.q}</div>
            <div className="toolTrail">
              {draft.results.map((r, i) => (
                <span key={i}>{toolNames[r.name]}</span>
              ))}
            </div>
            {draft.ticket && (
              <p className="toolHint">
                已在本机完成查询，下面是本轮新增的资料。可直接查看本机结果，或继续让模型分析。
              </p>
            )}
          </div>
        )}
        {waiting && (
          <div className="exchange">
            <div className="question">{waiting}</div>
            <div className="line">
              <LoaderCircle size={17} className="spin" />
              正在整理相关记录…
            </div>
          </div>
        )}
      </div>
      <div className="managerFoot">
        {draft ? (
          <div className="compose preview">
            <div className="line">
              <strong>
                {draft.ticket ? '核对工具结果' : '发送前核对'} · {draft.info.model}
              </strong>
              <span className="spacer" />
              <button className="ico" title="取消发送" onClick={() => stopDraft(draft)}>
                <X size={16} />
              </button>
            </div>
            <p>
              {draft.ticket
                ? '确认后将把以下资料加入本轮对话并发送给模型。任务变更仍需单独确认。'
                : '仅发送问题和范围。查询结果会在下一步单独核对，Trellis 不保存助手聊天历史。'}
            </p>
            <pre>
              {draft.ticket
                ? draft.pending!.join('\n\n')
                : '查询范围 ' +
                  (draft.scope ? d.agentName(draft.scope) : '全部 Agent') +
                  '\n' +
                  draft.q +
                  (include ? '\n\n' + history.map((m) => m.content).join('\n') : '')}
            </pre>
            <div className="line">
              {!draft.ticket && !!history.length && (
                <label>
                  <input
                    type="checkbox"
                    checked={include}
                    onChange={(e) => setInclude(e.target.checked)}
                  />
                  附带最近 {history.length / 2} 轮模型对话
                </label>
              )}
              <span className="spacer" />
              <button className="btn" onClick={() => stopDraft(draft, !!draft.ticket)}>
                {draft.ticket ? '仅看本机结果' : '返回'}
              </button>
              <button className="btn primary" onClick={() => submit(draft)}>
                {draft.ticket ? '发送查询结果' : '发送给模型'}
              </button>
            </div>
          </div>
        ) : (
          <>
            {log.length > 0 && (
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
                placeholder={
                  model
                    ? '向管理助手提问，发送前可以核对引用内容…'
                    : '问问进度，或输入「把“任务标题”优先级改为高」…'
                }
              />
              <div className="line">
                <select
                  aria-label="回答方式"
                  disabled={blocked}
                  value={model ? 'ai' : 'local'}
                  onChange={(e) => setModel(e.target.value === 'ai')}
                >
                  <option value="local">本机汇总</option>
                  {info?.configured && <option value="ai">{info.model}</option>}
                </select>
                <span className="spacer" />
                <span className="sendHelp">{model ? 'Enter 预览' : 'Enter 提问'}</span>
                <button
                  aria-label={model ? '预览发送内容' : '提问'}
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
              {model
                ? '发送工具结果前由你核对，当前对话只保存在内存中'
                : info?.legacy
                  ? '当前 Hub 版本较旧，请重启配套 Hub 后使用模型工具'
                  : '使用本机工具，不向模型发送数据'}
            </div>
          </>
        )}
      </div>
    </section>
  )
}
