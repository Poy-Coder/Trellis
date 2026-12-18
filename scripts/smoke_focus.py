"""Attention, focus switching and scoped recall. Only temporary demo services are used."""

import argparse
import re
from pathlib import Path

from playwright.sync_api import expect, sync_playwright
from preview_focus import demo
from smoke_desk import BIN, feed


def exercise(page, folder, screenshots):
    task = "复核季度预算"
    other = "校对项目介绍"
    question = "差旅费按自然季度还是财务季度？"
    decision = "财务已确认采用自然季度，按付款日归集。"

    def go(title):
        page.locator(".sidebar").get_by_title(title, exact=True).click()

    def capture(name):
        if screenshots:
            screenshots.mkdir(parents=True, exist_ok=True)
            expect(page.locator(".toast")).to_have_count(0)
            page.screenshot(path=screenshots / (name + ".png"), animations="disabled")

    def ask(q):
        box = page.get_by_label("询问管理助手")
        count = page.locator(".managerReply").count()
        box.fill(q)
        box.press("Enter")
        expect(page.locator(".managerReply")).to_have_count(count + 1)
        return page.locator(".managerReply").last

    def button(name):
        return page.get_by_role("button", name=name, exact=True)

    def change(detail):
        feed(folder, "budget", "waiting", "--detail", detail)
        with page.expect_response("**/desk/state"):
            page.locator(".sync").click()

    dialog = page.get_by_role("dialog")
    row = page.locator(".signalRow").filter(has_text=task)
    card = page.locator("main > .nextUp")
    expect(card).to_contain_text(question)
    expect(card.locator(".nextClue")).to_contain_text("按自然季度")
    capture("overview")
    go("待处理")
    expect(row).to_have_count(1)
    expect(row).to_contain_text("待回复")
    expect(row).to_contain_text("已阻塞")
    capture("inbox")
    row.locator("select").select_option("60")
    expect(row).to_have_count(0)
    page.reload()
    go("待处理")
    expect(row).to_have_count(0)
    page.get_by_text("稍后 1", exact=True).click()
    expect(row).to_be_visible()
    row.get_by_text("恢复提醒").click()
    expect(row).to_have_count(0)
    page.locator(".filters").get_by_text("全部", exact=True).click()
    row.locator("select").select_option("tomorrow")
    expect(row).to_have_count(0)
    change(question)
    expect(row).to_have_count(0)
    with page.expect_response("**/desk/attention"):
        change("是否按付款日归集差旅费？")
    expect(row).to_have_count(1)
    expect(row).to_contain_text("付款日")
    change(question)
    expect(row).to_have_count(1)
    change("是否按付款日归集差旅费？")
    expect(row).to_contain_text("付款日")
    print("PASS one group, durable snooze, explicit restore, timestamp churn and changed question")
    row.get_by_text("接续简报").click()
    expect(dialog).to_contain_text("按自然季度归档")
    button("记下决定").click()
    expect(dialog).to_have_accessible_name("记下决定")
    dialog.locator("textarea").fill(decision)
    button("保存记忆").click()
    expect(dialog.locator(".checkMemory").first).to_contain_text(decision)
    button("专注 25 分钟").click()
    expect(dialog).to_contain_text("结束专注")
    capture("checkpoint")
    dialog.get_by_title("关闭", exact=True).click()
    page.reload()
    expect(page.locator(".focusBar")).to_contain_text("专注至")
    expect(card).to_contain_text(task)
    expect(page.locator(".agentGrid")).to_have_count(0)
    capture("focus")
    button("展开全部动态").click()
    expect(page.locator(".agentGrid")).to_have_count(1)
    button("收起其他动态").click()
    card.get_by_text("拟回复", exact=True).click()
    expect(dialog.get_by_label("回复草稿")).to_have_value(decision)
    page.evaluate("""() => Object.defineProperty(navigator, 'clipboard', {
        configurable: true, value: { writeText: async text => { window.draft = text } }
    }) && true""")
    button("复制回复").click()
    assert page.evaluate("window.draft") == decision
    dialog.get_by_label("回复草稿").fill("password=synthetic")
    expect(button("复制回复")).to_be_disabled()
    button("请给出选项").click()
    button("复制并定位").click()
    expect(dialog).to_have_accessible_name("定位原会话")
    assert "可选方案" in page.evaluate("window.draft")
    dialog.get_by_title("关闭", exact=True).click()
    print("PASS quiet overview, grounded draft, copy guard and user-initiated navigation")
    expect(page.locator(".sidebar .badge")).to_have_count(0)
    go("继续工作")
    page.locator(".resumeEntry").filter(has_text=other).get_by_text("接续简报").click()
    expect(dialog).not_to_contain_text(decision)
    button("切换并专注 50 分钟").click()
    expect(dialog).to_contain_text("结束专注")
    dialog.get_by_title("关闭", exact=True).click()
    expect(page.locator(".returnItem")).to_have_count(2)
    expect(page.locator(".returnItem").first).to_contain_text(other)
    change("还需核对国际差旅汇率吗？")
    expect(page.locator(".returnItem").last).to_contain_text("有变化")
    page.locator(".returnItem").last.locator("button").first.click()
    expect(dialog).to_contain_text("国际差旅")
    expect(dialog).to_contain_text(decision)
    button("交接工单").click()
    expect(dialog.get_by_label("工单内容", exact=True)).to_have_value(
        re.compile("采用自然季度"))
    dialog.get_by_title("关闭", exact=True).click()
    page.locator(".focusBar").get_by_title("结束专注").click()
    expect(page.locator(".focusBar")).to_have_count(0)
    print("PASS focus, restart, return point, changed action, task-bound note and handoff")
    go("管理助手")
    expect(ask("上次做到哪了？")).to_contain_text(other)
    complete = ask("提取所有 Agent 的任务")
    complete.locator("summary").click()
    expect(complete.locator("pre")).to_contain_text(task)
    expect(complete.locator("pre")).to_contain_text(other)
    complete.get_by_text("复制完整清单").click()
    assert task in page.evaluate("window.draft") and other in page.evaluate("window.draft")
    page.get_by_label("助手范围").select_option("budget")
    expect(page.locator(".managerReply")).to_have_count(0)
    first = ask("现在先做什么？")
    expect(first).to_contain_text(task)
    expect(first).not_to_contain_text(other)
    follow = ask("第一项做到哪了？")
    expect(follow).to_contain_text(decision)
    expect(follow).to_contain_text("国际差旅")
    follow.get_by_text("拟回复", exact=True).first.click()
    expect(dialog.get_by_label("回复草稿")).to_have_value("")
    dialog.get_by_title("关闭", exact=True).click()
    follow.get_by_text("简报", exact=True).click()
    expect(dialog).to_contain_text(task)
    dialog.get_by_title("关闭", exact=True).click()
    page.get_by_title("新对话，仅清空当前窗口").click()
    expect(page.locator(".manager .nextUp")).to_contain_text(task)
    expect(page.locator(".manager .nextClue")).to_have_count(0)
    capture("assistant")
    box = page.get_by_label("询问管理助手")
    box.fill("预算专用草稿")
    page.get_by_label("助手范围").select_option("editor")
    expect(box).to_have_value("")
    expect(page.locator(".manager")).not_to_contain_text(decision)
    expect(ask("上次做到哪了？")).not_to_contain_text(decision)
    page.get_by_label("助手范围").select_option("budget")
    expect(box).to_have_value("预算专用草稿")
    page.get_by_label("助手范围").select_option("editor")
    for width in [860, 1024, 1440]:
        page.set_viewport_size({"width": width, "height": 740})
        for title in ["管理助手", "待处理", "工作总览", "继续工作"]:
            go(title)
            for css in ["main", ".bar", ".scroll"]:
                assert page.locator(css).evaluate("e=>e.scrollWidth-e.clientWidth") <= 1, (width, title, css)
        if width == 860:
            capture("narrow")
    print("PASS scoped assistant follow-ups and responsive layout")
    # Advance the page clock without waiting for the desktop's 15-second
    # poll. A quiet period should expire even if a scan never returns.
    page.clock.install()
    go("工作总览")
    card.get_by_text("专注 25 分钟").click()
    expect(page.locator(".focusBar")).to_be_visible()
    page.route("**/desk/state", lambda route: route.abort())
    page.clock.fast_forward("00:26:00")
    expect(page.locator(".focusBar")).to_have_count(0)
    expect(page.locator(".agentGrid")).to_be_visible()
    print("PASS local focus deadline without a successful server poll")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin-dir", type=Path, default=BIN)
    parser.add_argument("--screenshots", type=Path)
    args = parser.parse_args()
    with demo(args.bin_dir) as (folder, url), sync_playwright() as pw:
        browser = pw.chromium.launch(channel="msedge", headless=True)
        try:
            page = browser.new_page(viewport={"width": 1360, "height": 850}, locale="zh-CN")
            page.set_default_timeout(6000)
            errors = []
            page.on("pageerror", lambda err: errors.append(str(err)))
            page.on("response", lambda r: errors.append((r.status, r.url)) if "/desk/" in r.url and not r.ok else None)
            page.goto(url)
            exercise(page, folder, args.screenshots)
            assert not errors, errors
        finally:
            browser.close()


if __name__ == "__main__":
    main()
