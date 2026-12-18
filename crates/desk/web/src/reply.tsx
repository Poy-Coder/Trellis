import { useMemo, useState } from 'react'
import { ArrowUpRight, ClipboardCopy } from 'lucide-react'
import { useDesk, copy, time, type Desk, type Panel } from './store'
import { Empty, Logo } from './common'
import { internal, questionClue, recall, safe, sensitive } from './recall'
import { stable } from './upkeepModel'

// Always look up the original thread. The model cannot set the recipient or
// populate a draft. Only the human can copy it and return to the client.
export function replyBasis(d: Desk, p: Panel) {
  const signal = d.plan.waiting.find(
    (g) =>
      g.primary.kind === '待回复' &&
      g.primary.panel.agent === p.agent &&
      g.primary.panel.sid === p.sid,
  )
  if (!signal) return
  const question = safe(signal.primary.why, 320)
  const memory = signal.task
    ? recall(d, signal.task, undefined, signal.task.title, p.agent, true)
    : []
  const confirmed = memory.filter(
    (m) =>
      !m.snippet.endsWith('…') &&
      !/[?？]|待确认|未决定|暂定|待定|不确定|不清楚|尚未|待核实/.test(m.snippet),
  )
  const selected = questionClue(confirmed, question)
  const stamp = stable(
    JSON.stringify([
      signal.signature,
      confirmed.map((m) => [m.doc.id, m.snippet, m.doc.captured_at]),
    ]),
  )
  const offered = selected ? [selected, ...confirmed.filter((m) => m !== selected)] : confirmed
  return { question, confirmed: offered.slice(0, 3), selected, stamp, title: signal.primary.what }
}

export function ReplyDraft({ p }: { p: Panel }) {
  const d = useDesk()
  const current = useMemo(() => replyBasis(d, p), [d, p])
  const [source] = useState(current)
  const [value, setValue] = useState(source?.selected?.snippet || '')
  if (!source) return <Empty title="原问题已不在待处理列表">请重新核对会话。</Empty>
  const invalid =
    !!value && (sensitive.test(value) || internal.test(value.trim()) || value.includes('```'))
  const stale = source.stamp !== current?.stamp || !!d.failure
  return (
    <>
      <div className="line">
        <Logo id={p.agent} size={23} />
        {d.agentName(p.agent)} · 待回复
      </div>
      <h3>{source.title}</h3>
      <div className="stepCard">{source.question || '问题详情不足，请先核对原会话。'}</div>
      <p>
        {source.selected
          ? '草稿摘自下方关联记录，请核对适用范围和时效。'
          : source.confirmed.length
            ? '无法唯一确定答案。可点选下方决定作为草稿。'
            : '没有可直接引用的已确认决定。可以先请对方补充信息。'}
      </p>
      {source.confirmed.map((m) => (
        <button
          className="checkMemory"
          key={m.doc.id}
          disabled={stale}
          onClick={() => setValue(m.snippet)}
        >
          <small>
            {m.reason} · {time(m.doc.captured_at)} · 点此替换草稿
          </small>
          <strong>{m.doc.title}</strong>
          <span>{m.snippet}</span>
        </button>
      ))}
      <label>
        回复草稿
        <textarea
          rows={4}
          maxLength={1400}
          value={value}
          onChange={(e) => setValue(e.target.value)}
          placeholder="写下决定，或选一条澄清问题"
        />
      </label>
      <div className="checkpointButtons">
        <button
          className="btn"
          disabled={stale}
          onClick={() => setValue('请列出可选方案、各自的影响和你的建议，等我确认再继续。')}
        >
          请给出选项
        </button>
        <button
          className="btn"
          disabled={stale}
          onClick={() => setValue('请指出还有哪一项信息需要我确认，并附上对应的依据。')}
        >
          请补充依据
        </button>
      </div>
      {stale ? (
        <p role="alert">会话或关联记录已变化，或同步中断。请重新打开核对。</p>
      ) : invalid ? (
        <p role="alert">草稿可能包含敏感信息或工具指令，请先移除。</p>
      ) : (
        <p>草稿仅留在当前面板。复制后由你发送，不会自动标为已看过。</p>
      )}
      <footer>
        <button
          className="btn"
          disabled={!!value.trim() && (stale || invalid)}
          onClick={async () => {
            if (!value.trim() || (await copy(value.trim(), d.toast)))
              d.open({ type: 'locate', agent: p.agent, sid: p.sid })
          }}
        >
          {value.trim() ? '复制并定位' : '原会话'}
          <ArrowUpRight size={15} />
        </button>
        <button
          className="btn primary"
          disabled={stale || invalid || !value.trim()}
          onClick={() => copy(value.trim(), d.toast)}
        >
          <ClipboardCopy size={15} />
          复制回复
        </button>
      </footer>
    </>
  )
}
