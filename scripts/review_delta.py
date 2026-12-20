"""Read the incremental Trellis queue. Commit a reviewed patch and cursor together.

Run after Trellis --review-once. Without arguments this is strictly read-only.
A patch is JSON with a 'through' cursor, a 'revision' and optional 'items'
(full records keyed by agent/key), 'receipts' and 'rechecks' dictionaries.
"""
import argparse
from contextlib import closing
import datetime
import hashlib
import json
import os
from pathlib import Path
import re
import sqlite3
import tempfile

ROOT = Path(__file__).resolve().parents[1] / "data"
HISTORY = ROOT / "history-review.json"


def read_state():
    with closing(sqlite3.connect((ROOT / "desk.db").as_uri() + "?mode=ro", uri=True)) as conn:
        result = conn.execute("SELECT body FROM review_checkpoint WHERE id=1").fetchone()
        if not result:
            raise ValueError("尚未完成首次检查")
        state = json.loads(result[0])
        protected = {row[0] for row in conn.execute(
            "SELECT id FROM classification UNION SELECT id FROM pauses"
        )}
    return state, protected


def task_id(row):
    return "auto:" + json.dumps([row["agent"], "", row["key"]], ensure_ascii=False, separators=(",", ":"))


def revision(raw):
    return hashlib.sha256(raw).hexdigest()


def signature(agent, session, key, title, status="", updated_at=""):
    """Compatible with upkeepModel.stable and the desktop review matcher."""
    parts = [agent, session, key, title]
    if status in ("todo", "doing"):
        parts.extend([status, updated_at])
    encoded = json.dumps(parts, ensure_ascii=False, separators=(",", ":")).encode("utf-16-le")
    a, b = 2166136261, 5381
    for i in range(0, len(encoded), 2):
        unit = encoded[i] + 256 * encoded[i + 1]
        a = ((a ^ unit) * 16777619) & 0xFFFFFFFF
        b = ((b * 33) ^ unit) & 0xFFFFFFFF
    return f"hint:{a:08x}{b:08x}"


def pending(state, history, protected, raw):
    since = history.get("checked_through", "")
    return {
        "revision": revision(raw), "since": since, "through": state["last"],
        "changes": [src for src, at in state.get("changes", {}).items() if since < at],
        "signals": [e for e in state["events"] if e["seen"] > since],
        "open": [{k: item[k] for k in ("agent", "key", "title", "day", "status")}
                 for item in history["items"] if item["status"] not in ("done", "shelved", "abandoned")
                 and task_id(item) not in protected]
    }


def validate_text(value):
    if (not isinstance(value, str) or not value.strip() or len(value) > 512 or
            re.search(r"[\x00-\x1f]|密钥|口令|验证码|密码|身份号码|私钥|authorization:|bearer |api[_ -]?key|-----BEGIN", value, re.I)):
        raise ValueError("更新含空值、私密字段或过长文本")


def merge(history, patch, state, protected):
    through = patch["through"]
    if (not re.fullmatch(r"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d{3}Z", through)
            or not history.get("checked_through", "") <= through <= state["last"]):
        raise ValueError("检查进度已变化，请重新读取")
    day = datetime.datetime.fromisoformat(through[:-1] + "+00:00").astimezone().date().isoformat()
    if set(patch) - {"revision", "through", "items", "receipts", "rechecks"}:
        raise ValueError("补丁字段未知")
    if patch.get("items") or patch.get("receipts") or patch.get("rechecks"):
        dates = history.setdefault("receipt_dates", {})
        for sig in history.get("receipts", {}):
            dates.setdefault(sig, history["as_of"])
    items = {(item["agent"], item["key"]): item for item in history["items"]}
    for row in patch.get("items", []):
        if set(row) - {"agent", "key", "title", "day", "next", "evidence", "status",
                       "path", "workspace", "session", "covers", "files"}:
            raise ValueError("事项字段未知")
        for key in ("agent", "key", "title", "day", "next", "evidence"):
            validate_text(row[key])
        if len(row["agent"].encode()) > 128 or len(row["key"].encode()) > 128:
            raise ValueError("来源或标识过长")
        identity = (row["agent"], row["key"])
        old = items.get(identity)
        if task_id(row) in protected or (old and old["day"] > row["day"]):
            raise ValueError("该任务有手动决定或较新证据")
        if not re.fullmatch(r"review-[a-zA-Z0-9_-]{1,100}", row["key"]) and not old:
            raise ValueError("新事项需要稳定的 review- 标识")
        if (row["status"] not in ("todo", "done", "unsure", "shelved", "abandoned")
                or datetime.date.fromisoformat(row["day"]).isoformat() != row["day"] or row["day"] > day):
            raise ValueError("状态或日期无效")
        for field in ("path", "workspace", "session"):
            if row.get(field, "") != "":
                validate_text(row[field])
        if row.get("covers", []) != (old or {}).get("covers", []):
            raise ValueError("不能扩大历史覆盖范围")
        files = row.get("files", [])
        if not isinstance(files, list) or len(files) > 16:
            raise ValueError("文件清单无效")
        for name in files:
            validate_text(name)
            if name in (old or {}).get("files", []):
                continue
            path = Path(name)
            if (not path.is_absolute() or name.startswith(("\\\\", "//")) or ".." in path.parts or
                    any(p.startswith(".") for p in path.parts) or not path.is_file() or not path.stat().st_size):
                raise ValueError("新引用必须是已核实的本机文件")
        items[identity] = {**(old or {}), **row}
    history["items"] = list(items.values())
    for group in ("receipts", "rechecks"):
        for key, explanation in patch.get(group, {}).items():
            if not re.fullmatch(r"hint:[a-f0-9]{16}", key):
                raise ValueError("请求标识无效")
            validate_text(explanation)
            history.setdefault(group, {})[key] = explanation
            if group == "receipts":
                dates[key] = day
                history.setdefault("receipt_times", {})[key] = through
            else:
                dates.pop(key, None)
                history.get("receipt_times", {}).pop(key, None)
            history.get("rechecks" if group == "receipts" else "receipts", {}).pop(key, None)
    if patch.get("items") or patch.get("receipts") or patch.get("rechecks"):
        history["as_of"] = max(day, history["as_of"])
    history["checked_through"] = through
    body = (json.dumps(history, ensure_ascii=False, indent=2) + "\n").encode()
    if len(body) > 1024 * 1024 or len(items) > 1000:
        raise ValueError("复盘文件超出工作台上限")
    return body


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--apply", type=Path, help="本机复核补丁")
    args = parser.parse_args()
    state, protected = read_state()
    raw = HISTORY.read_bytes()
    history = json.loads(raw)
    if not args.apply:
        print(json.dumps(pending(state, history, protected, raw), ensure_ascii=False))
        return
    patch = json.loads(args.apply.read_bytes())
    if patch["revision"] != revision(raw):
        raise ValueError("复盘文件已更新，不能覆盖")
    body = merge(history, patch, state, protected)
    with tempfile.NamedTemporaryFile(dir=ROOT, delete=False) as f:
        tmp = Path(f.name)
        f.write(body)
        f.flush()
        os.fsync(f.fileno())
    try:
        if HISTORY.read_bytes() != raw:
            raise ValueError("复盘文件已更新，不能覆盖")
        os.replace(tmp, HISTORY)
    finally:
        tmp.unlink(missing_ok=True)
    print("已复核至", history["checked_through"])


if __name__ == "__main__":
    main()
