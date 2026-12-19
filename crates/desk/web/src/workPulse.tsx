import { useState } from 'react'
import { sessionKey } from './identity'
import { Activity, ChevronRight } from 'lucide-react'
import { age, sessionPanel, time, useDesk, copy, type Session } from './store'
import { reconcile, reviewGaps, checklistText, followText, watchRun } from './followThrough'
import { corroborated, guidance, roundLabel, type Round } from './workSignals'
import './workPulse.css'

function lastStep(r?: Round) {
  const e = r?.activity
  if (!e) return ''
  const step = e.flags.includes('edit')
    ? '文件修改'
    : e.flags.includes('tool')
      ? '工具调用'
      : '命令执行'
  return '最近记录 · ' + step + ' · ' + time(new Date(e.at).toISOString())
}
function progress(s: Session, r?: Round) {
  if (s.state === 'failed') return '执行失败，需核对最近一次回报'
  if (s.state === 'waiting') return '等待输入，先看执行端的问题'
  if (r?.hold) return '收到暂停或范围调整，尚未确认执行端已停止'
  if (s.state === 'active') return '有执行活动'
  if (r?.status === 'interrupted') return '本轮中断，恢复前核对已完成的步骤'
  if (r?.status === 'failed') return '上次执行报错'
  if (r && corroborated(r)) return '执行端已报告交付与核验'
  if (r?.status === 'end') return '本轮结束，交付仍需核对'
  return '近期没有新的执行证据'
}

export function WorkPulse() {
  const d = useDesk()
  const [expanded, setExpanded] = useState(false)
  const now = Date.now()
  const since = now - 86400000
  const groups = reconcile(d.sessions, d.sessionTasks, d.scope)
  const gaps = d.work.list
    .filter(
      (r) =>
        r.last >= since &&
        (!d.scope || d.scope === r.session.agent) &&
        !d.work.muted.has(r) &&
        reviewGaps(r).length > 0,
    )
    .reverse()
  const unresolved = groups.filter((g) => g.open.length)
  const closedCount = groups.reduce((n, g) => n + g.closed.length, 0)
  const openCount = groups.reduce((n, g) => n + g.open.length, 0)
  const receipts = d.work.list
    .filter((r) => r.last >= since && (!d.scope || d.scope === r.session.agent) && corroborated(r))
    .reverse()
  const interruptedRuns = new Map(
    d.work.list
      .filter((r) => r.status === 'interrupted' && r.last > now - 1800000)
      .map((r) => [r.session.id, r]),
  )
  const items = d.sessions.flatMap((s) => {
    if (d.scope && s.agent !== d.scope) return []
    const r = s.agent === 'codex' ? d.work.latest.get(s.id) : undefined
    const task = d
      .sessionTasks(s)
      .find((t) => t.work === r && r != null && !t.localState && !t.pause)
    const live = s.state === 'active' || s.state === 'waiting' || s.state === 'failed'
    const interrupted =
      r?.status === 'interrupted' && s.state !== 'active' && r.last > since && !d.seen(s)
    const prior = s.agent === 'codex' ? interruptedRuns.get(s.id) : undefined
    const recentStop =
      prior &&
      prior !== r &&
      r &&
      (r.probe.length > 0 || (!r.intent && !r.requests.length)) &&
      !d.seen(s)
        ? prior
        : undefined
    const watch = r && !d.work.muted.has(r) && !d.seen(s) && watchRun(s, r)
    if (!live && !interrupted && !recentStop && !watch) return []
    if (s.state !== 'active' && !interrupted && (d.seen(s) || Date.parse(s.updated_at) < since))
      return []
    const current = r?.status === 'open' || interrupted ? r : undefined
    const hint = [
      current && lastStep(current),
      ...(current ? guidance(current) : []),
      recentStop &&
        '先前一轮中断于 ' + time(new Date(recentStop.last).toISOString()) + '，后续影响待核对',
    ]
      .filter(Boolean)
      .join(' · ')
    const label =
      current && (current.intent || !current.requests.length)
        ? roundLabel(current)
        : task && current
          ? task.title
          : ''
    return [
      {
        s,
        description: watch ? watch.why : progress(s, current),
        label,
        hint,
        chase: watch ? r : undefined,
      },
    ]
  })
  if (!items.length && !receipts.length && !groups.length && !gaps.length) return null
  const render = ({ s, label, hint, description, chase }: (typeof items)[number]) => (
    <div className="pulseLine" key={sessionKey(s)}>
      <button onClick={() => d.open(sessionPanel(s))}>
        <span>
          <strong>
            {d.agentName(s.agent)}
            {label ? ' · ' + label : ''}
          </strong>
          {' · '}
          {description}
          {hint && <small>{hint}</small>}
        </span>
        <time title={time(s.updated_at)}>{age(s.updated_at)}更新</time>
        <ChevronRight size={15} />
      </button>
      {chase && (
        <button className="pulseCopy" onClick={() => copy(followText(chase), d.toast)}>
          复制跟进语
        </button>
      )}
    </div>
  )
  return (
    <details className="box workPulse" onToggle={(e) => setExpanded(e.currentTarget.open)}>
      <summary>
        <Activity size={17} />
        <strong>执行近况</strong>
        <span>
          {[
            items.length && items.length + ' 个会话',
            openCount && openCount + ' 项未结',
            gaps.length && gaps.length + ' 轮待核对',
            receipts.length && receipts.length + ' 轮已回报',
          ]
            .filter(Boolean)
            .join(' · ') || closedCount + ' 项已勾完'}
        </span>
        <ChevronRight size={16} />
      </summary>
      {expanded && (
        <>
          {items.slice(0, 2).map(render)}
          {items.length > 2 && (
            <details>
              <summary>另外 {items.length - 2} 个会话</summary>
              {items.slice(2).map(render)}
            </details>
          )}
          {!!groups.length && (
            <details className="pulseChecks">
              <summary>
                已核对 {groups.length} 个会话的清单 · {closedCount} 项已勾完 · {openCount} 项未结
              </summary>
              <small>按来源清单和当前状态核对。历史未结项仅供复查，不会自动重启或验收。</small>
              {unresolved.map((g) => (
                <div key={sessionKey(g.s)} className="pulseGroup">
                  <div className="pulseLine">
                    <button onClick={() => d.open(sessionPanel(g.s))}>
                      <span>
                        <strong>
                          {d.agentName(g.s.agent)} · {g.kind}
                        </strong>{' '}
                        · {g.open.length} 项
                        <small>
                          {time(new Date(g.stamp).toISOString())} · {g.closed.length} 项已勾完
                          {g.blocked.length ? ' · ' + g.blocked.length + ' 项需优先核对' : ''}
                        </small>
                      </span>
                    </button>
                    <button className="pulseCopy" onClick={() => copy(checklistText(g), d.toast)}>
                      复制核对要求
                    </button>
                  </div>
                  <div className="pulseTasks">
                    {g.open.map((t) => (
                      <button key={t.id} onClick={() => d.open({ type: 'task', id: t.id })}>
                        <b>
                          {t.hold
                            ? '暂停'
                            : t.conflict
                              ? '冲突'
                              : t.blocked
                                ? '阻塞'
                                : t.status === 'doing'
                                  ? '进行中'
                                  : t.status === 'review'
                                    ? '待验收'
                                    : t.status === 'todo'
                                      ? '待办'
                                      : '待核对'}
                        </b>
                        <span>{t.title}</span>
                      </button>
                    ))}
                  </div>
                </div>
              ))}
              {groups.length > unresolved.length && (
                <details>
                  <summary>另有 {groups.length - unresolved.length} 个会话的清单已勾完</summary>
                  {groups
                    .filter((g) => !g.open.length)
                    .map((g) => (
                      <button key={sessionKey(g.s)} onClick={() => d.open(sessionPanel(g.s))}>
                        {d.agentName(g.s.agent)} · {time(new Date(g.stamp).toISOString())} ·{' '}
                        {g.closed.length} 项
                      </button>
                    ))}
                </details>
              )}
            </details>
          )}
          {!!gaps.length && (
            <details className="pulseGaps">
              <summary>近 24 小时 · {gaps.length} 轮仍有条件或依据待核对</summary>
              {gaps.map((r) => (
                <div key={r.session.id + '-' + r.start} className="pulseLine">
                  <button onClick={() => d.open(sessionPanel(r.session))}>
                    <span>
                      <strong>{roundLabel(r)}</strong> · {time(new Date(r.start).toISOString())}
                      <small>{reviewGaps(r).join(' · ')}</small>
                    </span>
                  </button>
                  <button className="pulseCopy" onClick={() => copy(followText(r), d.toast)}>
                    复制跟进语
                  </button>
                </div>
              ))}
            </details>
          )}
          {!!receipts.length && (
            <details>
              <summary>近 24 小时 · {receipts.length} 轮有交付和核验回报</summary>
              <small>以下来自执行端的回报，验收状态保持不变。</small>
              {receipts.map((r) => (
                <button
                  key={r.session.id + '-' + r.start}
                  onClick={() => d.open(sessionPanel(r.session))}
                >
                  <span>
                    <strong>
                      {d.agentName(r.session.agent)} · {roundLabel(r)}
                    </strong>
                    <small>
                      {[
                        r.evidence?.flags.includes('backup') && '提及备份',
                        r.evidence?.flags.includes('private') && '提及隐私检查',
                        r.evidence?.flags.includes('real') && '提及真实任务',
                      ]
                        .filter(Boolean)
                        .join(' · ') || '有校验记录'}
                    </small>
                  </span>
                  <time>{time(new Date(r.last).toISOString())}</time>
                  <ChevronRight size={15} />
                </button>
              ))}
            </details>
          )}
        </>
      )}
    </details>
  )
}

export function WorkHistory({ session: s }: { session: Session }) {
  const d = useDesk()
  if (s.agent !== 'codex') return null
  const rows = d.work.list.filter((r) => r.session.id === s.id).reverse()
  if (!rows.length) return null
  const render = (r: Round, i: number) => (
    <div key={r.start + '-' + i} className="workRound">
      <strong>{roundLabel(r)}</strong> · {time(new Date(r.start).toISOString())}
      <p>
        {i === 0 && (r.status === 'open' || r.status === 'interrupted' || s.state === 'done')
          ? progress(s, r)
          : r.status === 'interrupted'
            ? '当轮中断'
            : corroborated(r)
              ? '有交付和核验回报'
              : r.evidence
                ? '有回复，结果待核对'
                : '未找到明确回报'}
      </p>
      {r.activity && <p>{lastStep(r)}</p>}
      {reviewGaps(r).map((gap) => (
        <p key={gap}>{gap}</p>
      ))}
      {!d.work.muted.has(r) && (reviewGaps(r).length > 0 || (i === 0 && watchRun(s, r))) && (
        <button className="pulseCopy" onClick={() => copy(followText(r), d.toast)}>
          复制跟进语
        </button>
      )}
      {guidance(r).map((g) => (
        <p key={g}>{g}</p>
      ))}
    </div>
  )
  return (
    <section className="workPulse">
      {render(rows[0], 0)}
      {rows.length > 1 && (
        <details>
          <summary>此前 {rows.length - 1} 轮请求与核验</summary>
          {rows.slice(1).map((r, i) => render(r, i + 1))}
        </details>
      )}
    </section>
  )
}
