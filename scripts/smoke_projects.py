"""Local project linking and follow-up. Runs against disposable demo data only."""

import argparse
import re
from pathlib import Path
import sqlite3
from contextlib import closing

from playwright.sync_api import expect, sync_playwright
from preview_focus import demo
from smoke_desk import BIN, feed


def exercise(page, folder, url, screenshots):
    project = "星河交付"
    root = "D:\\客户\\" + project
    task = "核对季度预算清单"
    milestone = "确认报表口径"
    future = "提交正式验收清单"
    other = "另一项目的后续任务"
    decision = "预算表按自然月归档，已确定保留原币种。"

    # Deliberately use the same session id under three different agents.
    def source(agent, title, status, path=root, detail=""):
        feed(folder, agent, "idle", "--name", {"reviewer": "复核", "writer": "编写", "separate": "其他"}[agent],
             "--title", title, "--detail", detail, "--workspace", path, "--task-id", "main",
             "--task-title", title, "--task-status", status)

    source("reviewer", task, "doing")
    source("writer", milestone, "done", root.lower().replace("\\", "/") + "/")
    source("separate", other, "todo", "E:\\其他客户\\" + project)

    def capture(name):
        if screenshots:
            screenshots.mkdir(parents=True, exist_ok=True)
            expect(page.locator(".toast")).to_have_count(0)
            page.screenshot(path=screenshots / (name + ".png"), animations="disabled")

    def go(name):
        page.locator(".sidebar").get_by_title(name, exact=True).click()

    def click(name):
        dialog.get_by_role("button", name=name, exact=True).click()

    def close():
        dialog.get_by_title("关闭", exact=True).click()
        expect(dialog).to_have_count(0)

    def sync():
        with page.expect_response("**/desk/state"):
            page.locator(".sync").click()

    def notifications():
        return page.evaluate("window.localAttention")

    def ask(text):
        count = page.locator(".managerReply").count()
        box = page.get_by_label("询问管理助手")
        box.fill(text)
        box.press("Enter")
        expect(page.locator(".managerReply")).to_have_count(count + 1)
        return page.locator(".managerReply").last

    dialog = page.get_by_role("dialog")
    card = page.locator(".projectCard").filter(has_text=project).filter(has_text="2 个会话")
    alerts = page.locator(".signalRow").filter(has_text=task)
    # Count attention requests without raising any actual desktop notification.
    page.add_init_script("""(() => {
        window.localAttention = 0
        window.ipc = {postMessage: msg => {if (msg === 'attention') window.localAttention++}}
        Object.defineProperty(document, 'hasFocus', {value: () => false, configurable: true})
    })()""")
    with page.expect_response("**/desk/project-sync"):
        page.goto(url)
    go("项目跟进")
    summary = page.locator(".projectSummary")
    expect(summary).to_contain_text("项跟进中")
    expect(summary).to_have_attribute("title", re.compile("^开始跟进于 .+"))
    expect(card).to_have_count(1)
    expect(card).to_contain_text("2 个会话")
    expect(card).to_contain_text(milestone)
    expect(card).not_to_contain_text(other)
    assert notifications() == 0
    capture("projects")
    card.locator(".projectHead").click()
    expect(dialog).to_have_accessible_name("项目脉络")
    expect(dialog).to_contain_text("相同的完整目录")
    expect(dialog).not_to_contain_text(other)
    click("接续简报")
    expect(dialog.locator(".projectAside")).to_contain_text(milestone)
    click("记下决定")
    dialog.locator("textarea").fill(decision)
    dialog.locator('[name="promise"]').fill(future)
    with page.expect_response("**/desk/project-sync"):
        click("保存记忆")
    close()
    card.locator(".projectHead").click()
    expect(dialog.locator(".promiseRow")).to_have_count(2)
    expect(dialog).to_contain_text(decision)
    capture("thread")
    close()
    print("PASS distinct project paths, exact cross-agent links, prior milestone and explicit commitment")
    go("管理助手")
    reply = ask("哪些约定还没落实？")
    expect(reply).to_contain_text(future)
    expect(reply.locator("summary")).to_contain_text("按项目分组")
    page.get_by_label("助手范围").select_option("separate")
    scoped = ask("各项目进展如何？")
    expect(scoped).to_contain_text(other)
    expect(scoped).not_to_contain_text(future)
    expect(scoped).not_to_contain_text(milestone)
    page.get_by_label("助手范围").select_option("")
    go("待处理")
    expect(alerts).to_have_count(0)
    source("writer", "更新内部说明", "doing")
    sync()
    expect(alerts).to_have_count(0)
    source("separate", future, "done", "E:\\其他客户\\" + project)
    sync()
    expect(alerts).to_have_count(0)
    assert notifications() == 0
    source("writer", future, "done")
    with page.expect_response("**/desk/project-sync"):
        sync()
    expect(alerts).to_have_count(1)
    expect(alerts).to_contain_text("另一会话有完成记录")
    expect(alerts).to_contain_text("请核对")
    page.wait_for_function("window.localAttention === 1")
    sync()
    expect(alerts).to_have_count(1)
    assert notifications() == 1
    page.reload()
    go("待处理")
    expect(alerts).to_have_count(1)
    assert notifications() == 0
    alerts.get_by_text("已看过", exact=True).click()
    expect(alerts).to_have_count(0)
    source("writer", future, "done", detail="后台刷新")
    sync()
    assert notifications() == 0
    page.reload()
    go("待处理")
    expect(alerts).to_have_count(0)
    print("PASS no ordinary/unrelated alerts, one cross-session receipt, ack survives reload and heartbeat")

    go("项目跟进")
    card.locator(".projectHead").click()
    promise = dialog.locator(".promiseRow").filter(has_text=future)
    promise.get_by_text("跟进设置").click()
    dialog.get_by_label("跟进状态").select_option("closed")
    click("保存跟进")
    collapsed = dialog.locator("details > summary").filter(has_text="已收起")
    expect(collapsed).to_have_count(1)
    collapsed.click()
    expect(promise).to_contain_text("已落实")
    promise.get_by_text("跟进设置").click()
    dialog.get_by_label("跟进状态").select_option("auto")
    dialog.locator('input[type="date"]').fill("2020-02-02")
    click("保存跟进")
    expect(promise).to_contain_text("约定到期")
    close()
    go("待处理")
    expect(alerts).to_contain_text("约定到期")
    page.wait_for_function("window.localAttention === 1")
    alerts.locator("select").select_option("60")
    expect(alerts).to_have_count(0)
    go("项目跟进")
    card.locator(".projectHead").click()
    dialog.locator(".promiseRow").filter(has_text=task).filter(has_not_text=future).get_by_text("跟进设置").click()
    dialog.get_by_label("归入项目").select_option("solo")
    click("保存跟进")
    close()
    card = page.locator(".projectCard").filter(has_text=task)
    expect(card).to_contain_text("单独跟进")
    go("待处理")
    expect(alerts).to_have_count(0)
    expect(page.locator(".filters")).to_contain_text("稍后 1")
    assert notifications() == 1
    go("项目跟进")
    card.locator(".projectHead").click()
    expect(dialog).not_to_contain_text("另一会话有完成记录")
    expect(dialog).to_contain_text(task)
    close()
    print("PASS local settlement, undo, deadline, snooze and manual separation")
    for width in (860, 1100, 1440):
        page.set_viewport_size({"width": width, "height": 740})
        for css in ("main", ".projectList", ".bar", ".scroll"):
            assert page.locator(css).evaluate("e=>e.scrollWidth-e.clientWidth") <= 1, (width, css)
    with closing(sqlite3.connect((folder / "desk-demo.db").as_uri() + "?mode=ro", uri=True)) as db:
        samples = db.execute("select * from project_samples").fetchall()
        assert len(samples) >= 4
        assert all(len(row[0]) == len(row[1]) == 21 and len(row[2]) in (0, 21) for row in samples)
        assert not any(v in repr(samples) for v in (decision, task, future, project))
        assert db.execute("select count(*) from classification").fetchone() == (0,)
        assert db.execute("pragma integrity_check").fetchone() == ("ok",)
    print("PASS responsive project pages, opaque samples only, original classifications unchanged")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin-dir", type=Path, default=BIN)
    parser.add_argument("--screenshots", type=Path)
    args = parser.parse_args()
    with demo(args.bin_dir) as (folder, url), sync_playwright() as pw:
        browser = pw.chromium.launch(channel="msedge", headless=True)
        try:
            page = browser.new_page(viewport={"width": 1360, "height": 850}, locale="zh-CN")
            page.set_default_timeout(6500)
            errors = []
            page.on("pageerror", lambda e: errors.append(str(e)))
            page.on("response", lambda r: errors.append((r.status, r.url)) if "/desk/" in r.url and not r.ok else None)
            exercise(page, folder, url, args.screenshots)
            assert not errors, errors
        finally:
            browser.close()


if __name__ == "__main__":
    main()
