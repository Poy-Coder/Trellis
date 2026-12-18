import type { Session } from './store'

type Client = {
  name: string
  logo: string
  summary: string
  location: string
  setup: string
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
])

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
