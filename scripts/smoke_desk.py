"""Run after scripts/build-desk.ps1. Requires Python Playwright and Edge.

python scripts/smoke_desk.py [--bin-dir path/to/binaries]
Only the isolated demo database is used. A failed assertion is fatal.
"""

import argparse
from contextlib import ExitStack, contextmanager
import json
import os
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import tempfile
import time
import urllib.request

ROOT = Path(__file__).resolve().parents[1]
BIN = ROOT / "Trellis"
HOST = "127.0.0.1"


def client_environment(home: Path, **overrides):
    """Prevent an inherited client override from pointing a test at a real profile."""
    env = {key: val for key, val in os.environ.items() if not key.startswith("TRELLIS_")}
    env.update(
        USERPROFILE=home, HOME=home, APPDATA=home / "roaming", LOCALAPPDATA=home / "local",
        MYAGENTS_HOME=home / ".myagents", CODEX_HOME=home / ".codex",
        TRELLIS_DSH_HOME=home / ".dsh", TRELLIS_WORKBUDDY_HOME=home / ".workbuddy",
        CLAUDE_CONFIG_DIR=home / ".claude", GEMINI_CLI_HOME=home,
        XDG_DATA_HOME=home / ".local/share", XDG_CONFIG_HOME=home / ".config",
        OPENCODE_DB="opencode.db",
    )
    env.update(overrides)
    return {key: str(value) for key, value in env.items()}


def port():
    with socket.socket() as sock:
        sock.bind((HOST, 0))
        return str(sock.getsockname()[1])


@contextmanager
def service(folder, name, number, *args, admin=False):
    proc = subprocess.Popen(
        [folder / name, "--demo", "--data-dir", folder, *args],
        cwd=folder, creationflags=subprocess.CREATE_NO_WINDOW,
        stdout=subprocess.DEVNULL,
    )
    try:
        url = f"http://{HOST}:{number}"
        hub = name == "hubd.exe"
        opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
        deadline = time.monotonic() + 15
        while proc.poll() is None and time.monotonic() < deadline:
            try:
                with opener.open(url + ("/api/health" if hub else "/"), timeout=1) as r:
                    if hub and json.load(r).get("demo") is not True:
                        raise RuntimeError("Refusing to use a non-demo Hub")
                    break
            except OSError:
                time.sleep(0.1)
        else:
            raise RuntimeError(f"{name} failed to start on {number}, exit={proc.poll()}")
        if hub and admin:
            from smoke_bridge import DemoHub
            yield DemoHub(folder, number, proc)
        else:
            yield url
    finally:
        if proc.poll() is None:
            proc.terminate()
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait(timeout=5)


def feed(folder, agent, state, *args):
    subprocess.run([
        sys.executable, ROOT / "scripts" / "trellis_feed.py", "--demo",
        "--data-dir", folder, "--agent", agent, "--session", "same-id",
        "--state", state, *args,
    ], check=True, cwd=folder, timeout=10, stdout=subprocess.DEVNULL)


def exercise(page, folder, screenshots=False):
    from playwright.sync_api import expect

    a, b = "月报撰写", "月报复核"
    note, task = "报表口径", "汇总当月数据"
    dialog = page.get_by_role("dialog")

    def go(title):
        page.locator(".sidebar").get_by_title(title, exact=True).click()

    def click(label):
        dialog.get_by_role("button", name=label, exact=True).click()

    def close():
        dialog.get_by_title("关闭", exact=True).click()
        expect(dialog).to_have_count(0)

    def row(css, title):
        return page.locator(css).filter(has_text=title)

    def search(query):
        page.keyboard.press("Control+k")
        dialog.locator(".global input").fill(query)

    expect(page.locator(".brand")).to_contain_text("演示")
    expect(page.locator(".agentCard")).to_have_count(3)
    # The highlighted signal must drop out of the rail and return when
    # cycling. Keep the full inbox count in the navigation.
    next_up = page.locator("main > .nextUp")
    primary = next_up.locator(".nextTitle").inner_text()
    other = page.locator(".rail .attention .alertRow")
    expect(other.filter(has_text=primary)).to_have_count(0)
    next_up.get_by_text("换一项", exact=True).click()
    second = next_up.locator(".nextTitle").inner_text()
    assert second != primary
    expect(other.filter(has_text=second)).to_have_count(0)
    expect(other.filter(has_text=primary)).to_have_count(1)
    page.reload()
    expect(next_up.locator(".nextTitle")).to_have_text(primary)
    print("PASS one current suggestion and distinct remaining attention items")
    if screenshots:
        def capture(name):
            page.screenshot(path=ROOT / "docs/screenshots" / ("desk-"+name+".png"), animations="disabled")
        capture("overview")
        go("任务看板")
        expect(page.locator(".lane .card").first).to_be_visible()
        capture("board")
    go("记忆库")
    page.locator(".docRow").first.click()
    if screenshots:
        expect(dialog.locator(".bodyText")).to_be_visible()
        capture("memory")
    click("版本历史")
    expect(dialog.get_by_label("历史版本")).to_be_visible()
    click("收起历史")
    close()
    print("PASS demo isolation, source history")

    # Same session and memory IDs in different agents must stay independent.
    for agent, name, title, state in [
        ("writer", "撰稿员", a, "waiting"), ("checker", "审稿员", b, "active")
    ]:
        feed(folder, agent, state, "--name", name, "--title", title,
             "--detail", "核对日期", "--memory-id", "m1",
             "--memory-title", title + "要求", "--memory", name + "的工作要求")
    page.locator(".sync").click()
    go("工作总览")
    checker = page.locator(".ac-checker .agentRunning")
    expect(checker).to_have_text("执行中 1")
    expect(page.locator(".ac-writer .agentRunning")).to_have_text("执行中 0")
    expect(page.locator(".agentRunning")).to_have_count(page.locator(".agentCard").count())
    checker.click()
    expect(page.get_by_label("选择 Agent", exact=True)).to_have_value("checker")
    expect(page.get_by_label("会话状态", exact=True)).to_have_value("active")
    expect(page.locator(".mainBox .sessionRow")).to_have_count(1)
    expect(page.locator(".mainBox .sessionRow")).to_contain_text(b)
    feed(folder, "checker", "done")
    page.locator(".sync").click()
    expect(page.get_by_text("暂无会话报告执行中", exact=True)).to_be_visible()
    go("工作总览")
    expect(checker).to_have_text("执行中 0")
    checker.click()
    expect(page.get_by_text("暂无会话报告执行中", exact=True)).to_be_visible()
    go("工作总览")
    page.locator(".ac-checker h2 button").click()
    expect(page.get_by_label("会话状态", exact=True)).to_have_value("all")
    expect(page.locator(".mainBox .sessionRow")).to_contain_text(b)
    go("工作总览")
    feed(folder, "checker", "active", "--detail", "核对日期")
    page.locator(".sync").click()
    expect(checker).to_have_text("执行中 1")
    print("PASS active session counts, scoped navigation, refresh, empty state and reset")
    go("待处理")
    alert = row(".alertRow", a)
    expect(alert).to_contain_text("待回复")
    expect(row(".alertRow", b)).to_have_count(0)
    alert.click()
    click("关注")
    expect(dialog.locator(".marked")).to_be_visible()
    click("已看过，移出待处理")
    expect(alert).to_have_count(0)
    close()
    page.reload()
    go("待处理")
    expect(alert).to_have_count(0)
    feed(folder, "writer", "failed", "--detail", "日期格式错误")
    page.locator(".sync").click()
    expect(alert).to_contain_text("执行失败")
    expect(alert).to_contain_text("日期格式错误")
    alert.click()
    expect(dialog.locator(".docRow")).to_have_count(1)
    expect(dialog.locator(".docRow")).to_contain_text(a + "要求")
    print("PASS feed updates, alerts, acknowledgement, follow")

    click("写记忆")
    dialog.locator('[name="title"]').fill(note)
    dialog.locator('[name="content"]').fill("使用旧口径")
    click("保存记忆")
    row(".sheet .docRow", note).click()
    expect(dialog.locator(".bodyText")).to_have_text("使用旧口径")
    click("编辑")
    dialog.locator('[name="content"]').fill("采用自然月统计")
    click("保存记忆")
    expect(dialog.locator(".bodyText")).to_have_text("采用自然月统计")
    dialog.get_by_title("返回").click()
    click("新建")
    expect(dialog.locator(".chosen")).to_contain_text(a)
    dialog.locator('[name="title"]').fill(task)
    dialog.locator('[name="status"]').select_option("doing")
    click("创建任务")
    row(".sheet .taskRow", task).click()
    expect(dialog.locator(".state").first).to_have_text("进行中")
    click("移至待验收")
    expect(dialog.locator(".state").first).to_have_text("待验收")
    expect(dialog.locator(".event").first).to_be_visible()
    close()
    expect(row(".alertRow", task)).to_contain_text("待验收")
    print("PASS create and edit session note, create and move linked task")

    go("全部会话")
    row(".sMain", b).click()
    expect(dialog.locator(".marked, .taskRow")).to_have_count(0)
    expect(dialog.locator(".docRow")).to_have_count(1)
    expect(dialog.locator(".docRow")).to_contain_text(b + "要求")
    click("关联已有")
    dialog.get_by_placeholder("搜索已有任务").fill(task)
    dialog.locator(".option").click()
    expect(dialog.locator(".taskRow")).to_contain_text(task)
    close()
    feed(folder, "writer", "done")
    page.reload()
    go("全部会话")
    page.get_by_role("button", name="已关注", exact=True).click()
    expect(page.locator(".sMain")).to_have_count(1)
    expect(page.locator(".sMain")).to_contain_text(a)
    expect(page.locator(".sMain .state")).to_have_text("本轮结束")
    go("待处理")
    expect(alert).to_contain_text("本轮结束")
    alert.click()
    click("已看过，移出待处理")
    expect(alert).to_have_count(0)
    close()
    row(".alertRow", task).click()
    expect(dialog.locator(".option")).to_have_count(2)
    click("确认完成")
    expect(dialog.locator(".progress")).to_have_text("100%")
    close()
    expect(row(".alertRow", task)).to_have_count(0)
    go("任务看板")
    expect(row(".lane.done .card", task)).to_be_visible()
    print("PASS cross-agent isolation, linking, persisted review, completion")

    # Moving a Hub task back to todo would clear its assignee and progress.
    # Both the picker and the drag handle must retain the same confirmation.
    hub_card = row(".lane.done .card", task)
    hub_status = hub_card.locator("select.taskStatusSelect")
    for method in ("picker", "drag"):
        if method == "picker":
            hub_status.select_option("todo")
        else:
            hub_card.locator(".cardGrip").drag_to(page.locator(".lane.todo .laneTitle"))
        expect(dialog).to_have_accessible_name("任务详情")
        expect(dialog.get_by_role("button", name="确认移至待办", exact=True)).to_be_visible()
        click("取消")
        expect(dialog.locator(".confirm")).to_have_count(0)
        expect(dialog.locator(".progress")).to_have_text("100%")
        close()
        expect(hub_status).to_have_value("done")
        expect(row(".lane.todo .card", task)).to_have_count(0)
    hub_status.select_option("doing")
    reopened = row(".lane.doing .card", task)
    expect(reopened).to_have_count(1)
    expect(dialog).to_have_count(0)
    expect(page.locator(".toast button")).to_have_count(0)
    reopened.locator("select.taskStatusSelect").select_option("done")
    expect(hub_status).to_have_value("done")
    print("PASS board picker and drag preserve Hub confirmation and cancellation")

    search(task)
    expect(dialog.locator(".results .option")).to_have_count(3)
    page.keyboard.press("Escape")
    search("自然月统计")
    expect(dialog.locator(".results .option")).to_have_count(1)
    page.keyboard.press("Enter")
    expect(dialog.locator(".bodyText")).to_have_text("采用自然月统计")
    dialog.get_by_title("删除手写记忆").click()
    click("确认删除")
    expect(dialog.locator(".global")).to_be_visible()
    page.reload()
    go("记忆库")
    search("自然月统计")
    expect(dialog.get_by_text("没有找到相关内容")).to_be_visible()
    print("PASS global search, session note deletion and reload")
    page.keyboard.press("Escape")
    go("全部会话")
    row(".sMain", b).click()
    dialog.get_by_title("解除本地关联").click()
    expect(dialog.locator(".taskRow")).to_have_count(0)
    close()
    go("任务看板")
    row(".lane.done .card", task).locator(".cardLinks").get_by_text("详情",exact=True).click()
    expect(dialog.locator(".option")).to_have_count(1)
    expect(dialog.locator(".option")).to_contain_text(a)
    close()
    print("PASS unlink one session without removing another")

    go("待处理")
    page.get_by_role("button", name="Agent 建议", exact=True).click()
    titles = {}
    for kind, action in [("记忆建议", "采纳到记忆库"), ("任务建议", "采纳为任务"),
                         ("进度反馈", "确认收到")]:
        item = row(".alertRow", kind).first
        titles[kind] = item.locator("strong").inner_text()
        item.click()
        click(action)
        expect(row(".alertRow", titles[kind])).to_have_count(0)
    go("任务看板")
    expect(row(".lane.todo .card", titles["任务建议"])).to_be_visible()
    go("记忆库")
    expect(row(".docRow", titles["记忆建议"])).to_be_visible()
    print("PASS accept Agent memory and task suggestions, acknowledge progress")

    # Report two independent tasks from the same session. A later report
    # updates one ID in place, without marking its siblings complete.
    first, second = "核实季度销售数据", "整理季度对账附件"
    feed(folder, "checker", "active", "--task-id", "audit",
         "--task-title", first, "--task-status", "doing")
    feed(folder, "checker", "active", "--task-id", "files",
         "--task-title", second, "--task-status", "todo", "--task-blocked",
         "--memory-id", "shared", "--memory-title", "本会话通用要求",
         "--memory", "审稿员的工作要求 · 各项交付都要注明依据")
    page.locator(".sync").click()
    go("任务看板")
    expect(row(".lane.doing .card.fromSession", first)).to_be_visible()
    expect(row(".lane.todo .card.fromSession", second)).to_contain_text("已阻塞")
    feed(folder, "checker", "active", "--task-id", "audit", "--task-status", "done")
    page.locator(".sync").click()
    expect(row(".lane.done .card.fromSession", first)).to_be_visible()
    expect(row(".lane.todo .card.fromSession", second)).to_contain_text("已阻塞")
    feed(folder, "checker", "active", "--task-id", "files",
         "--task-status", "doing", "--task-blocked", "false")
    page.locator(".sync").click()
    expect(row(".lane.doing .card.fromSession", second)).to_be_visible()
    expect(row(".lane.doing .card.fromSession", second)).not_to_contain_text("已阻塞")
    go("继续工作")
    expect(row(".resumeGrid .resumeTitle", first)).to_have_count(0)
    expect(row(".resumeGrid .resumeTitle", second)).to_have_count(1)
    go("任务看板")
    card = row(".card.fromSession", second)
    expect(card).to_have_count(1)
    expect(row(".card.fromSession", first)).to_have_count(1)
    print("PASS multiple reported tasks, per-ID updates and unblocking")

    # The demo locator must lead back to the reporting session in Trellis.
    # No native client is opened, even with identical IDs across agents.
    card.locator(".cardBody").click()
    expect(dialog).to_have_accessible_name("定位原会话")
    expect(dialog).to_contain_text("演示模式不会打开本机客户端")
    expect(dialog.locator("code")).to_have_text("same-id")
    click("会话详情")
    expect(dialog).to_have_accessible_name("会话详情")
    expect(dialog).to_contain_text(b)
    expect(row(".sheet .taskRow", first)).to_be_visible()
    expect(row(".sheet .taskRow", second)).to_be_visible()
    row(".sheet .linked", second).locator(".dispatchBtn").click()
    expect(dialog).to_have_accessible_name("交接工单")
    assert second in dialog.get_by_label("工单内容", exact=True).input_value()
    dialog.get_by_title("返回", exact=True).click()
    dialog.locator(".line .dispatchBtn").first.click()
    row(".dispatchSelect .option", first).click()
    assert first in dialog.get_by_label("工单内容", exact=True).input_value()
    close()
    print("PASS reported task to source session in isolated demo")

    original = (folder / "demo-feeds" / "checker.json").read_bytes()

    # A same-lane drop must not pin the source state. A cross-lane drop
    # changes only this task, and undo must restore automatic tracking.
    body = card.locator(".cardBody")
    body.drag_to(page.locator(".lane.doing .laneTitle"))
    expect(dialog).to_have_count(0)
    expect(row(".lane.doing .card.fromSession", second)).to_have_count(1)
    expect(card).not_to_contain_text("本地标记")
    body.drag_to(page.locator(".lane.review .laneTitle"))
    expect(row(".lane.review .card.fromSession", second)).to_contain_text("本地标记")
    expect(row(".lane.doing .card.fromSession", second)).to_have_count(0)
    expect(row(".lane.done .card.fromSession", first)).to_have_count(1)
    expect(dialog).to_have_count(0)
    page.locator(".toast").get_by_role("button", name="撤销", exact=True).click()
    expect(row(".lane.doing .card.fromSession", second)).to_have_count(1)
    expect(card).not_to_contain_text("本地标记")
    assert (folder / "demo-feeds" / "checker.json").read_bytes() == original
    print("PASS same-lane drop, cross-lane task isolation, undo and read-only source")

    def task_details():
        card.locator(".cardLinks").get_by_role("button", name="详情", exact=True).click()
        expect(dialog.locator(".classification")).to_be_visible()

    for lane, label in [("review", "待验收"), ("done", "已完成"),
                        ("doing", "进行中"), ("todo", "待办")]:
        task_details()
        dialog.locator(".classification").get_by_role(
            "button", name=label, exact=True
        ).click()
        expect(dialog).to_have_count(0)
        expect(row(f".lane.{lane} .card.fromSession", second)).to_contain_text("本地标记")
    task_details()
    click("隐藏此项")
    expect(dialog).to_have_count(0)
    expect(card).to_have_count(0)
    page.reload()
    go("任务看板")
    page.locator(".taskViews").get_by_role("button", name="已隐藏").click()
    row(".option", second).get_by_role("button", name="恢复", exact=True).click()
    expect(row(".lane.doing .card.fromSession", second)).to_be_visible()
    expect(card).not_to_contain_text("本地标记")
    assert (folder / "demo-feeds" / "checker.json").read_bytes() == original
    print("PASS local task classification, durable hiding and read-only restore")

    go("管理助手")
    question = page.locator('textarea[aria-label="询问管理助手"]')
    if screenshots:
        expect(question).to_be_visible()
        # Undo notices stay visible for eight seconds.
        expect(page.locator(".toast")).to_have_count(0, timeout=12000)
        page.screenshot(path=ROOT / "docs/screenshots/desk-manager.png", animations="disabled")
    question.fill("哪些任务在进行中")
    question.press("Enter")
    expect(page.locator(".managerReply").last).to_contain_text(second)
    print("PASS local management assistant includes the active reported task")

    def ask(text):
        question.fill(text)
        question.press("Enter")
        return page.locator(".managerReply").last

    def confirm_change(title, question_text):
        reply = ask(question_text)
        change = reply.locator(".changeCard")
        expect(change).to_contain_text(title)
        change.get_by_role("button", name="确认修改", exact=True).click()
        expect(change).to_contain_text("修改已保存")

    preview = ask("把「" + second + "」优先级改为高").locator(".changeCard")
    if screenshots:
        expect(preview).to_be_visible()
        preview.screenshot(path=ROOT / "docs/screenshots/desk-change.png", animations="disabled")
    preview.get_by_text("取消", exact=True).click()
    go("任务看板")
    expect(card).not_to_contain_text("高优先级")
    go("管理助手")
    confirm_change(second, "把「" + second + "」优先级改为高")
    confirm_change(second, "把「" + second + "」标签改为财务、核对")
    confirm_change(second, "把「" + second + "」状态改为待验收")
    confirm_change(task, "把「" + task + "」标签改为月报、内部")
    expect(ask("定位「" + second + "」的会话").get_by_title("打开原会话")).to_have_count(1)
    expect(dialog).to_have_count(0)
    expect(ask("生成本周周报")).to_contain_text("本周更新")
    expect(ask("查看 3 天没更新的任务")).to_contain_text("3 天")
    page.reload()
    go("任务看板")
    expect(row(".lane.review .card",second)).to_contain_text("高优先级")
    expect(card).to_contain_text("财务")
    expect(row(".lane.done .card", task)).to_contain_text("内部")
    assert (folder / "demo-feeds" / "checker.json").read_bytes() == original
    go("管理助手")
    expect(page.locator(".managerReply")).to_have_count(0)
    ask("哪些任务在进行中")
    print("PASS user-confirmed changes, cancellation, local metadata, Hub labels and transient chat")

    # Chat round completion alone is never proof that a requested task was completed.
    candidate = "复核用印材料"
    decoy = "整理未提交的报表"
    feed(folder, "editor", "done", "--name", "文档员", "--title", "帮我" + decoy,
         "--task-id", "seal", "--task-title", candidate)
    page.locator(".sync").click()
    expect(page.locator(".sources")).to_contain_text("文档员")
    page.locator(".quickLinks").get_by_text("核对会话").click()
    expect(page.locator(".managerReply").last).to_contain_text(candidate)
    expect(page.locator(".managerReply").last).not_to_contain_text(decoy)
    go("继续工作")
    request = row(".resumeEntry", candidate)
    filters = page.locator(".resumeFilter")
    expect(row(".resumePending .resumeTitle", candidate)).to_have_count(1)
    expect(request.locator(".resumeState")).to_have_text("待确认")
    expect(row(".resumePending .resumeTitle", second)).to_have_count(0)
    filters.locator("input").fill(candidate)
    expect(filters.locator(".active")).to_have_text("全部 1")
    expect(request).to_be_visible()
    filters.get_by_text("跟进中 0", exact=True).click()
    expect(request).to_have_count(0)
    filters.get_by_text("待确认 1", exact=True).click()
    expect(request).to_have_count(1)
    filters.get_by_text("全部 1", exact=True).click()
    filters.locator("input").clear()
    scope = page.get_by_role("combobox", name="选择 Agent", exact=True)
    scope.select_option("checker")
    expect(request).to_have_count(0)
    expect(row(".resumeEntry", second)).to_have_count(1)
    scope.select_option("editor")
    expect(filters.locator(".active")).to_have_text("全部 1")
    expect(request).to_be_visible()
    expect(page.locator(".resumeFilter ~ .box .empty")).to_have_count(0)

    # Complete a manually classified candidate without opening a detail panel.
    # Undo must restore that manual choice, while reset follows the source again.
    editor_feed = folder / "demo-feeds" / "editor.json"
    before = editor_feed.read_bytes()
    status = request.locator("select.taskStatusSelect")
    status.select_option("doing")
    expect(row(".resumePending .resumeTitle", candidate)).to_have_count(0)
    expect(status).to_have_value("doing")
    expect(dialog).to_have_count(0)
    request.locator(".taskFinish").click()
    expect(request).to_have_count(0)
    expect(dialog).to_have_count(0)
    page.locator(".toast").get_by_role("button", name="撤销", exact=True).click()
    expect(status).to_have_value("doing")
    expect(row(".resumePending .resumeTitle", candidate)).to_have_count(0)
    status.select_option("")
    expect(row(".resumePending .resumeTitle", candidate)).to_have_count(1)
    expect(request.locator(".resumeState")).to_have_text("待确认")
    expect(dialog).to_have_count(0)
    assert editor_feed.read_bytes() == before
    print("PASS inline classification, one-click completion, undo and source reset")

    go("任务看板")
    expect(row(".lane .card", candidate)).to_have_count(0)
    tabs = page.locator(".taskViews")
    tabs.get_by_text("待确认").click()
    candidate_card = row(".fromSession", candidate)
    # Pending-only and small windows must not require scrolling to a lane.
    size = page.viewport_size
    page.set_viewport_size({"width": 840, "height": 590})
    grip = candidate_card.locator(".cardGrip")
    for cancel in (True, False):
        grip.hover()
        pos = grip.bounding_box()
        page.mouse.down()
        page.mouse.move(pos["x"] + 40, pos["y"] + 30, steps=6)
        drop = page.locator(".boardDropZone").filter(has_text="进行中")
        expect(drop).to_be_visible()
        dest = drop.bounding_box()
        x, y = dest["x"] + dest["width"] / 2, dest["y"] + dest["height"] / 2
        page.mouse.move(x, y, steps=10)
        # Chromium can emit dragenter on arrival and dragover on the next move.
        page.mouse.move(x + 1, y)
        expect(drop).to_have_attribute("data-drop", "active")
        if cancel:
            page.keyboard.press("Escape")
        page.mouse.up()
        expect(page.locator(".boardDropBar")).to_have_count(0)
        if not cancel:
            expect(candidate_card).to_have_count(0)
            page.locator(".toast button").click()
        expect(grip).to_be_visible()
    page.set_viewport_size(size)
    print("PASS narrow pending board, drag cancel and drop bar undo")
    candidate_card.get_by_text("加入待办").click()
    expect(candidate_card).to_have_count(0)
    go("继续工作")
    expect(request).to_have_count(1)
    expect(request.locator(".resumeState")).to_have_text("待办")
    expect(row(".resumePending .resumeTitle", candidate)).to_have_count(0)
    go("任务看板")
    tabs.get_by_text("会话任务").click()
    expect(row(".lane.todo .card", candidate)).to_have_count(1)
    candidate_card.locator(".cardLinks").get_by_text("详情").click()
    click("恢复来源状态")
    expect(dialog).to_have_count(0)
    tabs.get_by_text("待确认").click()
    candidate_card.get_by_text("隐藏", exact=True).click()
    expect(candidate_card).to_have_count(0)
    go("继续工作")
    expect(request).to_have_count(0)
    go("任务看板")
    print("PASS resume separates pending requests, filters by text and agent, and respects local state")
    print("PASS candidate review, quick acceptance, reset and hiding")

    # Keep the test copy in this browser page, never touch the system clipboard.
    page.evaluate("""() => Object.defineProperty(navigator, 'clipboard', {
        configurable: true, value: { writeText: async text => { window.copiedTicket = text } }
    }) && true""")
    tabs.get_by_text("全部任务", exact=True).click()
    ticket = dialog.get_by_label("工单内容", exact=True)

    def handoff(selector, title):
        row(selector, title).locator(".cardLinks").get_by_text("工单", exact=True).click()
        expect(dialog).to_have_accessible_name("交接工单")
        expect(ticket).to_be_visible()
        assert title in ticket.input_value()
        expect(dialog.get_by_text("近期会话", exact=True)).to_have_count(0)

    handoff(".lane.done .card", task)
    full = ticket.input_value()
    assert "已完成" in full and "撰稿员的工作要求" in full
    assert "审稿员的工作要求" not in full
    click("MCP 短指令")
    mcp = ticket.input_value()
    assert 'get_resume_packet({"task_id":' in mcp and 'claim_task' not in mcp
    assert "撰稿员的工作要求" not in mcp
    click("通用文本")
    expect(ticket).to_have_value(full)
    close()

    # A draft and its permissions are independent. Only an explicit grant
    # changes the test task. Verify persistence, promotion and revocation.
    handoff(".lane.todo .card", "跨 Agent 用户画像 v1")
    click("MCP 短指令")
    dialog.get_by_label("目标 Agent", exact=True).select_option("codex")
    expect(dialog.get_by_role("status")).to_contain_text("暂无额外授权")
    click("仅允许查看")
    expect(dialog.get_by_role("status")).to_contain_text("可查看")
    close()
    handoff(".lane.todo .card", "跨 Agent 用户画像 v1")
    dialog.get_by_label("目标 Agent", exact=True).select_option("codex")
    click("MCP 短指令")
    expect(dialog.get_by_role("status")).to_contain_text("可查看")
    click("允许认领")
    expect(dialog.get_by_role("status")).to_contain_text("可认领")
    click("撤销授权")
    expect(dialog.get_by_role("status")).to_contain_text("暂无额外授权")
    close()
    print("PASS explicit MCP grant, read-only persistence, claim and revocation")

    handoff(".lane.review .card.fromSession", second)
    expect(dialog.get_by_text("MCP 短指令", exact=True)).to_have_count(0)
    compact = ticket.input_value()
    assert "高优先级" in compact and "待验收" in compact and "审稿员的工作要求" in compact
    assert "各项交付都要注明依据" in compact and b + "要求" not in compact
    assert "撰稿员的工作要求" not in compact
    click("关联记忆")
    assert "审稿员的工作要求" not in ticket.input_value()
    click("关联记忆")
    click("详细")
    assert len(ticket.input_value()) > len(compact) and "财务" in ticket.input_value()
    click("精简")
    dialog.get_by_label("目标 Agent", exact=True).select_option(":custom")
    dialog.get_by_label("自定义 Agent 名称").fill("新接手团队")
    dialog.get_by_label("补充要求").fill("交付核对表和差异说明")
    draft = ticket.input_value()
    assert "新接手团队" in draft and "交付核对表和差异说明" in draft
    if screenshots:
        expect(page.locator(".toast")).to_have_count(0, timeout=12000)
        dialog.screenshot(path=ROOT / "docs/screenshots/desk-handoff.png", animations="disabled")
    ticket.fill("password=synthetic-example")
    expect(dialog.get_by_role("button", name="复制工单")).to_be_disabled()
    click("恢复自动生成")
    expect(ticket).to_have_value(draft)
    click("复制工单")
    assert page.evaluate("window.copiedTicket") == draft
    close()
    expect(row(".lane.review .card.fromSession", second)).to_be_visible()
    assert (folder / "demo-feeds" / "checker.json").read_bytes() == original
    print("PASS Hub, MCP and extracted handoff drafts, memory scope, safe edits and simulated copy")

    # Counts and matching include off-screen records. Expanding one lane
    # must not also expand adjacent lanes or alter source records.
    bulk = folder / "demo-feeds" / "paged.json"
    title = "分批核对交付记录"
    payload = {
        "name": "批次测试",
        "sessions": [dict(id="page", title=title, state="done", updated_at="2026-04-11T05:00:00Z")],
        "tasks": [
            dict(key=f"item-{i}", session="page", title=f"{title}第{i:02}份",
                 status="todo" if i < 20 else "done")
            for i in range(40)
        ],
    }
    bulk.write_text(json.dumps(payload, ensure_ascii=False), encoding="utf-8-sig")
    with page.expect_response("**/desk/state") as scanned:
        page.locator(".sync").click()
    response = scanned.value
    current = response.json()
    assert current["sections"] and current["sessions"] and current["extracted"]
    go("任务看板")
    query = page.get_by_placeholder("搜索任务", exact=True)
    query.fill(title)
    todo, done = page.locator(".lane.todo"), page.locator(".lane.done")
    for lane in (todo, done):
        expect(lane.locator(".laneTitle small")).to_have_text("20")
        expect(lane.locator(".card")).to_have_count(6)
    todo.locator(".more").click()
    expect(todo.locator(".card")).to_have_count(18)
    expect(done.locator(".card")).to_have_count(6)
    todo.locator(".more").click()
    expect(todo.locator(".card")).to_have_count(20)
    expect(todo.locator(".more")).to_have_count(0)
    hidden = next(t["title"] for t in payload["tasks"][20:]
                  if t["title"] not in done.inner_text())
    query.fill(hidden)
    expect(done.locator(".card")).to_have_count(1)
    expect(done.locator(".card")).to_contain_text(hidden)
    print("PASS independent board lanes, accurate counts and full-list search")

    # Only the requesting view may reuse its own unchanged sections.
    headers = {k:v for k,v in response.request.headers.items()
               if k in ("x-trellis", "content-type", "origin")}
    revisions = {"rev":current["rev"], "sections":current["sections"]}
    def delta():
        result = page.request.post(response.url, headers=headers, data=revisions)
        assert result.ok
        return result.json()
    cached = delta()
    assert "extracted" not in cached and "feed_docs" not in cached
    assert cached["hub"]["memory_docs"] is None and "local" in cached
    payload["tasks"].clear()
    bulk.write_text(json.dumps(payload, ensure_ascii=False), encoding="utf-8")
    updated = delta()
    assert "extracted" in updated and "feed_docs" not in updated
    assert all(t["agent"] != "paged" for t in updated["extracted"])
    print("PASS incremental state, full manual rescan and source removals")


def main():
    from playwright.sync_api import sync_playwright

    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin-dir", type=Path, default=BIN)
    parser.add_argument("--screenshots", action="store_true", help="Refresh demo-only manager screenshots")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="trellis-smoke-") as tmp, ExitStack() as stack:
        folder = Path(tmp)
        for name in ("trellis.exe", "WebView2Loader.dll", "hubd.exe"):
            shutil.copyfile(args.bin_dir / name, folder / name)
        hub = port()
        stack.enter_context(service(folder, "hubd.exe", hub, "--port", hub))
        ui = port()
        url = stack.enter_context(service(folder, "trellis.exe", ui, "--port", hub, "--preview", ui))
        pw = stack.enter_context(sync_playwright())
        browser = pw.chromium.launch(channel="msedge", headless=True)
        stack.callback(browser.close)
        page = browser.new_page(viewport={"width": 1420, "height": 863}, locale="zh-CN")
        page.set_default_timeout(5000)
        errors = []
        page.on("pageerror", lambda error: errors.append(str(error)))
        page.on("response", lambda r: errors.append(f"{r.status} {r.url}")
                if "/desk/" in r.url and not r.ok else None)
        try:
            page.goto(url)
            exercise(page, folder, args.screenshots)
        finally:
            if errors:
                raise RuntimeError(errors)
    print("PASS local services and temporary directory cleaned up")


if __name__ == "__main__":
    main()
