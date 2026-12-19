"""Exercise long-term upkeep in a temporary demo Hub and a fresh Edge profile."""

import argparse
import shutil
import tempfile
from contextlib import ExitStack
from datetime import date, timedelta
from pathlib import Path

from playwright.sync_api import expect, sync_playwright

from smoke_desk import BIN, ROOT, feed, port, service


MEMORY_TITLE = "个人主页 — 示例作品集"
MEMORY = "小枫负责按要求改内容并上线。"


def exercise(page, screenshots):
    dialog = page.get_by_role("dialog")
    today = date.today()

    def ago(days):
        return (today - timedelta(days=days)).isoformat()

    def go(title):
        page.locator(".sidebar").get_by_title(title, exact=True).click()

    def button(container, label):
        return container.get_by_role("button", name=label, exact=True)

    def click(label):
        button(dialog, label).click()

    def close():
        dialog.get_by_title("关闭", exact=True).click()
        expect(dialog).to_have_count(0)

    def card(title):
        return page.locator("article.upCard").filter(has_text=title)

    def save():
        click("保存维护项")
        expect(dialog).to_have_count(0)

    def change_suggestion(control):
        # Reopen the list from disk so that the assertion also checks persistence.
        with page.expect_response("**/desk/upkeep") as saved:
            control.click()
        assert saved.value.ok, saved.value.status
        assert saved.value.json()["ok"] is True
        expect(control).not_to_be_visible()
        page.reload()
        go("长期维护")

    expect(page.locator(".brand")).to_contain_text("演示")
    go("长期维护")
    site = card("个人主页")
    expect(site).to_have_count(1)
    button(site, "纳入维护").click()
    expect(dialog.locator("input[name=owner]")).to_have_value("小枫")
    dialog.locator("input[name=days]").fill("7")
    dialog.locator("input[name=last]").fill(ago(10))
    save()
    expect(site).to_contain_text("复核到期")

    page.reload()
    go("待处理")
    alert = page.locator(".alertRow").filter(has_text="维护复核").filter(has_text="个人主页")
    expect(alert).to_have_count(1)
    alert.click()
    expect(dialog).to_have_accessible_name("维护详情")
    click("记录复核")
    review = "作品集新增了两个案例，已核对首页链接和手机排版。"
    dialog.locator("textarea[aria-label=复核记录]").fill(review)
    click("确认复核")
    expect(button(dialog, "确认复核")).not_to_be_visible()
    expect(dialog).to_have_accessible_name("维护详情")
    expect(dialog).to_contain_text(review)
    close()
    expect(alert).to_have_count(0)
    page.reload()
    go("待处理")
    expect(alert).to_have_count(0)
    print("PASS memory suggestion, owner, persisted review reminder and manual review")

    go("长期维护")
    site.locator(".upTitle").click()
    expect(dialog).to_have_accessible_name("维护详情")
    expect(dialog).to_contain_text(review)
    for action in ("暂停跟进", "归档"):
        click(action)
        expect(button(dialog, "恢复跟进")).to_be_visible()
        expect(dialog).to_have_accessible_name("维护详情")
        click("恢复跟进")
        expect(button(dialog, "暂停跟进")).to_be_visible()
        expect(dialog).to_contain_text(review)
    dialog.locator('.upLink[data-kind="memory"]').filter(has_text="个人主页").click()
    expect(dialog).to_contain_text(MEMORY_TITLE)
    expect(dialog.locator(".bodyText")).to_have_text(MEMORY)
    close()
    print("PASS pause, archive, restore and linked source memory")

    channel = card("飞书通道")
    channel.locator(".upTitle").click()
    change_suggestion(button(dialog, "忽略"))
    expect(channel).to_have_count(0)
    page.get_by_text("已忽略", exact=True).click()
    change_suggestion(button(channel, "恢复建议"))
    expect(button(channel, "纳入维护")).to_be_visible()
    print("PASS ignored suggestion can be found and restored without accepting it")

    project = card("示例排班助手")
    expect(project).to_have_count(1)
    expect(project).to_contain_text("迭代或修复")
    project.locator(".upTitle").click()
    expect(dialog.locator('.upLink[data-kind="memory"]')).to_have_count(1)
    change_suggestion(button(dialog, "忽略"))
    expect(project).to_have_count(0)
    page.get_by_text("已忽略", exact=True).click()
    change_suggestion(button(project, "恢复建议"))
    button(project, "纳入维护").click()
    expect(dialog.locator("select[name=kind]")).to_have_value("project")
    save()
    page.reload()
    go("长期维护")
    expect(project).to_have_count(1)
    expect(project).to_contain_text("未设复核周期")
    print("PASS software project discovery, ignore, restore and adoption without duplicate hints")

    project.locator(".upTitle").click()
    expect(dialog).to_contain_text("自动关联")
    title = "测试切换班次"
    task = dialog.locator(".upTask").filter(has_text=title)
    status = task.locator("select.taskStatusSelect")
    expect(status).to_have_value("todo")
    status.select_option("doing")
    expect(status).to_have_value("doing")
    page.keyboard.press("Control+z")
    expect(status).to_have_value("todo")
    expect(dialog).to_have_accessible_name("维护详情")
    print("PASS linked task status and keyboard undo without leaving upkeep")
    expect(dialog).to_contain_text("排班验收.pdf")
    click("查看关联产物")
    expect(page.locator(".afContext")).to_contain_text("示例排班助手")
    expect(page.get_by_title("排班验收.pdf", exact=True)).to_have_count(1)
    go("任务看板")
    page.locator(".taskViews").get_by_text("记忆任务").click()
    expect(page.locator(".lane.todo .card").filter(has_text=title)).to_have_count(1)

    # A memory task can be beyond the first page. Check the complete result
    # before and after reload, not just absence among the first few cards.
    def resume_task():
        go("继续工作")
        page.locator(".resumeFilter input").fill(title)

    resume_task()
    entry = page.locator(".resumeEntry").filter(has_text=title)
    expect(entry).to_have_count(1)
    entry.locator(".resumeTitle").click()
    expect(button(dialog, "查看来源记忆")).to_be_visible()
    close()
    button(entry, "找产物").click()
    expect(page.get_by_title("排班验收.pdf", exact=True)).to_have_count(1)
    resume_task()
    entry.locator(".resumeTitle").click()
    click("已完成")
    expect(entry).to_have_count(0)
    page.reload()
    resume_task()
    expect(entry).to_have_count(0)
    go("长期维护")
    print("PASS memory task, both artifact links and durable local completion")

    # Mix an overdue server, a recently checked service and a first-time review.
    examples = [
        ("server", "素材归档服务器", "小林", 14, ago(17), "检查剩余空间，抽查上周的备份能否还原。"),
        ("service", "订阅邮件投递服务", "编辑部", 7, ago(2), "查看退信并核对最新一期的投递统计。"),
        ("process", "每日图片压缩进程", "小路", 3, "", "抽查缩略图质量，核对失败队列。"),
    ]
    for kind, title, owner, days, last, note in examples:
        button(page, "新增维护项").click()
        dialog.locator("input[name=title]").fill(title)
        dialog.locator("select[name=kind]").select_option(kind)
        dialog.locator("input[name=owner]").fill(owner)
        dialog.locator("input[name=days]").fill(str(days))
        dialog.locator("input[name=last]").fill(last)
        dialog.locator("textarea[name=note]").fill(note)
        save()
        expect(card(title)).to_have_count(1)

    page.reload()
    go("长期维护")
    expect(site).to_have_count(1)
    expect(button(channel, "纳入维护")).to_be_visible()
    for _, title, *_ in examples:
        expect(card(title)).to_have_count(1)
    expect(card("素材归档服务器")).to_contain_text("复核到期")
    expect(card("订阅邮件投递服务")).not_to_contain_text("复核到期")
    for width in (850, 1050, 1570):
        page.set_viewport_size({"width": width, "height": 960})
        expect(button(channel, "纳入维护")).to_be_visible()
        assert page.locator("main").evaluate("(e) => e.scrollWidth - e.clientWidth") <= 1, width
    if screenshots:
        expect(page.locator(".toast")).to_have_count(0)
        page.screenshot(path=ROOT / "docs/screenshots/desk-upkeep.png", animations="disabled")
    print("PASS manual server, service and process tracking across reload")
    page.keyboard.press("Control+k")
    search = dialog.locator(".global input")
    search.fill("个人主页")
    expect(dialog.locator("#result0")).to_contain_text("长期维护")
    search.press("Enter")
    expect(dialog).to_have_accessible_name("维护详情")
    expect(dialog).to_contain_text(review)
    close()
    go("管理助手")
    ask = page.get_by_label("询问管理助手")
    ask.fill("小枫在维护什么？")
    ask.press("Enter")
    expect(page.locator(".localReply").last).to_contain_text("已纳入 1 项")
    expect(page.locator(".evidenceMain")).to_have_count(1)
    page.locator(".evidenceMain").first.click()
    expect(dialog).to_have_accessible_name("维护详情")
    expect(dialog).to_contain_text(review)
    close()
    print("PASS responsive layout and local manager owner query with linked evidence")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin-dir", type=Path, default=BIN)
    parser.add_argument("--screenshots", action="store_true")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="trellis-upkeep-") as tmp, ExitStack() as stack:
        folder = Path(tmp)
        for name in ("trellis.exe", "hubd.exe", "WebView2Loader.dll"):
            shutil.copyfile(args.bin_dir / name, folder / name)
        feed(folder, "writer", "done", "--name", "写作助手", "--title", "核对作品介绍",
             "--memory-id", "portfolio", "--memory-title", MEMORY_TITLE, "--memory", MEMORY)
        feed(folder, "ops", "done", "--name", "运维助手", "--title", "核对消息投递",
             "--memory-id", "portfolio", "--memory-title", "飞书通道 — 状态通知",
             "--memory", "小岚负责维护飞书通道，定期核对运维提醒。")
        output = folder / "排班验收.pdf"
        output.write_bytes(b"%PDF-1.4\n%%EOF\n")
        feed(folder, "builder", "done", "--name", "开发助手", "--title", "核对发布记录",
             "--memory-id", "software", "--memory-title", "示例排班助手 — 项目档案",
             "--memory", "## 2026-01-08 打包客户端安装包\n## 2026-02-19 修复切换班次时的显示问题"
             f"\n{output}\n### 待办\n- [ ] 测试切换班次")
        originals = {p: p.read_bytes() for p in (folder / "demo-feeds").glob("*.json")}
        assert len(originals) == 3
        hub = port()
        stack.enter_context(service(folder, "hubd.exe", hub, "--port", hub))
        ui = port()
        url = stack.enter_context(service(folder, "trellis.exe", ui, "--port", hub, "--preview", ui))
        pw = stack.enter_context(sync_playwright())
        browser = pw.chromium.launch(channel="msedge", headless=True)
        stack.callback(browser.close)
        page = browser.new_page(viewport={"width": 1350, "height": 840}, locale="zh-CN")
        errors = []
        page.on("pageerror", lambda e: errors.append(str(e)))
        page.on("response", lambda r: errors.append((r.url, r.status)) if "/desk/" in r.url and not r.ok else None)
        page.set_default_timeout(8000)
        page.goto(url)
        try:
            exercise(page, args.screenshots)
        finally:
            assert not errors, errors
        for source, original in originals.items():
            assert source.read_bytes() == original, f"Unexpected change to {source.name}"
        print("PASS isolated demo, original feeds untouched")


if __name__ == "__main__":
    main()
