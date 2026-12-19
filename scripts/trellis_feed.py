"""向 Trellis 写入一条本地会话更新。示例见 docs/SESSION_FEED.md。"""

import argparse
import json
import os
import re
import tempfile
import uuid
from datetime import datetime, timezone
from pathlib import Path

LIMIT = 8 * 1024 * 1024
STATES = ("active", "waiting", "done", "failed", "idle", "unknown")
TASK_STATES = ("todo", "doing", "review", "done")
# Keep this single-file helper standalone. test_trellis_feed checks it against clients.json.
RESERVED = {"codex", "myagents", "dsh", "claude-code", "gemini-cli", "opencode",
            "workbuddy", "doubao",
            "all", "local", "__proto__", "constructor"}


def valid_agent(agent):
    return (
        bool(re.fullmatch(r"[a-z0-9_-]{1,48}", agent))
        and agent not in RESERVED
        and not re.fullmatch(r"mcp-[0-9a-f]{32}|mapped-[0-9a-f]{16}", agent)
        and not re.fullmatch(r"con|prn|aux|nul|(?:com|lpt)[1-9]", agent)
    )


def boolean(text):
    value = text.lower()
    if value in ("true", "1"):
        return True
    if value in ("false", "0"):
        return False
    raise argparse.ArgumentTypeError("请使用 true 或 false")


def read_feed(path):
    try:
        with path.open("rb") as f:
            raw = f.read(LIMIT + 1)
    except FileNotFoundError:
        return {"name": path.stem, "sessions": [], "memories": []}
    if len(raw) > LIMIT:
        raise ValueError("原文件超过 8 MiB")
    data = json.loads(raw.decode("utf-8-sig"))
    if not isinstance(data, dict) or "sessions" not in data:
        raise ValueError("原文件缺少 sessions")
    data.setdefault("memories", [])
    for key in ("sessions", "memories"):
        records = data[key]
        seen = set()
        if not isinstance(records, list):
            raise ValueError(f"{key} 必须为数组")
        for row in records:
            ident = row.get("id") if isinstance(row, dict) else None
            if not isinstance(ident, str) or not ident.strip() or ident in seen:
                raise ValueError(f"{key} 记录的 id 缺失或重复")
            seen.add(ident)
    tasks = data.get("tasks", [])
    if not isinstance(tasks, list):
        raise ValueError("tasks 必须为数组")
    sessions = {s["id"] for s in data["sessions"]}
    keys = set()
    for row in tasks:
        if not isinstance(row, dict):
            raise ValueError("任务必须为对象")
        sid, key, title = row.get("session"), row.get("key"), row.get("title")
        if not isinstance(sid, str) or sid not in sessions:
            raise ValueError("任务没有匹配的会话")
        if not isinstance(key, str) or not key.strip() or (sid, key) in keys:
            raise ValueError("任务编号缺失或在同一会话内重复")
        keys.add((sid, key))
        if (not isinstance(title, str) or not title.strip()
                or row.get("status", "") not in ("", *TASK_STATES)
                or not isinstance(row.get("blocked", False), bool)):
            raise ValueError("原文件中的任务标题、状态或阻塞标记无效")
    return data


def update_task(data, args):
    tasks = data.setdefault("tasks", [])
    task = next((r for r in tasks if r["session"] == args.session and r["key"] == args.task_id), None)
    if task is None:
        if args.task_title is None:
            raise ValueError("新增任务时必须提供 --task-title")
        task = {"key": args.task_id, "session": args.session, "status": "", "blocked": False}
        tasks.append(task)
    if args.task_title is not None:
        task["title"] = args.task_title.strip()
    if args.task_status is not None:
        task["status"] = args.task_status
    if args.task_blocked is not None:
        task["blocked"] = args.task_blocked
    if task.get("status") == "done":
        if args.task_blocked:
            raise ValueError("已完成的任务不能标记为阻塞")
        task["blocked"] = False


def update(data, args):
    now = datetime.now(timezone.utc).isoformat(timespec="milliseconds").replace("+00:00", "Z")
    if args.name is not None:
        data["name"] = args.name
    name = data.get("name")
    if not isinstance(name, str) or not name.strip() or len(name) > 48:
        raise ValueError("Agent 名称长度须为 1 至 48 个字符")
    session = next((s for s in data["sessions"] if s["id"] == args.session), None)
    if session is None:
        session = {"id": args.session}
        data["sessions"].append(session)
    previous = session.get("state"), session.get("detail"), session.get("messages")
    if session.get("state") != args.state:
        session["detail"] = ""
    session.update(updated_at=now, state=args.state)
    for key in ("title", "workspace", "messages", "detail"):
        if getattr(args, key) is not None:
            session[key] = getattr(args, key)
    if args.state != "waiting":
        session.pop("question_id", None)
    elif args.question_id:
        session["question_id"] = args.question_id
    elif not session.get("question_id") or previous != (args.state, session.get("detail"), session.get("messages")):
        session["question_id"] = uuid.uuid4().hex
    if not isinstance(session.get("title"), str) or not session["title"].strip():
        raise ValueError("新增会话时必须提供非空 --title")
    if args.task_id is not None:
        update_task(data, args)
    if args.memory is not None:
        memory = next((m for m in data["memories"] if m["id"] == args.memory_id), None)
        if memory is None:
            memory = {"id": args.memory_id, "session": args.session}
            data["memories"].append(memory)
        elif memory.get("session") != args.session:
            raise ValueError("该记忆 ID 已用于另一会话或 Agent 级记忆，请换用新的 ID")
        memory.update(title=args.memory_title, content=args.memory, updated_at=now)


def write_feed(path, args):
    path.parent.mkdir(parents=True, exist_ok=True)
    # Lock the entire read-modify-replace operation. Locking the JSON itself
    # would lose the lock on rename. Closing this handle releases the lock.
    with path.with_suffix(".lock").open("a+b") as lock:
        if os.name == "nt":
            import msvcrt

            lock.seek(0)
            msvcrt.locking(lock.fileno(), msvcrt.LK_LOCK, 1)
        else:
            import fcntl

            fcntl.flock(lock, fcntl.LOCK_EX)
        data = read_feed(path)
        update(data, args)
        raw = json.dumps(data, ensure_ascii=False, allow_nan=False, separators=(",", ":")).encode()
        if len(raw) > LIMIT:
            raise ValueError("更新后文件超过 8 MiB，请先归档旧会话")
        tmp = tempfile.NamedTemporaryFile(dir=path.parent, delete=False)
        try:
            with tmp:
                tmp.write(raw)
                tmp.flush()
                os.fsync(tmp.fileno())
            os.replace(tmp.name, path)
        finally:
            Path(tmp.name).unlink(missing_ok=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--agent", required=True, help="来源 ID，即 JSON 文件名去掉扩展名")
    parser.add_argument("--name", help="Agent 显示名，默认使用来源 ID")
    parser.add_argument("--session", required=True, help="来源内唯一的会话 ID")
    parser.add_argument("--title", help="会话标题，新增时必填")
    parser.add_argument("--state", required=True, choices=STATES)
    parser.add_argument("--detail", help="简短说明本次进展或待确认事项")
    parser.add_argument("--question-id", help="本轮等待的问题编号，同一问题重复上报时保持不变")
    parser.add_argument("--workspace", help="工作区名称或路径")
    parser.add_argument("--messages", type=int, help="消息总数")
    parser.add_argument("--task-id", action="append", help="会话内的任务 ID，每次更新一个任务")
    parser.add_argument("--task-title", action="append", help="任务标题，新增任务时必填")
    parser.add_argument("--task-status", action="append", choices=TASK_STATES, help="任务状态，省略时保留原值")
    parser.add_argument("--task-blocked", action="append", nargs="?", type=boolean, const=True,
                        metavar="true|false", help="标记任务阻塞，使用 false 解除阻塞")
    parser.add_argument("--memory-id", help="来源内唯一的记忆 ID")
    parser.add_argument("--memory-title", help="记忆标题")
    parser.add_argument("--memory", help="记忆正文")
    parser.add_argument("--data-dir", type=Path, default=Path(__file__).resolve().parents[1] / "data")
    parser.add_argument("--demo", action="store_true", help="改写入演示目录 demo-feeds")
    args = parser.parse_args()
    if not valid_agent(args.agent):
        parser.error("来源 ID 无效或已保留，请使用 1 至 48 个小写英文字母、数字、下划线或短横线")
    if not args.session or args.session != args.session.strip() or len(args.session.encode()) > 1024:
        parser.error("会话 ID 须为 1 至 1024 字节，首尾不能有空白")
    if args.messages is not None and not 0 <= args.messages < 2**64:
        parser.error("消息总数应为非负 64 位整数")
    if args.question_id is not None and (
        args.state != "waiting" or not re.fullmatch(r"[A-Za-z0-9_.:-]{1,128}", args.question_id)
    ):
        parser.error("仅 waiting 可指定问题编号，长度 1 至 128，允许英文字母、数字和 _ . : -")
    for field in ("task_id", "task_title", "task_status", "task_blocked"):
        values = getattr(args, field)
        if values is not None:
            if len(values) != 1:
                parser.error("每次只更新一条任务，每个任务参数只能使用一次")
            setattr(args, field, values[0])
    if args.task_id is None:
        if any(v is not None for v in (args.task_title, args.task_status, args.task_blocked)):
            parser.error("上报任务时需提供 --task-id")
    elif (not args.task_id or args.task_id.strip() != args.task_id
          or len(args.task_id.encode()) > 640):
        parser.error("任务 ID 须为 1 至 640 字节，首尾不能有空白")
    if args.task_title is not None and not args.task_title.strip():
        parser.error("任务标题不能为空")
    memory = (args.memory_id, args.memory_title, args.memory)
    if any(v is not None for v in memory) and not all(v and v.strip() for v in memory):
        parser.error("--memory-id、--memory-title 和 --memory 需同时提供且不能为空")
    path = args.data_dir / ("demo-feeds" if args.demo else "feeds") / (args.agent + ".json")
    try:
        write_feed(path, args)
    except (OSError, ValueError, RecursionError) as error:
        parser.exit(1, f"写入失败，原文件已保留。{error}\n")
    print(path)


if __name__ == "__main__":
    main()
