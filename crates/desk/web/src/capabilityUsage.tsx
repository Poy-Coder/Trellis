import { useState } from 'react'
import { ArrowRight, ArrowUpRight, Info } from 'lucide-react'
import { type Desk, useDesk, time, sessionKey } from './store'
import { Empty, Section } from './common'
import { actions, kinds, type Usage } from './capabilityModel'

const rowKey = (v: Usage) => JSON.stringify([v.agent, v.session])
const label = (v: Usage) => [v.name, v.tool].filter(Boolean).join(' / ')
const total = (rows: Usage[], field: 'chars' | 'tokens') =>
  rows.length && rows.every((r) => r[field] != null)
    ? rows.reduce((n, r) => n + r[field]!, 0).toLocaleString()
    : '未知'
function source(d: Desk, v: Usage) {
  return d.sessions.find((s) => s.agent === v.agent && s.id === v.session)
}
export function EventList({ rows }: { rows: Usage[] }) {
  const d = useDesk(),
    [limit, setLimit] = useState(15)
  return (
    <div className="capEvents">
      {rows.slice(0, limit).map((v) => {
        const s = source(d, v),
          task = d.capabilities.eventTask(v),
          entry = d.capabilities.eventEntry.get(v.id)
        return (
          <div className="capEvent" key={v.id}>
            <div className="capFlex">
              <strong>{label(v)}</strong>
              <span>{actions[v.action]}</span>
              {v.code && (
                <span>
                  {(
                    {
                      network: '网络',
                      permission: '权限',
                      dependency: '依赖',
                      timeout: '超时',
                    } as Record<string, string>
                  )[v.code] || '其他'}
                </span>
              )}
              <span className="spacer" />
              <small>{time(v.at)}</small>
            </div>
            <div className="capFlex">
              <small>
                {v.report ? '本机上报' : '客户端记录'}
                {v.chars != null ? ' · ' + v.chars + ' 字符' : ''}
                {v.tokens != null ? ' · ' + v.tokens + ' tokens' : ''}
                {v.duration_ms != null ? ' · ' + v.duration_ms + ' ms' : ''}
              </small>
              {s && (
                <button
                  className="textBtn"
                  onClick={() => d.open({ type: 'session', agent: s.agent, sid: s.id })}
                >
                  会话
                  <ArrowUpRight size={13} />
                </button>
              )}
              {task && (
                <button className="textBtn" onClick={() => d.open({ type: 'task', id: task.id })}>
                  任务
                  <ArrowUpRight size={13} />
                </button>
              )}
              {entry ? (
                <button
                  className="textBtn"
                  onClick={() => d.open({ type: 'capability', id: entry })}
                >
                  查看能力
                  <ArrowUpRight size={13} />
                </button>
              ) : (
                <small>未唯一匹配当前来源</small>
              )}
            </div>
          </div>
        )
      })}
      {limit < rows.length && (
        <button className="more" onClick={() => setLimit(limit + 30)}>
          查看更多依据
        </button>
      )}
    </div>
  )
}
function Summary({ rows, heading }: { rows: Usage[]; heading: string }) {
  const shown = rows.filter((e) => e.action === 'visible'),
    read = rows.filter((e) => e.action === 'read')
  const calls = rows.filter((e) => ['invoke', 'ok', 'fail'].includes(e.action))
  return (
    <section className="box capMeasure">
      <strong>{heading}</strong>
      {[
        { name: '开场列出', items: shown },
        { name: '按需读取', items: read },
      ].map(({ name, items }) => (
        <div key={name}>
          <div className="capFlex">
            <span>{name}</span>
            <span className="spacer" />
            <b>{items.length ? items.length + ' 条' : '未知'}</b>
          </div>
          <small>
            {items.length
              ? total(items, 'chars') + ' 字符 · ' + total(items, 'tokens') + ' tokens'
              : '缺少直接记录'}
          </small>
        </div>
      ))}
      <div className="capFlex">
        调用记录
        <span className="spacer" />
        {calls.length
          ? calls.length + ' 次 · 失败 ' + calls.filter((v) => v.action === 'fail').length + ' 次'
          : '未知'}
      </div>
    </section>
  )
}

export function ContextImpact({ agent }: { agent: string }) {
  const d = useDesk()
  const [project, setProject] = useState(''),
    [a, setA] = useState(''),
    [b, setB] = useState('')
  const events = d.capabilities.events.filter((v) => !agent || agent === v.agent)
  const groups = new Map<string, Usage[]>(),
    projects = new Map<string, string>()
  for (const e of events) {
    const k = rowKey(e)
    const ps = d.projects.bySession.get(k) || []
    for (const p of ps) if (!p.solo) projects.set(p.id, p.name)
    if (project && !ps.some((p) => p.id === project)) continue
    const items = groups.get(k) || []
    items.push(e)
    groups.set(k, items)
  }
  const first = groups.has(a) ? a : groups.keys().next().value || ''
  const rows = groups.get(first) || []
  const selectedAgent = rows[0]?.agent
  const second = first !== b && groups.get(b)?.[0]?.agent === selectedAgent ? b : ''
  const other = groups.get(second) || []
  const sessions = new Map(d.sessions.map((s) => [sessionKey(s), s]))
  const select = (comparison = false) => (
    <select
      aria-label={comparison ? '对比会话' : '核对会话'}
      value={comparison ? second : first}
      onChange={(ev) => {
        if (comparison) setB(ev.target.value)
        else {
          setA(ev.target.value)
          setB('')
        }
      }}
    >
      {comparison && <option value="">选择同一 Agent 的会话对比</option>}
      {[...groups]
        .filter(([k, v]) => !comparison || (k !== first && v[0].agent === selectedAgent))
        .map(([k, v]) => (
          <option key={k} value={k}>
            {d.agentName(v[0].agent)} ·{' '}
            {sessions.get(k)?.title || '本机上报 ' + v[0].session.slice(-8)} · {time(v[0].at)}
          </option>
        ))}
    </select>
  )
  function changes(x: Usage[], y: Usage[]) {
    const prior = new Set(y.filter((v) => v.action === 'visible').map(label))
    return [...new Set(x.filter((v) => v.action === 'visible' && !prior.has(label(v))).map(label))]
  }
  const compare =
    other.some((v) => v.action === 'visible') && rows.some((v) => v.action === 'visible')
  return (
    <div className="capImpact">
      <div className="capFlex">
        <select
          aria-label="按项目核对"
          value={project}
          onChange={(ev) => {
            setProject(ev.target.value)
            setA('')
            setB('')
          }}
        >
          <option value="">全部项目</option>
          {[...projects].map(([k, n]) => (
            <option key={k} value={k}>
              {n}
            </option>
          ))}
        </select>
        {!!groups.size && (
          <>
            {select()}
            <ArrowRight size={15} />
            {select(true)}
          </>
        )}
      </div>
      <div className="capNote">
        <Info size={15} />
        只统计有直接记录的片段。字符数与客户端上报的 token 分开显示，不能据此推算整轮消耗。
      </div>
      {rows.length ? (
        <>
          <div className="capCompare">
            <Summary rows={rows} heading={sessions.get(first)?.title || '当前记录'} />
            {!!other.length && (
              <Summary rows={other} heading={sessions.get(second)?.title || '对比记录'} />
            )}
          </div>
          {!!other.length && (
            <section className="box">
              <Section title="开场清单差异" />
              {compare ? (
                <>
                  <p>第一份独有 · {changes(rows, other).join('、') || '未发现'}</p>
                  <p>第二份独有 · {changes(other, rows).join('、') || '未发现'}</p>
                </>
              ) : (
                <p>至少一份会话缺少开场清单，无法比较。</p>
              )}
              <p className="capFoot">
                比较时请核对客户端版本、模型和项目是否一致。样本中缺少记录不能证明已停用。
              </p>
            </section>
          )}
          <section className="box">
            <Section title="当前会话依据" count={rows.length} />
            <EventList key={first} rows={rows} />
          </section>
          {!!other.length && (
            <details className="box">
              <summary>对比会话依据 · {other.length}</summary>
              <EventList key={second} rows={other} />
            </details>
          )}
        </>
      ) : (
        <section className="box">
          <Empty title="暂无可核对的会话记录">本机有安装文件并不能说明该会话载入了它。</Empty>
        </section>
      )}
      <section className="box">
        <Section title="可能改变工作流程的设置" />
        <p className="capFoot">
          指令文件和 Hook 声明仅表示发现配置。没有执行记录时，生效情况未知。
        </p>
        {d.capabilities.inventory
          .filter(
            (e) =>
              (!agent || e.agent === agent) &&
              (!project || !e.scope || project === e.scope) &&
              ['rule', 'hook'].includes(e.kind) &&
              e.mode !== 'cache',
          )
          .map((e) => (
            <button
              className="capLink"
              key={e.id}
              onClick={() => d.open({ type: 'capability', id: e.id })}
            >
              {d.agentName(e.agent)} · {kinds[e.kind]} · {e.name}
              <span className="spacer" />
              {e.last ? actions[e.last.action] : '未核实执行'}
              <ArrowUpRight size={14} />
            </button>
          ))}
      </section>
    </div>
  )
}
