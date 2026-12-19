"""Check the bundled desktop readers using only synthetic local client profiles.

Run after building Trellis. Requires Python Playwright and Microsoft Edge.
The loopback Hub intentionally knows only the three original clients.
"""

import argparse
import json
import shutil
import sqlite3
import subprocess
import tempfile
import time
import urllib.request
from contextlib import ExitStack, closing
from datetime import datetime, timedelta, timezone
from http.server import ThreadingHTTPServer
from pathlib import Path
from threading import Thread
from uuid import uuid4

from playwright.sync_api import expect, sync_playwright
from smoke_bridge import prepare_stub
from smoke_codex import Hub, snapshot
from smoke_desk import BIN, HOST, client_environment, port


ORIGINAL = {"myagents": "MyAgents", "dsh": "DSH", "codex": "Codex"}
# Intentionally reuse the UUID across two clients. A topic from one must
# never rename the other or change which resume command its dialog offers.
SHARED = str(uuid4())
OPEN_ID = "ses_" + uuid4().hex
DOUBAO_ID = "12345678900123456"
CLIENTS = {
    "Claude Code": ("核对季度采购清单", "部署公司主页", "claude --resume " + SHARED),
    "Gemini CLI": ("整理访谈纪要", "设计招聘海报", "gemini --resume " + SHARED),
    "OpenCode": ("编制销售报表", "起草旅行攻略", "opencode -s " + OPEN_ID),
    # Navigation in isolated previews falls back to the original title.
    "WorkBuddy": ("撰写行业周报", "整理招聘计划", "选题讨论"),
    "豆包工作": ("制作课程海报", "核对报销明细", "制作课程海报"),
}


class OldHub(Hub):
    def do_GET(self):
        if self.path != "/api/state":
            return super().do_GET()
        reply = dict(server=dict(demo=False, endpoint="fixture"),
                     agents=[dict(id=k, name=v) for k, v in ORIGINAL.items()],
                     tasks=[], inbox=[], projects=[], branches=[], task_events=[],
                     task_dependencies=[], memory_docs=[])
        data = json.dumps(reply).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


def append(path, event):
    # Exercise Windows exports with a single BOM and ordinary appended rows.
    with path.open("a", encoding="utf-8-sig" if not path.exists() else "utf-8") as log:
        log.write(json.dumps(event, ensure_ascii=False) + "\n")


def fixture(home):
    claude = home / ".claude/projects/-demo" / f"{SHARED}.jsonl"
    gemini = home / ".gemini/tmp/demo/chats" / f"session-2026-01-01T10-01-{SHARED[:8]}.jsonl"
    opencode = home / ".local/share/opencode/opencode.db"
    work = home / "自定义 WB"
    project = work / "projects/local" / f"{SHARED}.jsonl"
    # Another product, another profile. Do not assume the default user or drive.
    session = home / "local/DoubaoWork/User Data/Profile 2/.doubaowork/agent_mode/workspace/.sessions" / DOUBAO_ID
    assignment = session / "agents/m_local/system/assignment.md"
    for path in (claude, gemini, opencode, project, assignment):
        path.parent.mkdir(parents=True)
    for name, path in [
        ("Claude Code", ".claude/CLAUDE.md"),
        ("Gemini CLI", ".gemini/GEMINI.md"),
        ("OpenCode", ".config/opencode/AGENTS.md"),
        ("WorkBuddy", work / "MEMORY.md"),
        ("豆包工作", session / "memory/MEMORY.md"),
    ]:
        doc = home / path
        doc.parent.mkdir(parents=True, exist_ok=True)
        doc.write_text(f"# {name} 合成记忆\n每周核对交付物。\n", encoding="utf-8")

    start = datetime.now(timezone.utc) - timedelta(minutes=2)
    workspace = str(home / "demo")
    dsh = home / "离线目录/dsh profile/storages/session_projcache/sessions/session-demo.json"
    dsh.parent.mkdir(parents=True)
    append(dsh, dict(record=dict(
        identity=dict(cwd=workspace, createdAt=int(start.timestamp() * 1000)),
        rows=dict(title=dict(val="整理离线笔记"), sessionListMetadata=dict(val=dict(blank=False))))))
    (home / ".myagents").mkdir()
    append(home / ".myagents/sessions.json", [
        dict(id="a", title="本机账本", lastActiveAt=int(start.timestamp() * 1000)),
        dict(id="unreadable", lastActiveAt="invalid"),  # must not drop the valid row
    ])
    codex = home / ".codex"
    codex.mkdir()
    with closing(sqlite3.connect(codex / "state_8.sqlite")) as db:
        db.execute("CREATE TABLE threads(id TEXT PRIMARY KEY, name TEXT, updated_at_ms INTEGER, archived_at INTEGER)")
        db.executemany("INSERT INTO threads VALUES(?,?,?,?)", [
            (SHARED, "整理测试资料", int(start.timestamp() * 1000), None),
            (str(uuid4()), "已归档资料", int(start.timestamp() * 1000), 1)])
        db.commit()
    with closing(sqlite3.connect(work / "workbuddy.db")) as db:
        db.execute("CREATE TABLE sessions(id TEXT PRIMARY KEY,cwd TEXT,title TEXT,status TEXT,updated_at INTEGER)")
        db.execute("INSERT INTO sessions VALUES(?,?,?,?,?)",
                   (SHARED, workspace, "选题讨论", "completed", int(start.timestamp() * 1000)))
        db.commit()
    (work / "artifact-index").mkdir()
    report = home / "行业 周报.pdf"
    report.write_bytes(b"report")
    append(work / "artifact-index" / f"{SHARED}.json", dict(artifacts=[dict(uri=report.as_uri())]))
    poster = home / "课程海报.png"
    poster.write_bytes(b"poster")
    log = assignment.with_name("trajectory.jsonl")
    args = json.dumps(dict(artifacts=[dict(source=str(poster))]))
    append(log, dict(role="assistant", tool_calls=[dict(id="c1", function=dict(
               name="present_files", arguments=args))]))
    append(log, dict(role="tool", tool_call_id="c1", content="ok"))
    append(claude, dict(type="custom-title", sessionId=SHARED, customTitle="采购讨论"))
    append(gemini, dict(sessionId=SHARED, projectHash="demo", kind="main", startTime=start.isoformat()))
    (gemini.parent.parent / ".project_root").write_text(workspace, encoding="utf-8-sig")
    with closing(sqlite3.connect(opencode)) as db:
        db.executescript("""
            CREATE TABLE session_v2 (id TEXT PRIMARY KEY, title TEXT, directory TEXT,
                time_updated INTEGER, parent_id TEXT, time_archived INTEGER);
            CREATE TABLE session_message (id TEXT PRIMARY KEY, session_id TEXT, type TEXT,
                seq INTEGER, time_created INTEGER, data TEXT);
        """)
        db.execute("INSERT INTO session_v2 VALUES (?,?,?,?,NULL,NULL)",
                   (OPEN_ID, "经营讨论", workspace, int(start.timestamp() * 1000)))
        db.commit()

    def turn(seq):
        now = start + timedelta(seconds=seq)
        stamp = now.isoformat(timespec="milliseconds")

        def prompt(name):
            old, new, _ = CLIENTS[name]
            return (old, "新任务：" + new, "请继续")[seq]

        # A client upgrade may change the timestamp representation mid-log.
        at = (stamp, int(now.timestamp()), str(int(now.timestamp() * 1000)))[seq]
        append(claude, dict(type="user", cwd=workspace, sessionId=SHARED, timestamp=at,
                            message=dict(role="user", content=prompt("Claude Code"))))
        append(gemini, dict(type="user", id=str(uuid4()), timestamp=at,
                            content=[dict(text=prompt("Gemini CLI"))]))
        append(project, dict(type="message", sessionId=SHARED, role="user",
                             timestamp=at,
                             content=[dict(type="input_text",
                                text=f"<user_query>{prompt('WorkBuddy')}</user_query>")]))
        with assignment.open("a", encoding="utf-8") as f:
            f.write(f"## [{stamp}] 需求\n{prompt('豆包工作')}\n\n")
        with closing(sqlite3.connect(opencode)) as db:
            ms = int(now.timestamp() * 1000)
            db.execute("INSERT INTO session_message VALUES (?,?,?,?,?,?)",
                       (f"msg_{seq}", OPEN_ID, "user", seq, ms,
                        json.dumps(dict(text=prompt("OpenCode")), ensure_ascii=False)))
            db.execute("UPDATE session_v2 SET time_updated=?", (ms,))
            db.commit()

    turn(0)
    return turn


def exercise(page, url, home, turn):
    original = snapshot(home)
    page.goto(url)
    sidebar = page.locator(".sidebar")
    for name in [*ORIGINAL.values(), *CLIENTS]:
        button = sidebar.locator(".sources button").get_by_text(name, exact=True)
        expect(button).to_have_count(1)
        image = sidebar.locator(".sources").get_by_title(name, exact=True).locator("img.logo")
        expect(image).to_be_visible()
        image.evaluate("image => image.decode()")
    sidebar.get_by_title("全部会话", exact=True).click()
    for name, expected in zip(ORIGINAL.values(), ["本机账本", "整理离线笔记", "整理测试资料"]):
        expect(page.locator(".sessionRow").filter(has_text=name).locator(".rowTitle strong")).to_have_text(expected)
    expect(page.locator(".sessionRow")).to_have_count(8)
    expect(page.get_by_text("已归档资料", exact=True)).to_have_count(0)
    for name, (old, _, _) in CLIENTS.items():
        row = page.locator(".sessionRow").filter(has_text=name)
        expect(row.locator(".rowTitle strong")).to_have_text(old)
    assert snapshot(home) == original, "Reading the initial client profiles changed source files"
    print("PASS eight offline clients, redirected homes, mixed schemas and a minimal paired Hub")

    turn(1)
    turn(2)
    updated = snapshot(home)
    page.locator(".sync").click()
    for name, (old, new, command) in CLIENTS.items():
        row = page.locator(".sessionRow").filter(has_text=name)
        expect(row.locator(".rowTitle strong")).to_have_text(new)
        expect(row.locator(".sub")).to_contain_text("2 项任务")
        row.locator(".sMain").click()
        sheet = page.get_by_role("dialog")
        expect(sheet.locator(".linked .taskRow strong")).to_have_text([new, old])
        expect(sheet.locator(".latestTopic")).to_have_text("最近任务")
        # Open the older task: both jobs still belong to the same native session.
        sheet.locator(".linked .taskRow").last.click()
        expect(sheet.locator("code").filter(has_text=command).first).to_have_text(command)
        page.keyboard.press("Escape")
        expect(sheet.locator(".linked .taskRow")).to_have_count(2)
        page.keyboard.press("Escape")
        expect(sheet).to_have_count(0)
    print("PASS new topics, history, short follow-ups, original IDs and resume commands")

    # This preview deliberately lacks native privileges. Serve only this
    # disposable UI fixture to test policy choices, counts and confirmation.
    info = dict(policy=dict(auto_dedup=True, auto_prune=False, auto_scan=False, days=90, revision="r1"),
                stats=dict(deduplicated=3, shared=1, snapshots=5, bodies=4, stored_bytes=8192,
                           saved_bytes=2048, reusable_bytes=3145728), eligible=2, selection="test", removed=0)
    def policy(route):
        body = route.request.post_data_json
        if body["action"] == "save":
            info["policy"].update({k:body[k] for k in info["policy"]})
        elif body["action"] == "purge":
            assert body["confirmed"] and body["selection"] == info["selection"]
            info.update(removed=2, eligible=0)
        else:
            assert body["action"] == "query"
        route.fulfill(json=info)
    page.route("**/desk/memory-policy", policy)
    sidebar.get_by_title("记忆库", exact=True).click()
    settings = page.locator(".snapshotSettings")
    settings.locator("summary").click()
    expect(settings).to_contain_text("5 份快照保存了 4 份正文")
    expect(settings).to_contain_text("共占 8.0 KiB")
    expect(settings).to_contain_text("节省了 2.0 KiB")
    expect(settings).to_contain_text("3.0 MiB 可供新数据复用")
    expect(settings.get_by_label("自动清理连续重复的快照")).to_be_checked()
    expect(settings.get_by_label("自动清理过期的不同版本")).not_to_be_checked()
    settings.get_by_label("历史保留期").select_option("180")
    settings.get_by_text("保存设置", exact=True).click()
    settings.get_by_text("清理旧快照（2）", exact=True).click()
    settings.get_by_text("取消", exact=True).click()
    assert info["eligible"] == 2 and info["policy"]["days"] == 180
    settings.get_by_text("清理旧快照（2）", exact=True).click()
    settings.get_by_text("确认删除", exact=True).click()
    expect(settings.get_by_text("清理旧快照（0）", exact=True)).to_be_disabled()
    settings.locator("summary").click()
    print("PASS memory policy UI defaults, storage savings, cancellation and explicit cleanup")
    for name in CLIENTS:
        expect(page.locator(".docRow strong").filter(has_text=name + " 合成记忆")).to_have_count(1)
    assert snapshot(home) == updated, "Trellis modified source files or created SQLite sidecars"
    print("PASS dedicated client memory files and unchanged source profiles")

    sidebar.get_by_title("产物与清理", exact=True).click()
    for name in ("行业 周报.pdf", "课程海报.png"):
        expect(page.locator(".afEntry").filter(has_text=name)).to_have_count(1)
    assert snapshot(home) == updated
    print("PASS WorkBuddy and Doubao Work file references from private local indexes")

    sidebar.get_by_title("接入设置", exact=True).click()
    page.get_by_role("button", name="Claude Code 接入说明").click()
    dialog = page.get_by_role("dialog")
    expect(dialog.get_by_label("新 Agent 名称", exact=True)).to_be_visible()
    expect(dialog.get_by_role("button", name="注册 Agent", exact=True)).to_be_disabled()
    local_setup = dialog.locator(".clientSetup").filter(has_text="本地自动识别")
    for name, location in [("Claude Code", ".claude/projects"), ("Gemini CLI", ".gemini/tmp"),
                           ("OpenCode", "opencode.db"), ("WorkBuddy", "workbuddy.db"),
                           ("豆包工作", "DoubaoWork")]:
        button = dialog.get_by_role("button", name=name, exact=True)
        button.click()
        expect(button).to_have_attribute("aria-pressed", "true")
        expect(local_setup).to_contain_text(location)
        expect(dialog.get_by_text("复制私密 MCP 配置", exact=True)).to_have_count(0)
    page.keyboard.press("Escape")
    expect(dialog).to_have_count(0)
    for height in [760, 834, 920]:
        page.set_viewport_size(dict(width=1220, height=height))
        scroll = sidebar.locator(".navScroll")
        assert scroll.evaluate("n => n.scrollHeight <= n.clientHeight + 1"), height
    print("PASS local setup hints and eight visible sidebar entries")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin-dir", type=Path, default=BIN)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="trellis-clients-") as tmp, ExitStack() as stack:
        root = Path(tmp)
        home = root / "home"
        turn = fixture(home)
        # A standalone preview cannot discover the real Hub or a sibling hubd.exe.
        exe = root / "Trellis.exe"
        shutil.copy2(args.bin_dir / exe.name, exe)
        shutil.copy2(args.bin_dir / "WebView2Loader.dll", root)
        stub = stack.enter_context(ThreadingHTTPServer((HOST, 0), OldHub))
        prepare_stub(stub, root / "data")
        Thread(target=stub.serve_forever, daemon=True).start()
        stack.callback(stub.shutdown)
        ui = port()
        url = f"http://{HOST}:{ui}"
        env = client_environment(
            home, TRELLIS_DSH_HOME=home / "离线目录" / "dsh profile",
            GEMINI_CLI_HOME=home / ".gemini", TRELLIS_WORKBUDDY_HOME=home / "自定义 WB",
            OPENCODE_DB=home / ".local/share/opencode/opencode.db",
        )
        proc = subprocess.Popen(
            [exe, "--data-dir", root / "data", "--port", str(stub.server_port), "--preview", ui],
            cwd=root, env=env, creationflags=subprocess.CREATE_NO_WINDOW,
        )
        stack.callback(proc.wait, timeout=5)
        stack.callback(proc.terminate)
        opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
        for _ in range(100):
            if proc.poll() is not None:
                raise RuntimeError(f"Preview exited with {proc.returncode}")
            try:
                with opener.open(url, timeout=1):
                    break
            except OSError:
                time.sleep(.1)
        else:
            raise TimeoutError("Desktop preview did not start")
        pw = stack.enter_context(sync_playwright())
        browser = pw.chromium.launch(channel="msedge", headless=True, args=[
            "--disable-background-networking", "--no-proxy-server",
            "--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1",
        ])
        stack.callback(browser.close)
        page = browser.new_page(locale="zh-CN", service_workers="block")
        page.set_default_timeout(8000)
        exercise(page, url, home, turn)


if __name__ == "__main__":
    main()
