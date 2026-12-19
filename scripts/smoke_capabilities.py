"""Verify capability flows against a disposable desktop and demo Hub."""
import argparse
from contextlib import closing
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import sqlite3
import subprocess
import tempfile
import time
import urllib.request
from playwright.sync_api import expect, sync_playwright
from preview_focus import demo
from smoke_desk import BIN, HOST, port


def legacy_data(data):
    """The released 0.13 schema had no version, pool, or retention columns."""
    with closing(sqlite3.connect(data / "trellis.db")) as db:
        db.execute("""CREATE TABLE memory_docs (
            id TEXT PRIMARY KEY, source_id TEXT NOT NULL, workspace TEXT NOT NULL,
            rel_path TEXT NOT NULL, title TEXT NOT NULL, layer TEXT NOT NULL,
            topic TEXT NOT NULL, excerpt TEXT NOT NULL, content TEXT NOT NULL,
            sha256 TEXT NOT NULL, size_bytes INTEGER NOT NULL, snapshot_id TEXT NOT NULL,
            snapshot_label TEXT NOT NULL, captured_at TEXT NOT NULL,
            immutable INTEGER NOT NULL DEFAULT 1, tags_json TEXT NOT NULL DEFAULT '[]')""")
        for i, (workspace, body) in enumerate([("A","first"), ("A","first"), ("A","edit"),
                                               ("A","first"), ("B","first")]):
            stamp = f"2026-01-01T00:00:0{i}Z"
            db.execute("INSERT INTO memory_docs VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)", (
                f"legacy-{i}", "dsh", workspace, "note.md", "sample", "", "", "", body,
                hashlib.sha256(body.encode()).hexdigest(), len(body), f"s-{i}", str(i), stamp, 1, "[]"))
        db.commit()
    with closing(sqlite3.connect(data / "desk.db")) as db:
        db.execute("""CREATE TABLE review_observations(source TEXT NOT NULL,segment INTEGER NOT NULL,
                    body TEXT NOT NULL, PRIMARY KEY(source,segment))""")
        observation = {"source":"fixture","kind":"todo","text":"复核旧项目","workspace":str(data.parent)}
        db.execute("INSERT INTO review_observations VALUES('fixture',-1,?)",
                   (json.dumps([observation,observation]),))
        db.commit()


def verify_migration(data):
    with closing(sqlite3.connect(data / "trellis.db")) as db:
        assert db.execute("PRAGMA user_version").fetchone()[0] >= 5
        history = db.execute("SELECT id,workspace,content FROM memory_values ORDER BY rid").fetchall()
        assert history == [("legacy-1","A","first"), ("legacy-2","A","edit"),
                           ("legacy-3","A","first"), ("legacy-4","B","first")]
        assert db.execute("SELECT count(*) FROM memory_bodies").fetchone()[0] == 2
        assert db.execute("PRAGMA integrity_check").fetchall() == [("ok",)]
    with closing(sqlite3.connect(data / "desk.db")) as db:
        assert db.execute("PRAGMA user_version").fetchone()[0] >= 2
        entries = db.execute("SELECT body FROM review_records WHERE source='fixture'").fetchall()
        assert len(entries) == 1 and "workspace" not in json.loads(entries[0][0])
        assert db.execute("PRAGMA integrity_check").fetchall() == [("ok",)]
    print("PASS upgrade of old memory versions and duplicate review entries, integrity of both databases")


def verify_history(codex, data, scan):
    """Cover a public turn outside both the last 300 threads and the 2 MiB tail."""
    from datetime import datetime, timezone
    from uuid import uuid4
    from smoke_codex import append, snapshot, user

    day = datetime(2025, 1, 2, tzinfo=timezone.utc)
    folder = codex / "sessions" / day.strftime("%Y/%m/%d")
    folder.mkdir(parents=True, exist_ok=True)
    sid = str(uuid4())
    path = folder / f"rollout-2025-01-02T00-00-00-{sid}.jsonl"
    append(path, day, "old", user("生成星河预算报表"))
    # This placeholder is neither a conversation nor an allowed source of work.
    with path.open("a", encoding="utf-8") as stream:
        filler = json.dumps({"type":"response_item", "payload":{"text":"PRIVATE-FILLER" + "x"*110000}})
        for _ in range(21):
            stream.write(filler + "\n")
    append(path, day, "later", user("本次先不发布"))
    stamp = int(day.timestamp())
    with closing(sqlite3.connect(codex / "state_5.sqlite")) as db:
        db.execute("CREATE TABLE threads(id TEXT, title TEXT, cwd TEXT, updated_at INTEGER, rollout_path TEXT, archived INTEGER)")
        db.executemany("INSERT INTO threads VALUES (?,?,?,?,?,0)",
                       [(str(uuid4()), "近期记录", str(codex), stamp + i + 1, "") for i in range(300)])
        db.execute("INSERT INTO threads VALUES (?,?,?,?,?,0)", (sid, "星河项目", str(codex), stamp, str(path)))
        db.commit()
    original = snapshot(codex)

    def replay():
        scan()
        with closing(sqlite3.connect(data / "desk.db")) as db:
            position = db.execute("SELECT position FROM review_windows").fetchone()[0]
            sections = [json.loads(row[0]) for row in db.execute(
                "SELECT body FROM review_records WHERE segment>=0 ORDER BY source,segment,ordinal")]
            observed = [x for x in sections if x.get("session") == sid]
            assert all("workspace" not in item for item in observed)
            assert all(item.get("workspace_ref") for item in observed)
            coverage = json.loads(db.execute("SELECT body FROM review_checkpoint").fetchone()[0])["coverage"]
            assert "PRIVATE-FILLER" not in json.dumps(sections)
            assert 0 <= coverage["body_budget_mib"] <= 24
        return position, observed, coverage["windows"]

    my = codex.parent / ".myagents"
    bodies = my / "sessions-v2"
    bodies.mkdir(parents=True)
    direct, system = str(uuid4()), str(uuid4())
    index = [{"id": direct, "createdAt": "2025-01-02T00:00:00Z"},
             {"id": system, "createdAt": "2025-01-02T00:00:00Z", "origin":{"kind":"automation"}}]
    (my / "sessions.json").write_text(json.dumps(index), encoding="utf-8")

    def save_body(key):
        message = {"id":"u", "role":"user", "metadata":{"source":"desktop"}, "content":"本项目需要长期维护"}
        batch = {"batch":{"operations":[{"kind":"message-create","message":message}]}}
        (bodies / (key + ".jsonl")).write_text(json.dumps(batch, ensure_ascii=False)+"\n", encoding="utf-8")

    def summary_counts():
        with closing(sqlite3.connect(data / "desk.db")) as db:
            checkpoint = json.loads(db.execute("SELECT body FROM review_checkpoint").fetchone()[0])
            coverage = checkpoint["coverage"]
            # Other sessions are still being paged in. Check the restored
            # session itself, independent of the changing aggregate.
            source = json.dumps(["session", "myagents", direct], separators=(",", ":"))
            cursor = checkpoint["sources"][source]
            assert cursor["indexed"]
            return coverage["summary_restricted"], coverage["summary_missing"], cursor.get("partial", False)

    save_body(system)
    pos, tail, count = replay()
    initial = summary_counts()
    assert initial == (1, 1, True), initial
    save_body(direct)
    restored = snapshot(my)
    assert pos > 0 and count == 1 and {e["kind"] for e in tail} == {"decision"}
    pos, all_parts, count = replay()
    assert not pos and count == 1
    after = summary_counts()
    assert after == (1, 0, False), (initial, after)
    assert sorted(e["kind"] for e in all_parts) == ["decision","request"]
    assert all(e.get("historical") and e["at"].startswith("2025-01-02") for e in all_parts)
    assert replay() == (0, all_parts, 0)
    assert snapshot(codex) == original and snapshot(my) == restored
    print("PASS MyAgents restricted sessions, missing local body and restoration without a timestamp change")
    print("PASS 301 threads, 2 MiB boundary, restart, unchanged source skip, private filtering")

    def advance():
        with closing(sqlite3.connect(codex / "state_5.sqlite")) as db:
            db.execute("UPDATE threads SET updated_at=updated_at+1 WHERE id=?", (sid,))
            db.commit()
        return snapshot(codex)

    old_size = path.stat().st_size
    append(path, day.replace(minute=1), "more", user("恢复发布"))
    grown = advance()
    pos, extended, count = replay()
    assert pos == 0 and count == 1 and len(extended) == len(all_parts)+1, (pos, count, len(extended))
    assert all(e in extended for e in all_parts)
    assert any(e["sequence"] >= old_size and "恢复发布" in e["text"] for e in extended)
    assert replay() == (0, extended, 0) and snapshot(codex) == grown

    # An edited anchor forces a new scan, even if the file also grew.
    original_title = "星河预算报表".encode()
    revised_title = "星河进度报表".encode()
    assert original_title in path.read_bytes()
    path.write_bytes(path.read_bytes().replace(original_title, revised_title))
    append(path, day.replace(minute=2), "edit", user("暂停发布"))
    edited = advance()
    pos, _, count = replay()
    assert pos > 0 and count == 1
    pos, replaced, count = replay()
    assert not pos and count == 1 and len(replaced) == 4
    evidence = json.dumps(replaced, ensure_ascii=False)
    assert "星河进度报表" in evidence and "星河预算报表" not in evidence
    assert snapshot(codex) == edited and snapshot(my) == restored
    print("PASS append-only review, stable older steps, fallback for changed content and read-only profiles")
    # A long growing thread must not jump back to its tail on every tick.
    def mark():
        with closing(sqlite3.connect(data / "desk.db")) as db:
            return db.execute("SELECT size FROM review_boundaries").fetchone()[0]

    cursor = mark()
    for turn in (3, 4):
        with path.open("a", encoding="utf-8") as stream:
            for _ in range(21):
                stream.write(filler + "\n")
        append(path, day.replace(minute=turn), f"advance-{turn}", user(f"补查第{turn}轮交付清单"))
        grown = advance()
        pos, _, count = replay()
        assert pos == 0 and count == 1 and cursor < mark() <= cursor + 2 * 1024 * 1024
        cursor = mark()
    pos, extended, count = replay()
    assert pos == 0 and count == 1 and mark() == path.stat().st_size
    assert all(any(f"补查第{t}轮" in item["text"] for item in extended) for t in (3,4)), extended
    assert replay() == (0, extended, 0) and snapshot(codex) == grown
    print("PASS continuous multi-window growth advances a bounded prefix without losing earlier work")


def verify_snapshot_policy(codex, data, scan):
    """Only the isolated profile and disposable SQLite databases of this test."""
    notice = codex / "memories" / "sample.md"
    originals = notice.read_bytes()
    database = data / "trellis.db"
    with closing(sqlite3.connect(database)) as db:
        assert db.execute("SELECT count(*) FROM memory_docs WHERE source_id='codex'").fetchone()[0] == 0
        policy = dict(auto_scan=True, auto_prune=False, auto_dedup=True, days=90, revision="test")
        db.execute("INSERT INTO settings VALUES('memory.policy',?)", (json.dumps(policy),))
        db.commit()
    workspace = data.parent / "test-project"
    workspace.mkdir()
    config = data / "review-roots.json"
    config.write_text("{", encoding="utf-8")
    scan()
    with closing(sqlite3.connect(data / "desk.db")) as db:
        body = json.loads(db.execute("SELECT body FROM review_checkpoint").fetchone()[0])
        assert body["coverage"]["unreadable"] >= 1 and body["sweep"]
    def scans():
        with closing(sqlite3.connect(database)) as db:
            return db.execute("SELECT COUNT(*) FROM events WHERE kind='memory.scan'").fetchone()[0]
    before = scans()
    scan()
    assert scans() == before, "one broken source must not trigger a full Hub scan on each tick"
    config.write_text(json.dumps([dict(path=str(workspace), agent="myagents")]), encoding="utf-8")
    def refresh(n):
        # A newly tracked source requests an automatic memory scan.
        folder = workspace / "memory"
        folder.mkdir(exist_ok=True)
        (folder / (str(n) + ".md")).write_text("# 合成测试记录", encoding="utf-8")
        scan()
    refresh(1)
    refresh(2)
    with closing(sqlite3.connect(database)) as db:
        docs = db.execute("SELECT content FROM memory_values WHERE source_id='codex'").fetchall()
        assert len(docs) == 1 and "保留本行" in docs[0][0] and "已隐藏" in docs[0][0]
        assert "PRIVATE" not in str(docs)
        assert "PRIVATE" not in str(db.execute("SELECT content FROM memory_bodies").fetchall())
    assert notice.read_bytes() == originals
    print("PASS default-off collection, partial review, opted-in redaction, unchanged content reuse and source preservation")


def verify_review(bin_dir):
    """Run the release binaries in normal mode with an isolated synthetic home."""
    with tempfile.TemporaryDirectory(prefix="trellis-inventory-") as tmp:
        root = Path(tmp)
        for name in ("Trellis.exe", "WebView2Loader.dll", "hubd.exe"):
            shutil.copyfile(bin_dir / name, root / name)
        home, data = root / "profile", root / "data"
        codex = home / ".codex"
        skill = home / ".agents/skills/report/SKILL.md"
        skill.parent.mkdir(parents=True)
        skill.write_text("---\nname: report\ndescription: 编写报表\nversion: 1.0\n---\nPRIVATE-BODY", encoding="utf-8")
        codex.mkdir()
        (codex / "memories").mkdir()
        (codex / "memories" / "sample.md").write_text(
            "# 合成样本\n密码=PRIVATE-TEST\n保留本行\n", encoding="utf-8")
        conf = codex / "config.toml"
        conf.write_text('[mcp_servers.demo]\nenabled = true\nargs = ["PRIVATE-ARGS"]\n', encoding="utf-8")
        data.mkdir()
        legacy_data(data)
        events = data / "capability-events/codex.json"
        events.parent.mkdir()
        events.write_text(json.dumps({"agent":"codex", "events":[dict(
            id="abc", name="report", kind="skill", action="ok", session="session1",
            at="2025-04-01T12:00:00Z", output="PRIVATE-OUTPUT")]}), encoding="utf-8")
        number = port()
        env = dict(os.environ, USERPROFILE=str(home), HOME=str(home), LOCALAPPDATA=tmp, APPDATA=tmp,
                   TRELLIS_WORKBUDDY_HOME=str(home / ".workbuddy"), TRELLIS_DOUBAO_HOME=str(home / ".doubao"),
                   CODEX_HOME=str(codex), MYAGENTS_HOME=str(home / ".myagents"),
                   CLAUDE_CONFIG_DIR=str(home / ".claude"), GEMINI_CLI_HOME=str(home),
                   XDG_DATA_HOME=str(home / ".local/share"), XDG_CONFIG_HOME=str(home / ".config"),
                   OPENCODE_DB=str(home / "opencode.db"), TRELLIS_DATA_DIR=str(data))
        args = ["--port", number, "--data-dir", data]
        settings = dict(cwd=root, env=env, creationflags=subprocess.CREATE_NO_WINDOW)
        proc = subprocess.Popen([root / "hubd.exe", *args], **settings)

        def scan():
            before = [p.read_bytes() for p in (skill, conf, events)]
            subprocess.run([root / "Trellis.exe", "--review-once", *args], timeout=30,
                           check=True, **settings)
            assert [p.read_bytes() for p in (skill, conf, events)] == before
            with closing(sqlite3.connect(data / "desk.db")) as db:
                rows = {k.split(":")[0]: json.loads(raw) for k,raw in db.execute(
                    "SELECT source,snapshot FROM capability_state WHERE json_extract(snapshot,'$.agent')='codex'")}
                assert "PRIVATE-" not in json.dumps(rows)
                return rows

        try:
            client = urllib.request.build_opener(urllib.request.ProxyHandler({}))
            for _ in range(100):
                if proc.poll() is not None:
                    raise RuntimeError("Isolated Hub could not start")
                try:
                    with client.open(f"http://{HOST}:{number}/api/health", timeout=1) as r:
                        assert json.load(r)["demo"] is False
                    break
                except OSError:
                    time.sleep(0.1)
            else:
                raise RuntimeError("Timed out waiting for isolated Hub")
            initial = scan()
            verify_migration(data)
            assert len(initial["report"]["events"]) == 1
            assert {r["name"] for r in initial["inventory"]["items"]} == {"report","demo"}
            conf.write_text("invalid = [",encoding="utf-8")
            events.write_text("{", encoding="utf-8")
            failed = scan()
            for source in ("inventory","report"):
                assert failed[source]["error"] and failed[source]["at"] == initial[source]["at"]
                assert failed[source]["cursors"] == initial[source]["cursors"]
            conf.write_text('[[skills.config]]\nname="report"\nenabled=false\n',encoding="utf-8")
            events.write_text('{"agent":"codex","events":[]}',encoding="utf-8")
            recovered = scan()
            assert not recovered["inventory"]["error"] and not recovered["report"]["error"]
            assert recovered["inventory"]["items"][0]["mode"] == "disabled"
            assert not recovered["report"]["events"]
            verify_history(codex, data, scan)
            verify_snapshot_policy(codex, data, scan)
            print("PASS isolated review, malformed client config, independent cursors, recovery and read-only files")
        finally:
            if proc.poll() is None:
                proc.terminate()
            proc.wait(timeout=8)


def exercise(page, shots):
    errors = []
    page.on("pageerror", lambda err: errors.append(str(err)))
    dialog = page.get_by_role("dialog")

    def go(label):
        page.locator(".sidebar").get_by_title(label, exact=True).click()

    def close():
        dialog.get_by_title("关闭", exact=True).click()

    def capture(name):
        if shots:
            shots.mkdir(exist_ok=True, parents=True)
            page.screenshot(path=shots / (name + ".png"), animations="disabled")

    def button(name):
        return page.get_by_role("button", name=name, exact=True)

    go("技能与插件")
    rows = page.locator(".capRow:not(.capHeader)")
    expect(rows).to_have_count(5)
    expect(page.locator(".capCounts")).to_contain_text("需要复核2")
    capture("inventory")
    for width in [1000, 810, 1210]:
        page.set_viewport_size(dict(width=width, height=820))
        assert page.locator(".capList").evaluate("el=>el.scrollWidth<=el.clientWidth+1")
        assert rows.first.locator("select").evaluate("el=>el.clientWidth>=56")
    page.locator(".capCount.review").click()
    expect(rows).to_have_count(2)
    rows.first.locator(".capItem").click()
    expect(dialog).to_contain_text("入口不同")
    expect(dialog).to_contain_text("不会打开真实客户端")
    capture("compare")
    dialog.get_by_text("忽略本次提示", exact=True).click()
    expect(dialog).to_contain_text("恢复本次提示")
    close()
    expect(rows).to_have_count(1)
    page.locator(".capCount.main").click()
    page.get_by_placeholder("按用途、名称、别名或来源找能力").fill("做表格")
    expect(rows).to_have_count(2)
    rows.filter(has_text="季度报表").locator(".capItem").click()
    button("固定保留").click()
    expect(dialog).to_contain_text("取消保留")
    dialog.get_by_label("本机用途别名").fill("费用归集")
    button("保存别名").click()
    expect(page.locator(".toast")).to_contain_text("已更新本机偏好")
    close()
    page.reload()
    go("技能与插件")
    page.get_by_placeholder("按用途、名称、别名或来源找能力").fill("费用归集")
    expect(rows).to_have_count(1)
    rows.first.locator(".capItem").click()
    expect(dialog).to_contain_text("取消保留")
    dialog.get_by_label("能力复核日期").fill("2024-01-01")
    expect(page.locator(".toast")).to_contain_text("已更新本机偏好")
    close()
    go("待处理")
    button("能力复核").click()
    page.locator(".signalRow").filter(has_text="季度报表").get_by_text("季度报表").first.click()
    expect(dialog).to_contain_text("复核到期")
    close()
    go("技能与插件")
    button("读取来源").click()
    expect(page.locator(".capSettings")).to_contain_text("读取范围")
    expect(page.locator(".capSettings").get_by_text("关联并盘点")).to_have_count(0)
    button("处理记录").click()
    expect(page.locator(".capSettings")).to_contain_text("还没有处理记录")
    button("能力清单").click()
    report = rows.filter(has_text="季度报表")
    report.get_by_label("季度报表处理方式").select_option("optimize")
    report.get_by_role("button",name="交给 Codex 优化").click()
    expect(report).to_contain_text("待接手 · 优化")
    report.locator(".capProgress").click()
    expect(dialog).to_contain_text("已加入原 Agent 的队列")
    capture("order")
    close()
    page.reload()
    go("技能与插件")
    page.get_by_role("button",name=re.compile("^处理记录")).click()
    history = page.locator(".capTicket")
    expect(history).to_have_count(1)
    expect(history).to_contain_text("待接手")
    history.get_by_text("已在原端处理",exact=True).click()
    history.get_by_text("确认验收",exact=True).click()
    expect(history).to_contain_text("已验收")
    history.get_by_text("请原端恢复").click()
    expect(history).to_have_count(2)
    current = history.filter(has_text="待接手")
    expect(current).to_contain_text("Codex · 恢复")
    current.get_by_text("撤回",exact=True).click()
    current.get_by_text("确认撤回",exact=True).click()
    expect(history.filter(has_text="已撤回")).to_have_count(1)
    button("上下文影响").click()
    expect(page.locator(".capImpact")).to_contain_text("字符数")
    page.get_by_label("对比会话", exact=True).select_option(index=1)
    expect(page.locator(".capImpact")).to_contain_text("开场清单差异")
    expect(page.locator(".capImpact")).to_contain_text("报表服务")
    capture("impact")
    button("能力清单").click()
    page.get_by_placeholder("按用途、名称、别名或来源找能力").fill("成本归集")
    page.locator(".capAlias summary").click()
    page.get_by_label("别名对应的能力").select_option("demo-budget")
    button("保存这个叫法").click()
    expect(rows).to_have_count(1)
    expect(rows).to_contain_text("季度报表")
    go("管理助手")
    box = page.get_by_label("询问管理助手")
    box.fill("哪些技能有同名版本？")
    box.press("Enter")
    expect(page.locator(".managerReply").last).to_contain_text("公文排版")
    page.locator(".evidenceMain").filter(has_text="公文排版").first.click()
    expect(dialog).to_have_accessible_name("能力详情")
    close()
    go("待处理")
    page.locator(".signalRow").filter(has_text="复核季度预算").get_by_text("接续简报").click()
    button("交接工单").click()
    target = dialog.get_by_label("目标 Agent", exact=True)
    target.select_option("codex")
    draft = dialog.get_by_label("工单内容", exact=True)
    expect(draft).not_to_have_value(re.compile("可选能力"))
    dialog.get_by_label("工单附带能力").select_option("demo-budget")
    expect(draft).to_have_value(re.compile("可选能力.*季度报表"))
    target.select_option("myagents")
    expect(draft).not_to_have_value(re.compile("可选能力"))
    close()
    assert not errors, errors
    print("PASS inventory, filters, persistence, alerts, local assistant, scoped handoff, maintenance orders, restore, withdrawal and demo isolation")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin-dir", type=Path, default=BIN)
    parser.add_argument("--shots", type=Path)
    args = parser.parse_args()
    verify_review(args.bin_dir)
    with demo(args.bin_dir) as (_, url), sync_playwright() as pw:
        browser = pw.chromium.launch(channel="msedge", headless=True)
        page = browser.new_page(viewport={"width": 1300, "height": 850})
        page.set_default_timeout(6000)
        page.goto(url)
        exercise(page, args.shots)
        browser.close()


if __name__ == "__main__":
    main()
