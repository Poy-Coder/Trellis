import { mac } from './platform'
import { useEffect, useRef, useState, type FormEvent } from 'react'
import { CircleCheck, KeyRound, LockKeyhole, Plus, ShieldCheck, Trash2 } from 'lucide-react'
import { request } from './store'
import './modelSettings.css'

export type ModelProfile = {
  id: string
  name: string
  model: string
  base_url: string
  protocol: string
  has_key: boolean
  revision: string
  identity: string
  configured: boolean
  trusted: boolean
}

type SettingsProps = {
  profiles: ModelProfile[]
  current: string
  demo: boolean
  onSelect: (profile: ModelProfile) => void
  onRefresh: (profiles: ModelProfile[]) => void
  onClose: () => void
}

function validAddress(text: string) {
  if (!/^https?:\/\/[^/]/i.test(text) || /[\s\\@?#]/.test(text)) return false
  try {
    const url = new URL(text)
    return (
      url.protocol === 'https:' ||
      ['localhost', '[::1]'].includes(url.hostname) ||
      /^127(?:\.\d{1,3}){3}$/.test(url.hostname)
    )
  } catch {
    return false
  }
}

function fields(p?: ModelProfile) {
  return {
    name: p?.name || '',
    model: p?.model || '',
    base_url: p && validAddress(p.base_url) ? p.base_url : '',
  }
}

const endpoint = (s: string) => s.trim().replace(/\/+$/, '')

export function ModelSettings({
  profiles,
  current,
  demo,
  onSelect,
  onRefresh,
  onClose,
}: SettingsProps) {
  const initial =
    profiles.find((p) => p.id === current) || profiles.find((p) => p.configured) || profiles[0]
  const [profile, setProfile] = useState<ModelProfile | undefined>(initial)
  const [form, setForm] = useState(() => fields(initial))
  const [hasInput, setHasInput] = useState(false)
  const [busy, setBusy] = useState(false)
  const [removing, setRemoving] = useState(false)
  const [error, setError] = useState('')
  const [notice, setNotice] = useState('')
  const selected = useRef<HTMLButtonElement>(null)
  const key = useRef<HTMLInputElement>(null)
  const shared = profile?.id === 'hub'
  const previous = fields(profile)
  const changedAddress = endpoint(previous.base_url) !== endpoint(form.base_url)
  const needsKey = !profile?.has_key || !previous.base_url || changedAddress
  const dirty =
    hasInput || changedAddress || previous.model !== form.model || previous.name !== form.name
  const locked = busy || removing || dirty

  useEffect(() => {
    const entry = selected.current
    if (!entry?.parentElement) return
    const list = entry.parentElement
    const observer = new ResizeObserver(() => {
      // Keep a selected item visible when the rail becomes a horizontal strip.
      const item = entry.getBoundingClientRect()
      const box = list.getBoundingClientRect()
      list.scrollLeft += Math.min(0, item.left - box.left) + Math.max(0, item.right - box.right)
      list.scrollTop += Math.min(0, item.top - box.top) + Math.max(0, item.bottom - box.bottom)
    })
    observer.observe(list)
    return () => observer.disconnect()
  }, [profile?.id])

  function edit(p?: ModelProfile, message = '') {
    setProfile(p)
    setForm(fields(p))
    if (key.current) key.current.value = ''
    setHasInput(false)
    setRemoving(false)
    setError('')
    setNotice(message)
  }

  async function update(action: 'save' | 'remove' | 'revoke') {
    if (busy || demo) return
    setError('')
    setNotice('')
    const name = form.name.trim()
    const model = form.model.trim()
    const base_url = endpoint(form.base_url)
    const api_key = key.current?.value.trim() || ''
    if (action === 'save') {
      if (!name || !model) return setError('请填写配置名称和服务商提供的模型名称。')
      if (!validAddress(base_url))
        return setError('请使用 HTTPS 或本机 HTTP 地址，去掉账号、查询参数和片段。')
      if (needsKey && !api_key) return setError('请输入此地址对应的 API Key。')
      if (api_key && !/^[!-~]{1,1280}$/.test(api_key))
        return setError('请检查 API Key 中的空格和特殊字符。')
    }
    setBusy(true)
    try {
      const ref = { id: profile?.id, revision: profile?.revision }
      const op = action === 'revoke' ? 'manager-trust' : 'manager-profile-' + action
      const payload =
        action === 'save'
          ? { ...ref, name, model, base_url, api_key }
          : action === 'remove'
            ? ref
            : { identity: profile?.identity, trusted: false }
      const { profiles: next } = await request<{ profiles: ModelProfile[] }>(op, payload)
      const saved = profile
        ? next.find((p) => p.id === profile.id)
        : next.find((p) => p.name === name && !profiles.some((old) => old.id === p.id))
      onRefresh(next)
      edit(
        saved || next.find((p) => p.id === current) || next[0],
        action === 'save' ? '配置已保存' : action === 'remove' ? '配置已删除' : '已撤销授权',
      )
    } catch (e) {
      const reason = e instanceof Error ? e.message : ''
      // A failed request must never echo the typed credential into the dialog.
      setError(
        reason && reason.length < 180 && !(api_key && reason.includes(api_key))
          ? reason
          : '操作未完成，请检查配置后重试。',
      )
    } finally {
      setBusy(false)
    }
  }

  function save(e: FormEvent) {
    e.preventDefault()
    if (dirty && !removing) void update('save')
  }

  if (demo)
    return (
      <div className="modelSettings msDemo">
        <ShieldCheck size={26} />
        <strong>演示模式使用本机汇总</strong>
        <p>
          请{mac ? '按 ⌘ Q' : '从系统托盘'}退出 Trellis，再双击启动正式版。进入「管理助手 →
          模型配置」即可添加或切换外部模型。
        </p>
        <button type="button" className="btn" onClick={onClose}>
          知道了
        </button>
      </div>
    )

  return (
    <div className="modelSettings">
      <div className="msRail">
        <button
          type="button"
          className="btn msAdd"
          onClick={() => edit()}
          disabled={locked || !profile}
        >
          <Plus size={15} />
          新增配置
        </button>
        <div className="msList" role="group" aria-label="已保存的模型配置">
          {profiles.map((p) => (
            <button
              type="button"
              key={p.id}
              data-profile-id={p.id}
              ref={p.id === profile?.id ? selected : null}
              aria-pressed={profile?.id === p.id}
              disabled={locked}
              onClick={() => edit(p)}
            >
              <span className="msLine">
                <strong className="ellipsis" title={p.name}>
                  {p.name}
                </strong>
                {p.id === current && <span className="msActive">使用中</span>}
              </span>
              <span className="ellipsis">{p.configured ? p.model : '待配置'}</span>
            </button>
          ))}
        </div>
      </div>
      <form
        className="msEditor"
        onSubmit={save}
        autoComplete="off"
        noValidate
        onChange={() => {
          setError('')
          setNotice('')
        }}
      >
        <fieldset disabled={busy || removing}>
          <div className="msPair">
            <label>
              <span className="msLine">配置名称 {shared && <LockKeyhole size={12} />}</span>
              <input
                aria-label="配置名称"
                name="name"
                value={form.name}
                maxLength={60}
                placeholder="例如 写作助手"
                readOnly={shared}
                required
                onChange={(e) => setForm({ ...form, name: e.target.value })}
              />
            </label>
            <label>
              模型名称
              <input
                aria-label="模型名称"
                name="model"
                value={form.model}
                maxLength={200}
                placeholder="服务商提供的模型 ID"
                spellCheck={false}
                required
                onChange={(e) => setForm({ ...form, model: e.target.value })}
              />
            </label>
          </div>
          {shared && <p className="msShared">保存后会同步更新本机 Hub 中的模型设置。</p>}
          <label>
            <span className="msLine">
              接口地址 <span className="msHint">OpenAI 兼容 · Chat Completions</span>
            </span>
            <input
              aria-label="接口地址"
              name="base_url"
              type="url"
              value={form.base_url}
              spellCheck={false}
              maxLength={1024}
              placeholder="https://api.example.com/v1"
              required
              onChange={(e) => {
                if (key.current && endpoint(e.target.value) !== endpoint(form.base_url)) {
                  key.current.value = ''
                  setHasInput(false)
                }
                setForm({ ...form, base_url: e.target.value })
              }}
            />
            <span className="msHint">支持 HTTPS，本机回环地址也可使用 HTTP。</span>
          </label>
          <label>
            <span className="msLine">
              API Key
              {!needsKey && (
                <span className="msStored">
                  <CircleCheck size={13} />
                  已保存
                </span>
              )}
            </span>
            <input
              aria-label="API Key"
              name="api_key"
              type="password"
              ref={key}
              maxLength={1280}
              autoComplete="new-password"
              spellCheck={false}
              required={needsKey}
              placeholder={
                !needsKey
                  ? '留空沿用已保存的密钥'
                  : profile?.has_key
                    ? '更换地址后请重新输入密钥'
                    : '输入服务商提供的 API Key'
              }
              onChange={(e) => setHasInput(!!e.target.value.trim())}
            />
            <span className="msHint msLine">
              <KeyRound size={13} />
              密钥保存在{mac ? ' macOS 钥匙串' : ' Windows 凭据管理器'}中。
            </span>
          </label>
        </fieldset>
        {removing ? (
          <div className="msLine msRemove">
            <span className="grow">将删除此配置和对应的密钥。</span>
            <button
              type="button"
              className="btn"
              disabled={busy}
              onClick={() => {
                setRemoving(false)
                setError('')
              }}
            >
              取消
            </button>
            <button
              type="button"
              className="btn red"
              disabled={busy}
              onClick={() => update('remove')}
            >
              确认删除
            </button>
          </div>
        ) : (
          <div className="msLine msConsent">
            <ShieldCheck size={16} />
            <span className="grow">
              {profile?.trusted
                ? dirty
                  ? '修改配置后，首次使用时需重新授权'
                  : '已允许此模型接收查询结果'
                : '首次使用此模型时确认发送范围'}
            </span>
            {profile?.trusted && !dirty && (
              <button
                type="button"
                className="textBtn"
                disabled={locked}
                onClick={() => update('revoke')}
              >
                撤销授权
              </button>
            )}
          </div>
        )}
        {error && (
          <p role="alert" className="msError">
            {error}
          </p>
        )}
        {!removing && (
          <div className="msLine msActions">
            {profile && !shared && !dirty && (
              <button
                type="button"
                className="ico dangerText"
                title="删除配置"
                aria-label="删除配置"
                disabled={busy}
                onClick={() => setRemoving(true)}
              >
                <Trash2 size={16} />
              </button>
            )}
            <span className="grow" role="status">
              {notice}
            </span>
            {(dirty || !profile) && (
              <button
                type="button"
                className="btn"
                disabled={busy}
                onClick={() => edit(profile || initial)}
              >
                取消修改
              </button>
            )}
            <button
              type="submit"
              className={'btn' + (dirty ? ' primary' : '')}
              disabled={busy || !dirty}
            >
              保存配置
            </button>
            {profile && !dirty && (
              <button
                type="button"
                className="btn primary"
                disabled={busy || !profile.configured}
                onClick={() => onSelect(profile)}
              >
                使用此模型
              </button>
            )}
          </div>
        )}
      </form>
    </div>
  )
}
