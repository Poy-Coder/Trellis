import { useState } from 'react'
import { FolderPlus } from 'lucide-react'
import { type Desk, time, useDesk } from './store'
import { Logo, Section } from './common'
const client = (d: Desk, scope: string) => d.projects.threads.get(scope)?.name || '已登记的项目'

export function SourceSettings({ agent }: { agent: string }) {
  const d = useDesk(),
    inv = d.data.capabilities
  const [selected, setSelected] = useState(''),
    [path, setPath] = useState(''),
    [confirm, setConfirm] = useState('')
  const list = d.capabilities.sources.filter((s) => !agent || s.agent === agent)
  const roots = inv?.roots || {}
  const projects = [...d.projects.threads.values()].filter((p) => !p.solo && !roots[p.id])
  return (
    <div className="capSettings">
      <section className="box">
        <Section title="读取范围" />
        <p>
          工作台运行时随复盘增量检查。每端每轮优先检查最近 96 个会话，再轮换补查 24
          个较早会话，最多覆盖索引中的 512
          个。大文件仅抽取首尾片段，未覆盖的调用保持未知。盘点不执行技能或连接外部服务。
        </p>
        {list.map((s) => (
          <div className="capSource" key={JSON.stringify([s.kind, s.scope, s.agent])}>
            <span className="capFlex">
              <Logo id={s.agent} size={19} />
              {d.agentName(s.agent)}
            </span>
            <span>
              {s.kind === 'usage'
                ? '会话记录'
                : s.kind === 'report'
                  ? '本机上报'
                  : s.scope
                    ? client(d, s.scope)
                    : '技能与配置'}
            </span>
            <span>
              {s.kind === 'report'
                ? s.coverage
                  ? '完整上报 ' + time(s.coverage) + ' 至 ' + time(s.through)
                  : s.sampled
                    ? s.sampled + ' 个会话'
                    : '暂无上报'
                : s.kind === 'usage'
                  ? s.sampled +
                    ' / ' +
                    (s.indexed ?? s.sampled) +
                    ' 个会话' +
                    (s.partial ? ' · 部分片段' : '')
                  : s.partial
                    ? '部分读取'
                    : s.error
                      ? '未更新'
                      : '已检查'}
            </span>
            <small>{s.at ? time(s.at) : '尚未成功'}</small>
            {s.error && (
              <p role="alert" className="capWarn">
                {s.error}
              </p>
            )}
          </div>
        ))}
        <details>
          <summary>其他使用记录如何接入</summary>
          <p>
            在本机数据目录的 capability-events 中按客户端保存 JSON
            快照。只接收结构化的名称、状态、计量和来源编号，不导入聊天、命令或调用参数。具体字段见使用说明。
          </p>
        </details>
      </section>
      <section className="box">
        <Section title="项目目录" count={Object.keys(roots).length} />
        <p>
          仅核对手动关联目录中的 Codex 和 Claude Code
          技能、指令和设置。不会根据会话中的路径自动扫描项目。
        </p>
        {Object.entries(roots).map(([id, where]) => (
          <div className="capHistory" key={id}>
            <div className="capFlex">
              <strong>{client(d, id)}</strong>
              <span className="grow">{where}</span>
              <button
                className="textBtn"
                disabled={d.busy}
                onClick={() => setConfirm(confirm === id ? '' : id)}
              >
                取消关联
              </button>
            </div>
            {confirm === id && (
              <div className="capWarn">
                <p>将停止读取，不更改客户端文件。处理记录仍会保留。</p>
                <button
                  className="btn"
                  onClick={() =>
                    d.save(
                      'capability-project',
                      { id, remove: true, path: where },
                      '已停止读取此项目',
                    )
                  }
                >
                  确认停止读取
                </button>
              </div>
            )}
          </div>
        ))}
        {!d.h.server.demo && (
          <div className="capFlex">
            <select
              aria-label="关联项目"
              value={selected}
              onChange={(e) => setSelected(e.target.value)}
            >
              <option value="">选择已跟进项目</option>
              {projects.map((p) => (
                <option value={p.id} key={p.id}>
                  {p.name} {p.qualifier}
                </option>
              ))}
            </select>
            <input
              className="grow"
              aria-label="项目目录"
              value={path}
              onChange={(ev) => setPath(ev.target.value)}
              placeholder="本机项目的完整路径"
            />
            <button
              className="btn"
              disabled={!path.trim() || !selected || d.busy}
              onClick={() =>
                d.save('capability-project', { id: selected, path }, '已关联项目目录', () => {
                  setSelected('')
                  setPath('')
                })
              }
            >
              <FolderPlus size={15} />
              关联并盘点
            </button>
          </div>
        )}
      </section>
    </div>
  )
}
