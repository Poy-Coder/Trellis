import { useEffect, useRef, useState } from 'react'
import { ShieldCheck, Settings2, X } from 'lucide-react'
import { request, useDesk } from './store'
import { type ModelProfile, ModelSettings } from './modelSettings'
import './managerModels.css'

type List = { profiles: ModelProfile[]; legacy?: boolean }
type Dialog = { type: 'settings' } | { type: 'enable'; profile: ModelProfile }

function ModelDialog({
  dialog,
  profiles,
  current,
  onClose,
  onSelect,
  onRefresh,
}: {
  dialog: Dialog
  profiles: ModelProfile[]
  current: string
  onClose: () => void
  onSelect: (profile: ModelProfile) => void
  onRefresh: (profiles: ModelProfile[]) => void
}) {
  const d = useDesk()
  const node = useRef<HTMLDialogElement>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  useEffect(() => {
    const el = node.current!
    el.showModal()
    return () => el.close()
  }, [])
  const target = dialog.type === 'enable' ? dialog.profile : null
  async function enable(p: ModelProfile) {
    if (busy) return
    setBusy(true)
    setError('')
    try {
      const data = await request<List>('manager-trust', { identity: p.identity, trusted: true })
      onRefresh(data.profiles)
      const selected = data.profiles.find((m) => m.identity === p.identity && m.trusted)
      if (!selected) throw Error('配置已变化，请重新选择模型')
      onSelect(selected)
    } catch (e) {
      setError((e as Error).message)
    } finally {
      setBusy(false)
    }
  }
  return (
    <dialog
      ref={node}
      aria-labelledby="modelDialogTitle"
      className={'modelDialog' + (target ? ' modelConsent' : '')}
      onCancel={(e) => {
        e.preventDefault()
        if (!busy) onClose()
      }}
      onKeyDown={(e) => e.stopPropagation()}
    >
      <header className="modelHead">
        {target ? <ShieldCheck size={19} /> : <Settings2 size={19} />}
        <h2 id="modelDialogTitle">{target ? '启用外部模型' : '模型配置'}</h2>
        <span className="spacer" />
        <button className="ico" disabled={busy} onClick={onClose} title="关闭">
          <X size={17} />
        </button>
      </header>
      {target ? (
        <div className="consentBody">
          <div className="consentTarget">
            <strong>{target.model}</strong>
            <span>{target.base_url}</span>
          </div>
          <p>
            每次提问时，Trellis 会将问题和所选 Agent
            范围发送到上方服务。模型请求查询时，工作台会自动发送该范围内的查询结果，可能包含任务、会话摘要和记忆片段。
          </p>
          <p>默认不附带历史对话。修改任务仍需你单独确认。</p>
          <div className="consentRemember">本机记住这套配置的授权。可随时在「模型配置」撤销。</div>
          {error && (
            <p role="alert" className="dangerText">
              {error}
            </p>
          )}
          <div className="line">
            <span className="spacer" />
            <button className="btn" disabled={busy} onClick={onClose}>
              取消
            </button>
            <button className="btn primary" disabled={busy} onClick={() => enable(target)}>
              同意并启用
            </button>
          </div>
        </div>
      ) : (
        <ModelSettings
          profiles={profiles}
          current={current}
          demo={d.h.server.demo}
          onClose={onClose}
          onSelect={onSelect}
          onRefresh={onRefresh}
        />
      )}
    </dialog>
  )
}

export function useManagerModels(active: boolean, blocked: boolean) {
  const d = useDesk()
  const [profiles, setProfiles] = useState<ModelProfile[]>([])
  const [chosen, setChosen] = useState('')
  const [dialog, setDialog] = useState<Dialog>()
  const [loading, setLoading] = useState(false)
  const [error, setError] = useState('')
  const [legacy, setLegacy] = useState(false)
  const info = profiles.find((p) => p.identity === chosen && p.configured && p.trusted)
  const close = () => setDialog(undefined)
  function refresh(list: ModelProfile[]) {
    setProfiles(list)
    setChosen((previous) =>
      list.some((p) => p.identity === previous && p.configured && p.trusted) ? previous : '',
    )
  }
  useEffect(() => {
    if (!active) return
    let live = true
    setLoading(true)
    request<List>('manager-info', { profiles: true })
      .then((data) => {
        if (live) {
          refresh(data.profiles || [])
          setLegacy(!!data.legacy)
          setError('')
        }
      })
      .catch((e) => {
        if (live) {
          refresh([])
          setError((e as Error).message)
        }
      })
      .finally(() => {
        if (live) setLoading(false)
      })
    return () => {
      live = false
    }
  }, [active])
  function select(p: ModelProfile) {
    if (!p.configured) return
    if (!p.trusted) {
      setDialog({ type: 'enable', profile: p })
      return
    }
    close()
    setChosen(p.identity)
  }
  const settings = () => setDialog({ type: 'settings' })
  const value = (p: ModelProfile) => (p.id === 'hub' ? 'ai' : p.id)
  const buttons = (
    <button type="button" className="btn modelButton" onClick={settings} disabled={blocked || loading}>
      <Settings2 size={15} />
      模型配置
    </button>
  )
  const selector = (
    <select
      aria-label="回答方式"
      disabled={blocked || loading}
      value={info ? value(info) : 'local'}
      onChange={(e) => {
        const selected = e.target.value
        if (selected === 'local') {
          setChosen('')
          return
        }
        const p = profiles.find((p) => value(p) === selected)
        if (p) select(p)
        else settings()
      }}
    >
      <option value="local">本机汇总</option>
      {profiles
        .filter((p) => p.configured)
        .map((p) => (
          <option key={p.id} value={value(p)}>
            {p.id === 'hub' ? p.model : p.name + ' · ' + p.model}
          </option>
        ))}
      {!d.h.server.demo && <option value="settings">＋ 模型配置…</option>}
    </select>
  )
  const modal = dialog && (
    <ModelDialog
      key={dialog.type}
      dialog={dialog}
      profiles={profiles}
      current={info?.id || ''}
      onClose={close}
      onSelect={select}
      onRefresh={refresh}
    />
  )
  return { info, selector, buttons, modal, legacy, error, deactivate: () => setChosen('') }
}
