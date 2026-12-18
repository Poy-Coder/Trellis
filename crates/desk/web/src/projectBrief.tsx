import { rootKey, stages } from './deliveries'
import { taskRef } from './orderDelivery'
import { WorkAction } from './workOrders'
import { useState } from 'react'
import { ArrowRight, Clock3, History, RefreshCw } from 'lucide-react'
import { type Desk, type Task, lanes, time, useDesk } from './store'
import { digest, type Thread, watchId } from './projectLinks'
import { independent } from './execution'
import { instruction } from './attention'
import { safe } from './recall'

export function projectBrief(d: Desk, p: Thread) {
  const scope = d.scope || ''
  const id = digest('view', p.id, scope)
  const previous = d.data.local.tracking?.views?.[id]
  const hashes: Record<string, string> = {}
  const changes: Task[] = []
  const tasks = p.tasks.filter((t) => !scope || d.taskAgent(t) === scope)
  const open = tasks.filter(
    (t) =>
      t.status !== 'done' &&
      !t.pause &&
      !d.plan.byTask.get(t.id)?.later &&
      (d.projects.rules.get(watchId(t))?.state || 'auto') === 'auto',
  )
  for (const t of tasks) {
    const key = watchId(t)
    // A refresh time alone does not make a project new again.
    const value = digest(
      t.status,
      t.blocked_reason,
      t.blocked,
      t.waiting_on,
      t.hold,
      t.next_action,
      t.receipt,
      t.conflict?.map((e) => [e.agent, e.at, e.text]),
      t.fileUpdate?.at,
      t.pause?.resume,
      t.due,
      t.constraints,
      t.afterTest?.requested,
      t.afterTest?.id,
      (d.data.hub.work_orders || [])
        .filter((o) => o.target.entry === taskRef(t))
        .map((o) => [o.id, o.revision, o.status]),
      d.projects.notes
        .get(t.id)
        ?.filter((n) => /^决定/.test(n.title))
        .map((n) => [n.id, n.content]),
    )
    hashes[key] = value
    if (previous && previous.hashes[key] !== value) changes.push(t)
  }
  const missing = Object.keys(previous?.hashes || {}).filter((key) => !hashes[key]).length
  const last = tasks.find((t) => t.status === 'done')
  const wait = open.filter((t) => t.waiting_on || t.hold || t.blocked || d.plan.awaiting.has(t.id))
  const top = d.plan.waiting.find((g) => g.task && open.includes(g.task))?.task
  const ready = d.plan.ready.filter((t) => open.includes(t))
  const agents = new Set(d.sessions.filter((s) => s.state === 'active').map((s) => s.agent))
  const { selected, conflicts } = independent(
    ready,
    agents,
    open.filter((t) => t.status === 'doing' && agents.has(t.driver_agent || '')),
  )
  const older = open.filter((t) => d.plan.older.has(t.id) && t.status === 'todo')
  const next = top || ready[0] || wait[0] || older[0] || open[0]
  const held = !!next && wait.includes(next)
  const reason = next && safe(instruction(d.plan, next, scope), 130)
  return {
    id,
    previous,
    hashes,
    changes,
    missing,
    last,
    wait,
    top,
    next,
    held,
    older,
    reason,
    selected,
    conflicts,
    tasks,
    open,
  }
}

export function ProjectBrief({ project: p }: { project: Thread }) {
  const d = useDesk()
  const [limit, more] = useState(4)
  const {
    id,
    previous,
    hashes,
    changes,
    missing,
    last,
    wait,
    top,
    next,
    held,
    older,
    reason,
    selected,
    conflicts,
    tasks,
  } = projectBrief(d, p)
  const dirty = !previous || !!changes.length || !!missing
  const sessions = p.sessions.filter((s) => !d.scope || s.agent === d.scope)
  const receipts = tasks.filter((t) => t.proof || t.fileUpdate || t.receipt || t.conflict)
  const impact = next && !d.scope ? d.plan.benefit.get(next.id)?.length : 0
  const deliveries = (d.data.activity?.deliveries || [])
    .filter((r) => !d.scope && sessions.some((s) => rootKey(s.workspace) === rootKey(r.workspace)))
    .reverse()
  if (!tasks.length && !deliveries.length) return null
  function inspect(t: Task) {
    d.open({ type: t.found ? 'task' : 'checkpoint', id: t.id })
  }
  return (
    <section className="projectDigest" aria-label="项目接续简报">
      <div className="digestTop">
        <strong>
          <History size={16} />
          接续简报
        </strong>
        <small>
          {previous ? '上次查看 ' + time(new Date(previous.at).toISOString()) : '首次查看'}
        </small>
      </div>
      {last && (
        <button className="digestPrior" onClick={() => inspect(last)}>
          <span>最近完成</span>
          {safe(last.title, 72) || '查看交付记录'}
          <ArrowRight size={14} />
        </button>
      )}
      {previous && (
        <div className="digestDelta">
          {changes.length
            ? '自上次查看有 ' + changes.length + ' 项变化'
            : missing
              ? '关联范围已变化'
              : '暂无新的进度变化'}
          {missing > 0 && <small> · {missing} 项暂不在本组，未据此判完成</small>}
          {changes.slice(0, limit).map((t) => (
            <button key={t.id} onClick={() => inspect(t)}>
              <span>
                {t.conflict ? '有冲突' : t.blocked ? '受阻' : lanes[t.status] || '未判定'}
              </span>
              {safe(t.title, 72) || '核对来源'}
            </button>
          ))}
          {limit < changes.length && (
            <button className="textBtn" onClick={() => more(limit + 12)}>
              查看更多变化
            </button>
          )}
        </div>
      )}
      <div className="digestNext">
        <small>
          {top ? '需要你处理' : held ? '正在等待' : next ? '建议下一步' : '当前没有需要处理的事项'}
        </small>
        {next && (
          <>
            <strong>{safe(next.title, 105) || '打开任务核对'}</strong>
            <p>
              {reason}
              {!!impact && ' · 完成后可开始 ' + impact + ' 项'}
            </p>
            <button className="btn primary" onClick={() => inspect(next)}>
              {next.conflict
                ? '核对两条依据'
                : next.status === 'review'
                  ? '核对交付'
                  : held
                    ? '查看等待条件'
                    : '接着处理'}
              <ArrowRight size={14} />
            </button>{' '}
            <WorkAction t={next} />
          </>
        )}
      </div>
      {[...new Set(tasks.flatMap((t) => (t.status === 'done' ? [] : t.constraints || [])))].map(
        (rule) => (
          <p className="digestRule" key={rule}>
            {rule}
          </p>
        ),
      )}
      {(older.length > 0 || wait.length > 0 || selected.length > 1 || conflicts.size > 0) && (
        <details>
          <summary>
            等候 {wait.length} · 久停 {older.length} · 可并行候选{' '}
            {selected.length > 1 ? selected.length : 0} · 目标冲突 {conflicts.size}
          </summary>
          {tasks.map((t) => {
            const value =
              conflicts.get(t.id) ||
              (wait.includes(t)
                ? instruction(d.plan, t, d.scope)
                : older.includes(t)
                  ? '仍有明确的未结步骤'
                  : selected.length > 1 && selected.includes(t)
                    ? '可分给不同 Agent，仍需核对实际操作范围'
                    : '')
            if (!value) return null
            return (
              <button className="digestRow" key={t.id} onClick={() => inspect(t)}>
                <span>{safe(t.title, 74)}</span>
                <small>
                  {safe(value, 108)} · {d.agentName(d.taskAgent(t))}
                </small>
              </button>
            )
          })}
        </details>
      )}
      {deliveries.length > 0 && (
        <details>
          <summary>
            Trellis v{deliveries[0].version} · {stages[deliveries[0].stage]}
          </summary>
          {d.data.activity?.delivery_error && <p>{d.data.activity.delivery_error}</p>}
          {deliveries.slice(0, limit).map((r, i) => (
            <details key={i}>
              <summary>
                {time(r.at)} · v{r.version} · {stages[r.stage]}
              </summary>
              <small>
                {r.repo} · 提交 {r.commit.slice(0, 12)} · 本机发布脚本
              </small>
              {Object.entries(r.assets).map(([name, hash]) => (
                <p key={name} style={{ overflowWrap: 'anywhere' }}>
                  {name} · SHA-256 {hash}
                </p>
              ))}
            </details>
          ))}
          {limit < deliveries.length && (
            <button className="textBtn" onClick={() => more(limit + 12)}>
              查看更早回执
            </button>
          )}
        </details>
      )}
      {receipts.length > 0 && (
        <details>
          <summary>查看依据与产物 · {receipts.length}</summary>
          {receipts.slice(0, limit).map((t) => (
            <button className="digestRow" key={t.id} onClick={() => inspect(t)}>
              <span>{safe(t.title, 76)}</span>
              <small>
                {time(t.proof?.at || t.fileUpdate?.at || t.updated_at)} ·{' '}
                {t.conflict
                  ? '完成与返工记录冲突'
                  : safe(t.proof?.text || t.receipt || t.fileUpdate?.text, 108)}
              </small>
            </button>
          ))}
          {limit < receipts.length && (
            <button className="textBtn" onClick={() => more(limit + 12)}>
              查看更多依据
            </button>
          )}
        </details>
      )}
      <div className="digestBottom">
        {dirty && !d.failure && !d.plan.incomplete && tasks.length <= 4096 && (
          <button
            className="textBtn"
            disabled={d.busy}
            onClick={() =>
              d.save(
                'project-sync',
                { action: 'view', id, hashes, revision: d.projects.state.revision },
                '已记住查看位置，验收和提醒不变',
              )
            }
          >
            <Clock3 size={13} />
            记住查看位置
          </button>
        )}
        {!!sessions.length && d.data.activity?.coverage && (
          <button
            className="textBtn"
            disabled={d.busy}
            onClick={() =>
              d.save('review-rescan', {
                sessions: sessions.slice(0, 128).map(({ agent, id }) => ({ agent, id })),
              })
            }
          >
            <RefreshCw size={13} />
            补查关联会话
          </button>
        )}
        {(d.plan.incomplete || d.failure) && <small>部分来源暂不可读，保留上次查看位置</small>}
      </div>
    </section>
  )
}
