use anyhow::Result;
use chrono::{Duration, Utc};
use hub_core::{InboxItem, InboxKind, InboxStatus, Priority, Profile, ProfileSection, TaskStatus};
use rusqlite::{params, Connection};
use sha2::{Digest, Sha256};

use crate::db::{iso, minutes_ago};

struct DemoTask<'a> {
    id: &'a str,
    branch_id: &'a str,
    title: &'a str,
    summary: &'a str,
    status: TaskStatus,
    progress: u8,
    priority: Priority,
    next_action: Option<&'a str>,
    blocked_reason: Option<&'a str>,
    waiting_on: Option<&'a str>,
    driver: Option<&'a str>,
    labels: &'a [&'a str],
    due: Option<&'a str>,
    ago_min: i64,
    lane_order: i64,
    provenance: Option<&'a str>,
}

fn add_task(conn: &Connection, task: DemoTask<'_>) -> Result<()> {
    let updated_at = minutes_ago(task.ago_min);
    let created_at = iso(Utc::now() - Duration::minutes(task.ago_min + 240));
    let blocked = task.blocked_reason.is_some();
    conn.execute(
        "INSERT INTO tasks (id, project_id, branch_id, title, summary, status, progress, priority,
            next_action, blocked, blocked_reason, waiting_on, driver_agent, session_ref,
            labels_json, due, created_at, updated_at, lane_order, provenance)
         VALUES (?1, 'p-trellis', ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, NULL, ?13, ?14, ?15, ?16, ?17, ?18)",
        params![
            task.id,
            task.branch_id,
            task.title,
            task.summary,
            task.status.as_str(),
            task.progress as i64,
            task.priority.as_str(),
            task.next_action,
            if blocked { 1 } else { 0 },
            task.blocked_reason,
            task.waiting_on,
            task.driver,
            serde_json::to_string(task.labels)?,
            task.due,
            created_at,
            updated_at,
            task.lane_order,
            task.provenance,
        ],
    )?;
    Ok(())
}

fn add_source(
    conn: &Connection,
    id: &str,
    name: &str,
    kind: &str,
    workspace: &str,
    accent: &str,
    snapshot_count: i64,
    note: &str,
    ord: i64,
) -> Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO memory_sources (id, name, kind, workspace, accent, snapshot_count, note, ord)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            id,
            name,
            kind,
            workspace,
            accent,
            snapshot_count,
            note,
            ord
        ],
    )?;
    Ok(())
}

struct DemoDoc<'a> {
    id: &'a str,
    source_id: &'a str,
    workspace: &'a str,
    rel_path: &'a str,
    title: &'a str,
    layer: &'a str,
    topic: &'a str,
    excerpt: &'a str,
    content: &'a str,
    snapshot_id: &'a str,
    snapshot_label: &'a str,
    captured_ago_min: i64,
    tags: &'a [&'a str],
}

fn add_memory_doc(conn: &Connection, doc: DemoDoc<'_>) -> Result<()> {
    let digest = Sha256::digest(doc.content.as_bytes());
    let sha256 = format!("{digest:x}");
    conn.execute(
        "INSERT INTO memory_docs (id, source_id, workspace, rel_path, title, layer, topic, excerpt,
            content, sha256, size_bytes, snapshot_id, snapshot_label, captured_at, immutable,
            tags_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, 1, ?15)",
        params![
            doc.id,
            doc.source_id,
            doc.workspace,
            doc.rel_path,
            doc.title,
            doc.layer,
            doc.topic,
            doc.excerpt,
            doc.content,
            sha256,
            doc.content.len() as i64,
            doc.snapshot_id,
            doc.snapshot_label,
            minutes_ago(doc.captured_ago_min),
            serde_json::to_string(doc.tags)?,
        ],
    )?;
    Ok(())
}

fn add_inbox(conn: &Connection, item: &InboxItem) -> Result<()> {
    conn.execute(
        "INSERT INTO inbox (id, agent_id, kind, title, summary, detail, evidence_json, task_id,
            status, created_at, confidence)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            item.id,
            item.agent_id,
            item.kind.as_str(),
            item.title,
            item.summary,
            item.detail,
            serde_json::to_string(&item.evidence)?,
            item.task_id,
            item.status.as_str(),
            item.created_at,
            item.confidence,
        ],
    )?;
    Ok(())
}

/// Insert a curated, clearly labelled demo workspace.
///
/// This only runs when the `projects` table is empty so normal user data is
/// never mixed with demo content.
pub fn seed_demo(conn: &mut Connection) -> Result<()> {
    let count: i64 = conn.query_row("SELECT COUNT(*) FROM projects", [], |row| row.get(0))?;
    if count > 0 {
        return Ok(());
    }

    let tx = conn.transaction()?;

    tx.execute(
        "INSERT INTO projects (id, name, description, accent)
         VALUES ('p-trellis', 'Trellis · 示例工作区', '把分散在不同 Agent 的任务与记忆，收进同一个本地中枢。', '#153027')",
        [],
    )?;

    let branches = [
        (
            "b-memory",
            "记忆仓库",
            "原文不改，理解常新",
            "#7FA88E",
            0,
        ),
        (
            "b-tasks",
            "任务中枢",
            "任务、交接与进度联动",
            "#D96C47",
            1,
        ),
        (
            "b-agents",
            "Agent 接入",
            "MyAgents · DSH · Codex",
            "#657FD8",
            2,
        ),
    ];
    for (id, name, description, color, ord) in branches {
        tx.execute(
            "INSERT INTO branches (id, project_id, name, description, color, ord)
             VALUES (?1, 'p-trellis', ?2, ?3, ?4, ?5)",
            params![id, name, description, color, ord],
        )?;
    }

    let tasks = [
        DemoTask {
            id: "t-handoff",
            branch_id: "b-tasks",
            title: "设计任务交接包的数据结构",
            summary: "让任何新 Agent 只凭 task_id 就能接上工作，不依赖旧会话。",
            status: TaskStatus::Doing,
            progress: 64,
            priority: Priority::High,
            next_action: Some("确定待决问题、证据与下一步的最小字段集"),
            blocked_reason: None,
            waiting_on: None,
            driver: Some("myagents"),
            labels: &["核心", "设计"],
            due: Some("今天 18:00"),
            ago_min: 8,
            lane_order: 0,
            provenance: Some("MyAgents 上报"),
        },
        DemoTask {
            id: "t-mcp",
            branch_id: "b-agents",
            title: "MyAgents 流式 MCP 接入与联调",
            summary: "把 Hub 注册进 MyAgents，并跑通第一条进度回传。",
            status: TaskStatus::Doing,
            progress: 42,
            priority: Priority::High,
            next_action: Some("用真实任务调用 report_progress 与 claim_task"),
            blocked_reason: None,
            waiting_on: None,
            driver: Some("dsh"),
            labels: &["MCP", "联调"],
            due: Some("明天"),
            ago_min: 24,
            lane_order: 1,
            provenance: Some("DSH 上报"),
        },
        DemoTask {
            id: "t-vault",
            branch_id: "b-memory",
            title: "梳理 Codex 记忆库快照策略",
            summary: "以只读方式保存 Codex 原生记忆，原文不可变。",
            status: TaskStatus::Doing,
            progress: 28,
            priority: Priority::Medium,
            next_action: Some("验证 WAL 模式下的 SQLite 一致性快照"),
            blocked_reason: None,
            waiting_on: None,
            driver: Some("codex"),
            labels: &["记忆", "只读"],
            due: Some("周四"),
            ago_min: 46,
            lane_order: 2,
            provenance: Some("Codex 上报"),
        },
        DemoTask {
            id: "t-board",
            branch_id: "b-tasks",
            title: "任务看板拖拽与联动更新",
            summary: "拖动卡片改变状态，工作线进度与工作台计数实时联动。",
            status: TaskStatus::Review,
            progress: 88,
            priority: Priority::Medium,
            next_action: Some("确认跨列拖动后的进度汇总体验"),
            blocked_reason: None,
            waiting_on: None,
            driver: Some("codex"),
            labels: &["界面", "交互"],
            due: Some("今天"),
            ago_min: 16,
            lane_order: 0,
            provenance: Some("Codex 提测"),
        },
        DemoTask {
            id: "t-vault-ui",
            branch_id: "b-memory",
            title: "记忆仓库的只读预览界面",
            summary: "将原文、版本与来源分开呈现，不提供改写入口。",
            status: TaskStatus::Review,
            progress: 92,
            priority: Priority::High,
            next_action: Some("确认快照切换与只读标识的视觉层级"),
            blocked_reason: None,
            waiting_on: None,
            driver: Some("myagents"),
            labels: &["界面", "记忆"],
            due: Some("今天"),
            ago_min: 31,
            lane_order: 1,
            provenance: Some("MyAgents 提测"),
        },
        DemoTask {
            id: "t-profile",
            branch_id: "b-memory",
            title: "跨 Agent 用户画像 v1",
            summary: "汇总全部记忆生成带引用的画像，看清楚长期偏好与当前关注。",
            status: TaskStatus::Todo,
            progress: 0,
            priority: Priority::Medium,
            next_action: Some("定义画像章节与引用格式"),
            blocked_reason: None,
            waiting_on: None,
            driver: None,
            labels: &["画像", "助手"],
            due: Some("本周"),
            ago_min: 120,
            lane_order: 0,
            provenance: Some("手动创建"),
        },
        DemoTask {
            id: "t-dsh",
            branch_id: "b-agents",
            title: "DSH 记忆来源适配器",
            summary: "当前以只读会话快照为来源，并自动识别文件型记忆插件。",
            status: TaskStatus::Todo,
            progress: 0,
            priority: Priority::Medium,
            next_action: Some("确认只读会话采集的边界"),
            blocked_reason: Some("是否启用文件型记忆插件由你决定"),
            waiting_on: Some("你"),
            driver: None,
            labels: &["DSH", "适配器"],
            due: Some("下周"),
            ago_min: 75,
            lane_order: 1,
            provenance: Some("手动创建"),
        },
        DemoTask {
            id: "t-codex-memory",
            branch_id: "b-memory",
            title: "Codex 原生记忆写回适配器",
            summary: "评估以派生副本回写 Codex 记忆库的可行性；第一版保持只读。",
            status: TaskStatus::Todo,
            progress: 0,
            priority: Priority::Low,
            next_action: Some("确认只读挂载还是派生写回"),
            blocked_reason: Some("等待确认原生写入边界"),
            waiting_on: Some("你"),
            driver: None,
            labels: &["Codex", "边界"],
            due: None,
            ago_min: 200,
            lane_order: 2,
            provenance: Some("手动创建"),
        },
        DemoTask {
            id: "t-pack",
            branch_id: "b-memory",
            title: "设计可移植记忆包格式",
            summary: "原始文件加清单与哈希，支持一键导出与导入。",
            status: TaskStatus::Todo,
            progress: 0,
            priority: Priority::Medium,
            next_action: Some("定义 manifest 字段与冲突策略"),
            blocked_reason: None,
            waiting_on: None,
            driver: None,
            labels: &["移植", "格式"],
            due: Some("下周"),
            ago_min: 260,
            lane_order: 3,
            provenance: Some("手动创建"),
        },
        DemoTask {
            id: "t-arch",
            branch_id: "b-tasks",
            title: "确定本地 Hub 的总体架构",
            summary: "单机常驻服务 + SQLite + MCP + 纯 Rust 界面。",
            status: TaskStatus::Done,
            progress: 100,
            priority: Priority::Medium,
            next_action: None,
            blocked_reason: None,
            waiting_on: None,
            driver: Some("dsh"),
            labels: &["架构"],
            due: None,
            ago_min: 1380,
            lane_order: 0,
            provenance: Some("DSH 完成"),
        },
        DemoTask {
            id: "t-research",
            branch_id: "b-tasks",
            title: "对比社区 Agent 任务管理项目",
            summary: "看过 Continuity Plane、Sugar、Orc、Beads 等项目，确认任务与记忆连续性的空白。",
            status: TaskStatus::Done,
            progress: 100,
            priority: Priority::Low,
            next_action: None,
            blocked_reason: None,
            waiting_on: None,
            driver: Some("dsh"),
            labels: &["调研"],
            due: None,
            ago_min: 1680,
            lane_order: 1,
            provenance: Some("DSH 完成"),
        },
        DemoTask {
            id: "t-api",
            branch_id: "b-agents",
            title: "定义 MCP 工具面",
            summary: "先做少的、必要的工具：读上下文、认领、汇报进度、提交记忆、提议任务。",
            status: TaskStatus::Done,
            progress: 100,
            priority: Priority::Low,
            next_action: None,
            blocked_reason: None,
            waiting_on: None,
            driver: Some("myagents"),
            labels: &["MCP", "接口"],
            due: None,
            ago_min: 1440,
            lane_order: 2,
            provenance: Some("MyAgents 完成"),
        },
    ];
    for task in tasks {
        add_task(&tx, task)?;
    }

    // Demo agent presence. Tokens are left untouched.
    tx.execute(
        "UPDATE agents SET status = 'online', last_seen = ?1 WHERE id = 'myagents'",
        params![minutes_ago(2)],
    )?;
    tx.execute(
        "UPDATE agents SET status = 'online', last_seen = ?1 WHERE id = 'dsh'",
        params![minutes_ago(1)],
    )?;
    tx.execute(
        "UPDATE agents SET status = 'idle', last_seen = ?1 WHERE id = 'codex'",
        params![minutes_ago(14)],
    )?;

    let inbox = [
        InboxItem {
            id: "in-pref".into(),
            agent_id: "myagents".into(),
            kind: InboxKind::Memory,
            title: "关于「注意力预算」的偏好".into(),
            summary: "同时推进多条线时，先看阻塞和需要拍板的事项；减少重复确认。".into(),
            detail: Some("来自 MyAgents 的记忆整理：collaboration 主题下的稳定偏好。".into()),
            evidence: vec!["memory/topics/collaboration.md".into()],
            task_id: None,
            status: InboxStatus::Pending,
            created_at: minutes_ago(5),
            confidence: Some(0.94),
        },
        InboxItem {
            id: "in-split".into(),
            agent_id: "codex".into(),
            kind: InboxKind::Proposal,
            title: "拆分「记忆包校验」".into(),
            summary: "把清单校验与内容校验拆成两个可独立验证的任务。".into(),
            detail: Some("由 Codex 在梳理快照策略时提出，建议进入下一条工作线。".into()),
            evidence: vec!["t-vault".into()],
            task_id: Some("t-vault".into()),
            status: InboxStatus::Pending,
            created_at: minutes_ago(18),
            confidence: Some(0.81),
        },
        InboxItem {
            id: "in-recheck".into(),
            agent_id: "dsh".into(),
            kind: InboxKind::Progress,
            title: "看板首屏已聚焦待验收任务".into(),
            summary: "DSH 把待验收态提前到工作台首屏，等待你确认这个层级。".into(),
            detail: Some("关联任务：t-board、t-vault-ui。已写入事件记录，可直接验收。".into()),
            evidence: vec!["t-board".into(), "t-vault-ui".into()],
            task_id: Some("t-board".into()),
            status: InboxStatus::Pending,
            created_at: minutes_ago(27),
            confidence: Some(0.88),
        },
    ];
    for item in &inbox {
        add_inbox(&tx, item)?;
    }

    add_source(
        &tx,
        "myagents",
        "MyAgents",
        "工作区文件记忆",
        "我的工作台",
        "#E3A03C",
        4,
        "USER · MEMORY · topics · gardener / molt",
        0,
    )?;
    add_source(
        &tx,
        "dsh",
        "DSH",
        "会话与本地记录",
        "本地 DSH",
        "#5D7CDB",
        2,
        "只读会话快照 · 自动识别文件型记忆插件",
        1,
    )?;
    add_source(
        &tx,
        "codex",
        "Codex",
        "原生记忆库",
        "Codex 本地存储",
        "#2F3E38",
        1,
        "只读 SQLite 快照 · 不改写原生记忆",
        2,
    )?;

    let docs = [
        DemoDoc {
            id: "doc-my-user",
            source_id: "myagents",
            workspace: "我的工作台",
            rel_path: "USER.md",
            title: "协作偏好",
            layer: "用户",
            topic: "协作",
            excerpt: "先给结论，再展开依据；同时推进多条线时，优先呈现阻塞与需要拍板的事项。",
            content: "## 沟通方式\n\n- 先给结论，再展开依据。\n- 对不确定的判断，标出证据与置信度，而不是回避。\n- 不喜欢重复确认同一件事。\n\n## 注意力\n\n同时推进多条线时，优先看到阻塞点和需要拍板的事项；其余进展保持安静。\n",
            snapshot_id: "snap-my-04",
            snapshot_label: "快照 04",
            captured_ago_min: 6,
            tags: &["协作", "注意力"],
        },
        DemoDoc {
            id: "doc-my-memory",
            source_id: "myagents",
            workspace: "我的工作台",
            rel_path: "MEMORY.md",
            title: "工作节奏与验证习惯",
            layer: "长期记忆",
            topic: "工作方式",
            excerpt: "偏好先跑通一条真实的端到端闭环，再横向扩展；每一步都留下可回看的证据。",
            content: "## 验证优先\n\n先跑通一条真实、端到端的闭环，再横向扩展。\n\n- 能运行的证据，比漂亮的设计文档更有说服力。\n- 每周留一段时间回看：哪些工作线在推进，哪些只是看起来忙碌。\n- 默认本地优先，数据需要能带走。\n",
            snapshot_id: "snap-my-06",
            snapshot_label: "快照 06",
            captured_ago_min: 19,
            tags: &["节奏", "验证"],
        },
        DemoDoc {
            id: "doc-my-topics",
            source_id: "myagents",
            workspace: "我的工作台",
            rel_path: "memory/topics/agent-collaboration.md",
            title: "Agent 可替换，主线不断",
            layer: "主题",
            topic: "多 Agent",
            excerpt: "Agent 是执行者与传感器；任务、决策和记忆必须留在中枢。",
            content: "## 多 Agent 协作\n\n- Agent 只是可替换的执行者与传感器，不是记忆的所有者。\n- 任务、决策、未决问题与证据必须留在中枢，新会话才能接上。\n- 喜欢把记忆原文保持只读，把理解作为派生层放在旁边。\n",
            snapshot_id: "snap-my-04",
            snapshot_label: "快照 04",
            captured_ago_min: 45,
            tags: &["Agent", "连续性"],
        },
        DemoDoc {
            id: "doc-my-soul",
            source_id: "myagents",
            workspace: "我的工作台",
            rel_path: "SOUL.md",
            title: "协作边界",
            layer: "身份",
            topic: "边界",
            excerpt: "不替用户做不可逆决定；对结构性改动先给方案与影响面。",
            content: "## 边界\n\n- 不替用户做不可逆的决定；对结构性改动先给方案与影响面。\n- 不为了看起来聪明而编造进展。\n- 遇到多 Agent 冲突时，保留来源，显式标出分歧。\n",
            snapshot_id: "snap-my-03",
            snapshot_label: "快照 03",
            captured_ago_min: 128,
            tags: &["边界", "信任"],
        },
        DemoDoc {
            id: "doc-dsh-mcp",
            source_id: "dsh",
            workspace: "本地 DSH",
            rel_path: "sessions/接入讨论.md",
            title: "统一 HTTP MCP 接入",
            layer: "会话",
            topic: "接入设计",
            excerpt: "MyAgents、DSH、Codex 三家都通过本机 Streamable HTTP MCP 连接同一个 Hub。",
            content: "## 接入决定\n\n三家都支持本机 Streamable HTTP MCP，因此只需要一个本地端点和一个令牌体系。\n\n- 每个 Agent 一个令牌，Hub 据此识别来源。\n- 结构化进度直接入任务；新任务与结构性调整进入收件箱。\n- Agent 说“完成”时先进入待验收，由用户确认。\n",
            snapshot_id: "snap-dsh-02",
            snapshot_label: "快照 02",
            captured_ago_min: 33,
            tags: &["MCP", "接入"],
        },
        DemoDoc {
            id: "doc-dsh-memory",
            source_id: "dsh",
            workspace: "本地 DSH",
            rel_path: "sessions/记忆边界.md",
            title: "原始记忆只读",
            layer: "会话",
            topic: "记忆边界",
            excerpt: "原始记忆文件不做改写，索引、标签、画像都作为派生数据存在旁边。",
            content: "## 只读原则\n\n原始记忆文件不做改写。搜索索引、标签、摘要、画像都作为派生数据存在旁边，可以重建。\n\n迁移是复制，不是移动；源记忆仓库和源文件永远保持不变。\n",
            snapshot_id: "snap-dsh-02",
            snapshot_label: "快照 02",
            captured_ago_min: 72,
            tags: &["记忆", "只读"],
        },
        DemoDoc {
            id: "doc-codex-pref",
            source_id: "codex",
            workspace: "Codex 本地存储",
            rel_path: "memories/technical-preferences.md",
            title: "本地优先与数据可迁移",
            layer: "长期记忆",
            topic: "技术偏好",
            excerpt: "工具应本地运行、数据可导出，模型与 Agent 都是可替换件。",
            content: "## 技术偏好\n\n- 工具应本地运行，数据可导出，模型与 Agent 都是可替换件。\n- 界面要克制但有辨识度，重点信息不靠堆叠装饰。\n- 结构化数据用数据库，长文本与证据用只读快照，两者不混。\n",
            snapshot_id: "snap-cdx-01",
            snapshot_label: "快照 01",
            captured_ago_min: 92,
            tags: &["本地优先", "技术栈"],
        },
    ];
    for doc in docs {
        add_memory_doc(&tx, doc)?;
    }

    let profile = Profile {
        id: "current".into(),
        version: "v3".into(),
        summary: "偏好清晰、可验证的推进方式。同时维护多条工作线时，希望先看到阻塞点与需要拍板的事项；工具应当本地优先、数据可迁移，界面克制但有辨识度。".into(),
        sections: vec![
            ProfileSection {
                title: "工作方式".into(),
                body: "先把复杂项目拆成可独立验证的小步，优先跑通一条真实的端到端闭环，再横向扩展。每一步都留下可回看的证据。".into(),
            },
            ProfileSection {
                title: "沟通偏好".into(),
                body: "先结论后依据；对不确定的判断明确标出置信度。不喜欢重复确认，也不喜欢空泛的鼓励式反馈。".into(),
            },
            ProfileSection {
                title: "技术审美".into(),
                body: "偏爱本地优先、数据可迁移、界面克制但有辨识度的工具。结构化数据交给数据库，长文本与证据保持只读快照。".into(),
            },
            ProfileSection {
                title: "当前关注".into(),
                body: "把 MyAgents、DSH、Codex 的任务与记忆收进同一个本地中枢，让 Agent 可以随时更换，而主线不断。".into(),
            },
        ],
        generated_at: minutes_ago(64),
        model: Some("示例画像 · 由全部记忆生成".into()),
        source_count: 7,
        tags: vec![
            "本地优先".into(),
            "证据可追溯".into(),
            "多 Agent".into(),
            "设计敏感".into(),
            "快速验证".into(),
        ],
    };
    tx.execute(
        "INSERT INTO profile (id, version, summary, sections_json, generated_at, model, source_count, tags_json)
         VALUES ('current', ?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            profile.version,
            profile.summary,
            serde_json::to_string(&profile.sections)?,
            profile.generated_at,
            profile.model,
            profile.source_count as i64,
            serde_json::to_string(&profile.tags)?,
        ],
    )?;

    let now = crate::db::now_iso();
    tx.execute(
        "INSERT INTO events (at, actor, kind, subject, detail) VALUES (?1, 'seed', 'demo.seed', 'p-trellis', '示例工作区已载入')",
        params![now],
    )?;

    tx.commit()?;
    Ok(())
}
