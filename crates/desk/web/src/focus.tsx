import { WorkAction } from './workOrders'
import { useMemo, useState } from 'react'
import {
  ArrowRight,
  ArrowUpRight,
  AlarmClock,
  BookOpen,
  ChevronRight,
  Clock3,
  Focus,
  History,
  RotateCcw,
  Sparkles,
  X,
  FileSearch,
  Clipboard,
  Bookmark,
  BellOff,
} from 'lucide-react'
import { age, time, useDesk, lanes, type Task, type Panel, type Desk } from './store'
import { AlertRow, Empty, Logo } from './common'
import { choices, describe, instruction, scopedSignals, type Signal, type Timer } from './attention'
import { checkpoint, questionClue, safe } from './recall'
import { localDay, memoryRef } from './upkeepModel'

import { Acknowledge, TaskProject } from './projects'
import { TaskCapabilities } from './capabilities'

const clock = (ms: number) =>
  new Date(ms).toLocaleTimeString('zh-CN', { hour: '2-digit', minute: '2-digit', hour12: false })
const show = (d: Desk, t: Task) => d.open({ type: 'checkpoint', id: t.id })
const stop = (d: Desk, r: Timer) =>
  d.save('attention', { action: 'stop', ...r }, '已结束专注，返回入口保留在「继续工作」')
const start = (d: Desk, t: Task, minutes: number) =>
  d.save(
    'attention',
    { action: 'start', id: t.id, signature: d.plan.signature(t), minutes },
    '专注 ' + minutes + ' 分钟 · Trellis 已暂停桌面提醒',
  )
const tooltip = '暂停 Trellis 的桌面提醒，保留待处理列表。切换时会记住上一项。'

export function FocusBar() {
  const d = useDesk()
  const current = d.plan.current
  if (!current?.task) return null
  return (
    <div className="focusBar">
      <button
        title={'回到「' + current.task.title + '」 · 已暂停桌面提醒'}
        onClick={() => show(d, current.task!)}
      >
        <BellOff size={15} /> 专注至 {clock(current.timer.until)}
      </button>
      <button title="结束专注" disabled={d.busy} onClick={() => stop(d, current.timer)}>
        <X size={15} />
      </button>
    </div>
  )
}

export function Later({ group }: { group: Signal }) {
  const d = useDesk()
  const { later, id, signature } = group
  if (later)
    return (
      <button
        className="textBtn restoreLater"
        disabled={d.busy}
        onClick={() => d.save('attention', { action: 'restore', ...later }, '已恢复提醒')}
      >
        <RotateCcw size={14} />
        恢复提醒
      </button>
    )
  function defer(v: string) {
    if (!v) return
    const date = new Date()
    if (v === 'tomorrow') {
      date.setDate(date.getDate() + 1)
      date.setHours(9, 0, 0, 0)
    } else date.setTime(+date + Number(v) * 60000)
    void d.save(
      'attention',
      { action: 'later', id, signature, until: +date },
      '已移到「待处理 → 稍后」 · ' +
        (v === 'tomorrow' ? '明天 ' : '') +
        clock(+date) +
        ' 提醒，有新变化会提前恢复',
    )
  }
  return (
    <label className="laterSelect" title="推迟这组提醒，出现新问题会提前恢复">
      <AlarmClock size={15} />
      <select
        value=""
        disabled={d.busy}
        aria-label={'稍后提醒 · ' + group.primary.what}
        onChange={(e) => defer(e.target.value)}
      >
        <option value="" disabled>
          稍后
        </option>
        <option value="30">30 分钟后</option>
        <option value="60">1 小时后</option>
        <option value="tomorrow">明天 09:00</option>
      </select>
    </label>
  )
}

export function SignalRow({ group, tab }: { group: Signal; tab: string }) {
  const d = useDesk()
  const main =
    group.alerts.find((a) => a.panel.type === tab) ||
    (tab === 'task' && group.alerts.find((a) => a.panel.type === 'pause')) ||
    group.primary
  const rest = group.alerts.filter((a) => a !== main)
  const task = group.task
  return (
    <div className="signalRow">
      <div className="signalBody">
        <AlertRow a={main} />
        {(rest.length > 0 || group.later || task || main.kind === '待回复') && (
          <div className="signalLinks">
            {group.primary.kind === '待回复' && !group.later && (
              <button onClick={() => d.open({ ...group.primary.panel, type: 'reply' })}>
                拟回复
              </button>
            )}
            {group.later && (
              <span>
                <Clock3 size={13} />
                {localDay(new Date(group.later.until)) === d.plan.today ? '今天' : '明天'}{' '}
                {clock(group.later.until)} 提醒
              </span>
            )}
            {task && <button onClick={() => show(d, task)}>接续简报</button>}
            {!group.later && <Acknowledge id={main.followUp} reason={main.reasonKey} />}
            {rest.map((a) => (
              <button key={a.key} onClick={() => d.open(a.panel)} title={a.why}>
                {a.incident && '同一次执行 · ' + d.agentName(a.agent) + ' · '}
                {a.kind}
                {a.what !== main.what && ' · ' + a.what}
              </button>
            ))}
          </div>
        )}
      </div>
      <Later group={group} />
    </div>
  )
}

export function useNextChoice(scope = '') {
  const d = useDesk()
  const [selected, setSelected] = useState('')
  const list = useMemo(() => choices(d.plan, d.taskAgent, scope), [d.plan, d.taskAgent, scope])
  const key = (item: (typeof list)[number]) => item.signal?.id || item.task!.id
  const index = list[0]?.focus
    ? 0
    : Math.max(
        0,
        list.findIndex((c) => key(c) === selected),
      )
  const choice = list[index]
  const next = list[(index + 1) % list.length]
  return { choice, index, count: list.length, scope, cycle: () => setSelected(key(next)) }
}

export function NextUp({ scope = '', assistant = false }: { scope?: string; assistant?: boolean }) {
  const selection = useNextChoice(scope)
  return <NextCard selection={selection} assistant={assistant} />
}

export function NextCard({
  selection,
  assistant = false,
}: {
  selection: ReturnType<typeof useNextChoice>
  assistant?: boolean
}) {
  const d = useDesk()
  const { choice, index, scope, count, cycle } = selection
  const brief = useMemo(
    () =>
      choice?.task &&
      (assistant ||
        choice.focus ||
        choice.task.localState ||
        choice.signal?.primary.kind === '待回复')
        ? checkpoint(d, choice.task, scope)
        : undefined,
    [d, choice, scope, assistant],
  )
  const later = scopedSignals(d.plan.later, scope).length
  if (!choice)
    return (
      <section className="nextUp box clearNext">
        <Sparkles size={19} />
        <div className="grow">
          <strong>{later ? '其余提醒已推迟' : '暂时没有明确需要你处理的事'}</strong>
        </div>
        <button className="textBtn" onClick={() => d.go(later ? 'attention' : 'resume', scope)}>
          {later ? '查看提醒' : '继续工作'}
          <ArrowRight size={14} />
        </button>
      </section>
    )
  const { task: t, signal: g, focus } = choice
  const a = g?.primary
  const agent = t ? d.taskAgent(t) : a?.agent
  const { title, step, reason } = describe(d.plan, choice, scope)
  const clue = a?.kind === '待回复' ? questionClue(brief?.memory || [], a.why) : brief?.memory[0]
  const panel: Panel = t ? { type: 'checkpoint', id: t.id } : a!.panel
  const direct = a?.panel.type === 'session' && !focus
  const main: Panel = direct
    ? a.kind === '待回复'
      ? { ...a.panel, type: 'reply' }
      : a.panel
    : panel
  const label = direct
    ? a.kind === '待回复'
      ? '拟回复'
      : '查看会话'
    : t
      ? '接续简报'
      : a?.panel.type === 'inbox'
        ? '核对建议'
        : a?.panel.type === 'pause'
          ? '查看暂存'
          : '查看详情'
  return (
    <section className={'nextUp box' + (focus ? ' isFocused' : '')}>
      <div className="nextBody">
        <div className="nextLine">
          <span className="nextTag">
            {focus ? <Focus size={15} /> : <Sparkles size={15} />}
            {focus ? '当前专注' : index ? '其他安排' : '建议先看'}
          </span>
          <span className="nextWhy ellipsis" title={reason}>
            {focus ? '至 ' + clock(focus.timer.until) : reason}
          </span>
          <span className="spacer" />
          {agent && (
            <span className="nextAgent ellipsis">
              <Logo id={agent} size={17} />
              {d.agentName(agent)}
            </span>
          )}
        </div>
        <button className="nextTitle" title={title} onClick={() => d.open(panel)}>
          {title}
        </button>
        <div className="nextText" title={step}>
          {step}
        </div>
        {clue && (
          <button
            className="nextClue"
            title={'核对原文 · ' + clue.doc.title}
            onClick={() => d.open({ type: 'memory', id: clue.doc.id, ref: memoryRef(clue.doc) })}
          >
            <BookOpen size={14} />
            <span>{clue.reason}</span>
            <span className="ellipsis">{clue.snippet}</span>
            <ChevronRight size={14} />
          </button>
        )}
      </div>
      <div className="nextActions">
        <button className="btn primary" onClick={() => d.open(main)}>
          {label}
          <ArrowRight size={15} />
        </button>
        {focus ? (
          <button className="textBtn" disabled={d.busy} onClick={() => stop(d, focus.timer)}>
            结束专注
          </button>
        ) : (
          <>
            {t?.localState && !a && !t.next_action && brief?.s && (
              <button
                className="textBtn"
                onClick={() => d.open({ type: 'locate', agent: brief.s!.agent, sid: brief.s!.id })}
              >
                原会话 <ArrowUpRight size={14} />
              </button>
            )}
            {t && !t.pause && t.status !== 'unsure' && (
              <button
                className="textBtn"
                disabled={d.busy}
                title={tooltip}
                onClick={() => start(d, t, 25)}
              >
                <Focus size={15} />
                专注 25 分钟
              </button>
            )}
            {g && <Later group={g} />}
            {count > 1 && (
              <button className="textBtn" onClick={cycle}>
                {index + 1 === count ? '回到首项' : '换一项'}
                <ChevronRight size={14} />
              </button>
            )}
          </>
        )}
      </div>
      {assistant && <span className="localCaption">本机建议 · {count} 项可查看</span>}
      {focus && t && !assistant && (
        <div className="focusWork">
          {brief?.last && brief.last !== step && brief.last !== t.title && (
            <div>最近记录　{brief.last}</div>
          )}
          <div className="checkpointButtons">
            {a?.kind === '待回复' && !g?.later && (
              <button className="btn" onClick={() => d.open({ ...a.panel, type: 'reply' })}>
                拟回复
              </button>
            )}
            {brief?.s && (
              <button
                className="btn"
                onClick={() => d.open({ type: 'locate', agent: brief.s!.agent, sid: brief.s!.id })}
              >
                原会话 <ArrowUpRight size={14} />
              </button>
            )}
            <button
              className="btn"
              onClick={() =>
                d.open({
                  type: 'note',
                  task: t.id,
                  decision: true,
                  agent: agent || '本机',
                  sid: brief?.s?.id,
                })
              }
            >
              记下决定
            </button>
            <button className="btn" onClick={() => d.open({ type: 'handoff', id: t.id })}>
              交接工单
            </button>
            <button className="btn" onClick={() => d.open({ type: 'pause', id: t.id })}>
              暂存进度
            </button>
            <button className="btn" onClick={() => d.open({ type: 'task', id: t.id })}>
              更新状态
            </button>
          </div>
        </div>
      )}
    </section>
  )
}

export function Returns({ query }: { query: string }) {
  const d = useDesk()
  const history = d.plan.history.filter(
    ({ task: t, active }) =>
      !(active && d.page === 'overview') &&
      (t ? (!d.scope || d.taskAgent(t) === d.scope) && d.taskMatch(t, query) : !query && !d.scope),
  )
  if (!history.length) return null
  return (
    <section className="returnList">
      <span>
        <History size={15} />
        最近专注
      </span>
      {history.map(({ task: t, timer, changed, active }) => (
        <div className="returnItem" key={timer.id}>
          {t ? (
            <button
              onClick={() => show(d, t)}
              title={t.title + ' · ' + time(new Date(timer.at).toISOString())}
            >
              {active && <Focus size={14} />}
              <span className="ellipsis">{t.title}</span>
              {t.status === 'done' ? <small>已完成</small> : changed && <small>有变化</small>}
            </button>
          ) : (
            <span>来源暂不可用</span>
          )}
          {!active && (
            <button
              title="移除专注记录"
              disabled={d.busy}
              onClick={() =>
                d.save('attention', { action: 'forget', ...timer }, '已移除本机专注记录')
              }
            >
              <X size={13} />
            </button>
          )}
        </div>
      ))}
    </section>
  )
}

export function Checkpoint({ id }: { id: string }) {
  const d = useDesk()
  const t = d.taskBy(id)
  if (!t) return <Empty title="这项任务暂不可用">请核对来源或在「继续工作」查找暂存记录。</Empty>
  const { s, shared, last, memory, point } = checkpoint(d, t)
  const group = d.plan.byTask.get(t.id)
  const before = d.plan.pending.get(t.id) || []
  const step = instruction(d.plan, t)
  const prior = d.plan.history.find((r) => r.task && r.task.id !== id && r.task.status !== 'done')
  const owner = d.taskAgent(t)
  const note = t.pause?.note
  const detail = () => d.open({ type: 'task', id })
  return (
    <div className="checkpointBody">
      <div className="line">
        <Logo id={owner} size={24} />
        <span>{d.agentName(owner)}</span>
        <span className="sub">
          {t.blocked ? '已阻塞' : lanes[t.status]}
          {!t.found ? ' · ' + t.progress + '%' : ''}
          {t.localState ? ' · 本地标记' : ''}
        </span>
        <span className="spacer" />
        <button className="textBtn" onClick={detail}>
          任务详情
          <ChevronRight size={14} />
        </button>
      </div>
      <h3>{t.title}</h3>
      <TaskProject task={t} context />
      <TaskCapabilities t={t} />
      <div className="stepCard">
        <strong>
          {t.pause
            ? '暂存中' + (t.pause.resume ? ' · ' + t.pause.resume + ' 继续' : '')
            : t.status === 'done'
              ? '已收尾'
              : '建议下一步'}
        </strong>
        <div>{step}</div>
        {t.constraints?.map((rule, i) => {
          const ref = t.policySources?.[i]
          return (
            <p key={rule}>
              {rule !== step && <>{rule} </>}
              {ref && (
                <small className="sub">
                  {time(ref.at)} ·{' '}
                  {ref.agent && ref.session && (!d.scope || ref.agent === d.scope) ? (
                    <button
                      className="textBtn"
                      onClick={() =>
                        d.open({ type: 'session', agent: ref.agent, sid: ref.session })
                      }
                    >
                      {d.agentName(ref.agent)} 中的决定
                    </button>
                  ) : ref.task ? (
                    '本地决定'
                  ) : (
                    '项目决定'
                  )}
                </small>
              )}
            </p>
          )
        })}
        {!!d.plan.unlock.get(t.id) && !d.scope && (
          <div className="stepImpact">
            <span>
              完成后可开始 {d.plan.benefit.get(t.id)?.length || 0} 项 · 共 {d.plan.unlock.get(t.id)}{' '}
              项依赖这一步
            </span>
            {d.plan.benefit
              .get(t.id)
              ?.slice(0, 3)
              .map((item) => (
                <button key={item.id} className="textBtn" onClick={() => show(d, item)}>
                  {item.title}
                  <ChevronRight size={14} />
                </button>
              ))}
          </div>
        )}
        {before.map((dep, i) =>
          dep ? (
            <button className="textBtn" key={dep.id} onClick={() => show(d, dep)}>
              前置 · {dep.title}
              <ChevronRight size={14} />
            </button>
          ) : (
            <div key={i}>一项前置任务暂不可用</div>
          ),
        )}
        {group?.alerts
          .filter((a) => a.panel.type !== 'task' && a.panel.type !== 'pause')
          .map((a) => (
            <button className="textBtn" key={a.key} onClick={() => d.open(a.panel)}>
              {a.kind} · 查看会话
              <ArrowRight size={14} />
            </button>
          ))}
      </div>
      <div className="checkFacts">
        {point && (
          <div>
            <span>上次专注</span>
            <div>
              {age(new Date(point.timer.at).toISOString())}
              {point.changed ? ' · ' + point.changes.join('、') + '有变化' : ''}
            </div>
          </div>
        )}
        <div>
          <span>进度依据</span>
          <div>
            {t.localState
              ? '手动标记'
              : t.continuation?.review
                ? '历史复盘'
                : t.found?.source || '中枢任务'}{' '}
            · {time(t.updated_at)}
          </div>
        </div>
        {last && last !== step && last !== t.title && (
          <div>
            <span>最近记录</span>
            <div>{last}</div>
          </div>
        )}
        {t.blocked_reason && t.blocked_reason !== step && (
          <div>
            <span>受阻原因</span>
            <div>{t.blocked_reason}</div>
          </div>
        )}
        {note && note !== step && (
          <div>
            <span>暂存备注</span>
            <div>{note}</div>
          </div>
        )}
        {t.next_action &&
          t.next_action !== step &&
          t.next_action !== note &&
          t.status !== 'done' && (
            <div>
              <span>原下一步</span>
              <div>{t.next_action}</div>
            </div>
          )}
        {t.due && (
          <div>
            <span>截止日期</span>
            <div>{t.due}</div>
          </div>
        )}
      </div>
      <div className="checkpointButtons">
        {group?.primary.kind === '待回复' && !group.later && (
          <button className="btn" onClick={() => d.open({ ...group.primary.panel, type: 'reply' })}>
            拟回复
          </button>
        )}
        {s && (
          <button
            className="btn"
            onClick={() => d.open({ type: 'locate', agent: s.agent, sid: s.id })}
          >
            原会话
            <ArrowUpRight size={15} />
          </button>
        )}
        <button
          className="btn"
          onClick={() =>
            d.go('artifacts', '', {
              task: id,
              agent: t.found?.agent,
              session: shared ? undefined : t.found?.session,
              memory: t.continuation?.memory?.id,
            })
          }
        >
          <FileSearch size={15} />
          找产物
        </button>
        <WorkAction t={t} />
        <button className="btn" onClick={() => d.open({ type: 'handoff', id })}>
          <Clipboard size={15} />
          交接工单
        </button>
        {(t.pause || t.status !== 'done') && (
          <button className="btn" onClick={() => d.open({ type: 'pause', id })}>
            <Bookmark size={15} />
            {t.pause ? '接续记录' : '暂存进度'}
          </button>
        )}
      </div>
      <div className="checkSection">
        <strong>
          <BookOpen size={16} />
          相关记忆
        </strong>
        {shared && <small>同一会话涉及多个任务，已略去会话摘录。</small>}
        {memory.map(({ doc, reason, snippet }, i) => (
          <button
            className="checkMemory"
            key={i}
            onClick={() => d.open({ type: 'memory', id: doc.id, ref: memoryRef(doc) })}
          >
            <small>
              {reason} · {d.agentName(doc.source_id)} · {time(doc.captured_at)}
            </small>
            <strong>
              {safe(doc.title, 64)}
              <ChevronRight size={14} />
            </strong>
            <span>{snippet}</span>
          </button>
        ))}
        {!memory.length && <small>没有可核实的关联摘录。</small>}
        <button
          className="textBtn"
          onClick={() =>
            d.open({ type: 'note', task: id, decision: true, agent: owner || '本机', sid: s?.id })
          }
        >
          记下决定
        </button>
      </div>
      {point?.active ? (
        <button className="btn" disabled={d.busy} onClick={() => stop(d, point.timer)}>
          结束专注 · 至 {clock(point.timer.until)}
        </button>
      ) : (
        !t.pause &&
        !['done', 'unsure'].includes(t.status) && (
          <div className="focusOptions">
            <div className="checkpointButtons">
              {[25, 50].map((n) => (
                <button
                  key={n}
                  className={'btn' + (n === 25 ? ' primary' : '')}
                  disabled={d.busy}
                  onClick={() => start(d, t, n)}
                >
                  <Focus size={15} />
                  {d.plan.current ? '切换并专注' : '专注'} {n} 分钟
                </button>
              ))}
            </div>
            <small>{tooltip}</small>
          </div>
        )
      )}
      {prior?.task && (
        <button className="priorTask" onClick={() => show(d, prior.task!)}>
          <History size={15} />
          <span>回到上一项</span>
          <span className="ellipsis">{prior.task.title}</span>
          <ChevronRight size={14} />
        </button>
      )}
    </div>
  )
}
