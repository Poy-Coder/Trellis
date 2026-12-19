import type { Session } from './store'
import { mac } from './platform'

type Client = {
  name: string
  logo: string
  summary: string
  location: string
  alternateLocation?: string
  scanHint?: string
  setup?: string
  locate?: { by: 'title' | 'id'; hint: string; parentHint?: string; guide?: string }
  history?: boolean
  resume?: string
}

// This list is also the image allowlist. Never load URLs from feed data.
export const clients = new Map<string, Client>([
  [
    'myagents',
    {
      name: 'MyAgents',
      logo: 'myagents.png',
      summary: '会话、执行清单、定时任务与工作区记忆',
      location: '~/.myagents/sessions.json · sessions-v2',
      setup:
        '在 MyAgents 的 MCP 设置中新增 HTTP 服务，按配置填写 URL 和请求头，再为需要的 Agent 启用。',
      locate: { by: 'title', hint: '在 MyAgents 的历史搜索中按标题查找，并核对工作区。' },
      history: true,
    },
  ],
  [
    'dsh',
    {
      name: 'DSH',
      logo: 'dsh.png',
      summary: 'DeepSeek Harness 会话、团队待办与结项记录',
      location: '~/.dsh/storages/session_projcache/sessions',
      setup:
        '按模板分别保存 cordis.patch.yml 和 package.json，在 DSH 插件管理中安装并启用该配置包。',
      locate: {
        by: 'id',
        hint: '在会话搜索中查找会话 ID。',
        parentHint: '在会话搜索中查找所属主会话 ID。',
      },
      history: true,
    },
  ],
  [
    'codex',
    {
      name: 'Codex',
      logo: 'codex.png',
      summary: '本地会话、执行计划、目标与记忆快照',
      location: '~/.codex/state_*.sqlite · sessions',
      setup: '将配置中的 mcp_servers.trellis 节合并到用户目录的 .codex/config.toml。',
      locate: { by: 'title', hint: '也可以在 Codex 搜索会话标题。' },
      history: true,
    },
  ],
  [
    'claude-code',
    {
      name: 'Claude Code',
      logo: 'claude-code.png',
      summary: '项目会话、任务清单、项目记忆与全局指令',
      location: '~/.claude/projects · ~/.claude/tasks',
      setup:
        '将 trellis 条目合并到 ~/.claude.json 的 mcpServers，重新打开 Claude Code 后用 /mcp 检查连接。',
      resume: 'claude --resume',
    },
  ],
  [
    'gemini-cli',
    {
      name: 'Gemini CLI',
      logo: 'gemini-cli.svg',
      summary: '项目会话、待办清单与全局 GEMINI.md',
      location: '~/.gemini/tmp/<项目>/chats',
      setup:
        '将 trellis 条目合并到 ~/.gemini/settings.json 的 mcpServers，重新打开后用 /mcp list 检查连接。',
      resume: 'gemini --resume',
    },
  ],
  [
    'opencode',
    {
      name: 'OpenCode',
      logo: 'opencode.svg',
      summary: '本地会话库、待办清单与全局 AGENTS.md',
      location: '~/.local/share/opencode/opencode.db',
      setup:
        '将 trellis 条目合并到 ~/.config/opencode/opencode.json 的 mcp，用 opencode mcp list 检查连接。',
      resume: 'opencode -s',
    },
  ],
  [
    'workbuddy',
    {
      name: 'WorkBuddy',
      logo: 'workbuddy.png',
      summary: '本地会话、任务清单、工作记忆与产物索引',
      location: '~/.workbuddy/workbuddy.db · projects/ · tasks/',
      scanHint:
        '使用自定义数据目录时，将环境变量 TRELLIS_WORKBUDDY_HOME 设为该目录的绝对路径，再重启 Trellis。',
      setup:
        '在 WorkBuddy 的「连接器 → 自定义连接器」中合并 trellis 条目，保存后在能连接本机 Hub 的本地任务中启用。',
      locate: {
        by: 'title',
        guide: '在会话详情点「打开原会话」可跳转到 WorkBuddy。若客户端不支持跳转，可按原标题搜索。',
        hint: '在 WorkBuddy 左上角搜索原标题，查看「任务」结果。',
      },
      history: true,
    },
  ],
  [
    'doubao',
    {
      name: '豆包工作',
      logo: 'doubao.png',
      summary: '本地工作任务、会话记忆与产物',
      location: mac
        ? '~/Library/Application Support/DoubaoWork/Default/.doubaowork/agent_mode/workspace/.sessions'
        : '%LOCALAPPDATA%/DoubaoWork/User Data/Default/.doubaowork/agent_mode/workspace/.sessions',
      alternateLocation: mac
        ? '~/Library/Application Support/Doubao/Default/.doubao/agent_mode/workspace/.sessions'
        : '%LOCALAPPDATA%/Doubao/User Data/Default/.doubao/agent_mode/workspace/.sessions',
      scanHint:
        '以上为独立客户端和豆包内工作模式的常见位置。普通聊天、纯云端任务和飞书端记录不在读取范围内。也可将环境变量 TRELLIS_DOUBAO_HOME 设为 workspace 或 .sessions 的绝对路径，再重启 Trellis。',
      locate: { by: 'title', hint: '切换到创建任务时的账号，在豆包工作中按原标题查找。' },
      history: true,
    },
  ],
])

// Feed IDs, local mappings and free-form handoff names do not grant MCP access.
export const customMcp = (id: string) => /^mcp-[a-f0-9]{32}$/.test(id)
export const supportsMcp = (id: string) => customMcp(id) || !!clients.get(id)?.setup

export function manualLookup(
  session: Pick<Session, 'agent' | 'id' | 'title'>,
  result?: { mode: string; term?: string; parent?: boolean },
) {
  if (!result || result.mode === 'invoked') return
  const locate = clients.get(session.agent)?.locate
  return {
    hint: (result.parent && locate?.parentHint) || locate?.hint || '会话 ID',
    term: result.term || (locate?.by === 'title' && session.title.trim()) || session.id,
  }
}

const aliases = new Map([
  ['myagents', 'myagents'],
  ['dsh', 'dsh'],
  ['deepseekharness', 'dsh'],
  ['codex', 'codex'],
  ['openaicodex', 'codex'],
  ['claudecode', 'claude-code'],
  ['claude', 'claude-code'],
  ['gemini', 'gemini-cli'],
  ['geminicli', 'gemini-cli'],
  ['opencode', 'opencode'],
  ['workbuddy', 'workbuddy'],
  ['腾讯workbuddy', 'workbuddy'],
  ['tencentworkbuddy', 'workbuddy'],
  ['豆包工作', 'doubao'],
  ['豆包', 'doubao'],
  ['doubao', 'doubao'],
  ['doubaowork', 'doubao'],
])

export function logoFor(id?: string, name?: string) {
  for (const label of [id, name]) {
    if (!label) continue
    const brand = aliases.get(label.toLowerCase().replace(/[ _-]/g, ''))
    if (brand) return '/agents/' + clients.get(brand)!.logo
  }
}

export function resumeCommand(s: Pick<Session, 'agent' | 'id'>) {
  const command = clients.get(s.agent)?.resume
  if (!command) return
  const format =
    s.agent === 'opencode'
      ? /^ses_[a-zA-Z0-9_-]{1,124}$/
      : /^[a-f\d]{8}-[a-f\d]{4}-[a-f\d]{4}-[a-f\d]{4}-[a-f\d]{12}$/i
  if (format.test(s.id)) return command + ' ' + s.id
}
