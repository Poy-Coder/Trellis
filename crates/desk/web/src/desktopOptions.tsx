import { FolderOpen, Monitor, PanelsTopLeft } from 'lucide-react'
import { time, useDesk } from './store'

export function DesktopOptions({ prompt = false }: { prompt?: boolean }) {
  const { data, busy, save } = useDesk()
  const options = data.windows
  if (!options || (prompt && !options.offer)) return null

  const { previous, recording } = options
  const shortcut = (target: 'desktop' | 'start' | 'dismiss') => save('shortcut', { target })
  return (
    <section className="box winOptions" aria-label="Windows 工作台">
      <div className="winOption">
        <div className="grow">
          <strong>{prompt ? '把 Trellis 放到常用位置' : 'Windows 快捷方式'}</strong>
          <p>
            {prompt
              ? '可随时在接入设置中添加。'
              : '快捷方式指向当前程序。移动程序目录后，请删除旧快捷方式再创建。'}
          </p>
        </div>
        <div className="winButtons">
          <button className="btn" disabled={busy} onClick={() => shortcut('desktop')}>
            <Monitor size={15} />
            添加到桌面
          </button>
          <button className="btn" disabled={busy} onClick={() => shortcut('start')}>
            <PanelsTopLeft size={15} />
            添加到开始菜单
          </button>
          {prompt && (
            <button className="textBtn" disabled={busy} onClick={() => shortcut('dismiss')}>
              暂不添加
            </button>
          )}
        </div>
      </div>
      {!prompt && (
        <div className="winOption">
          <div className="grow">
            <strong>本机运行记录</strong>
            <p className={recording ? undefined : 'dangerText'}>
              {recording
                ? '记录工作台和 Hub 的启停、运行时间与错误类型，不含会话内容。'
                : '工作台无法写入运行记录，请检查数据目录的权限和可用空间。'}
            </p>
            {previous && (
              <p>
                上次工作台未记录正常退出。最后记录于 {time(previous.utc)}，进程号 {previous.pid}。
              </p>
            )}
          </div>
          <button className="btn" disabled={busy} onClick={() => save('open-diagnostics', {})}>
            <FolderOpen size={15} />
            打开记录目录
          </button>
        </div>
      )}
    </section>
  )
}
