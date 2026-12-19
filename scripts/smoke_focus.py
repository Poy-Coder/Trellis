"""Attention, focus switching and scoped recall. Only temporary demo services are used."""

import argparse
import re
from datetime import datetime, timedelta, timezone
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
    # External feedback stays accessible without a decision prompt. A heartbeat
    # keeps the read mark, but an identical question in a later round returns.
    go("待处理")
    external = "等财务提供数据"
    prompt = "请确认本期收款口径？"
    extra = ("--name", "对账助理", "--title", "汇总回款明细", "--task-id", "receipts",
             "--task-title", "汇总回款明细", "--task-status", "doing")

    def update(state, text, blocked="false"):
        feed(folder, "receipts", state, *extra, "--detail", text, "--task-blocked", blocked)
        with page.expect_response("**/desk/state"):
            page.locator(".sync").click()

    update("waiting", external, "true")
    expect(page.locator(".signalRow").filter(has_text=external)).to_have_count(0)
    page.get_by_text("等待反馈 1", exact=True).click()
    expect(page.locator(".alertRow").filter(has_text=external)).to_have_count(1)
    capture("feedback")
    go("管理助手")
    page.get_by_label("助手范围").select_option("receipts")
    expect(ask("我需要确认什么？")).to_contain_text("没有明确等你回复或决定")
    expect(ask("哪些在等财务提供资料？")).to_contain_text(external)
    go("待处理")
    update("waiting", prompt)
    page.locator(".filters").get_by_text(re.compile("^等我决定 ")).click()
    replay = page.locator(".alertRow").filter(has_text=prompt)
    expect(replay).to_have_count(1)
    replay.click()
    button("已看过，移出待处理").click()
    dialog.get_by_title("关闭", exact=True).click()
    expect(replay).to_have_count(0)
    update("waiting", prompt)
    expect(replay).to_have_count(0)
    update("active", "继续查账")
    update("waiting", prompt)
    expect(replay).to_have_count(1)
    update("idle", "等待新记录")
    print("PASS feedback, decisions, acknowledged question heartbeat and a distinct later round")
    # The demo adapter never reads actual SDK conversations. Exercise the view
    # with the two adapter outputs for one run, using only invented labels.
    start = datetime.now(timezone.utc) - timedelta(minutes=4)
    session = "91a04745-1a69-41e6-92dd-30c71ca45509"
    titles = ["合计预算金额", "对照预算明细", "汇总预算差额"]
    finished = False

    def at(ms):
        return (start + timedelta(milliseconds=ms)).isoformat(timespec="milliseconds")

    def add_sources(route):
        # This fixture appends synthetic rows after the desktop computes
        # revisions. Always fetch these arrays and never reuse their real
        # stamps after removing the fixture. Other sections stay incremental.
        request = route.request.post_data_json
        changed = ("sessions", "extracted")
        for name in changed:
            request.get("sections", {}).pop(name, None)
        original = route.fetch(post_data=request)
        snapshot = original.json()
        for name in changed:
            snapshot.get("sections", {}).pop(name, None)
        for i, agent in enumerate(["myagents", "claude-code"]):
            snapshot["sessions"].append(dict(
                agent=agent, id=session, title="预算差异复核", shared_sdk=not i, workspace="D:/Budget",
                state="done" if finished else "failed", updated_at=at(60000 + i * 2537),
                detail="本轮已结束" if finished else ["最近一轮出现错误", "本轮请求失败"][i],
            ))
            for n, title in enumerate(titles):
                snapshot["extracted"].append(dict(
                    agent=agent, session=session, key=f"request-{n}", title=title,
                    topic_order=100 * i + n + 1, status="", source="用户请求", blocked=False,
                    updated_at=at(10000 * n + 42 * i),
                ))
        route.fulfill(response=original, json=snapshot)

    def refresh_sources():
        with page.expect_response("**/desk/state"):
            page.locator(".sync").click()

    page.route("**/desk/state", add_sources)
    page.set_viewport_size({"width": 860, "height": 740})
    refresh_sources()
    page.locator(".filters").get_by_text("全部", exact=True).click()
    incident = page.locator(".signalRow").filter(has_text=titles[-1])
    expect(incident).to_have_count(1)
    expect(incident).to_contain_text("同一次执行")
    choose = page.get_by_label("选择 Agent", exact=True)
    for agent in ("myagents", "claude-code"):
        choose.select_option(agent)
        expect(incident).to_have_count(1)
        expect(incident).not_to_contain_text("同一次执行")
    choose.select_option("")
    incident.locator(".alertRow").click()
    button("已看过，移出待处理").click()
    dialog.get_by_title("关闭", exact=True).click()
    expect(incident).to_have_count(0)
    finished = True
    refresh_sources()
    go("继续工作")
    card_group = page.locator(".resumeEntry").filter(has_text=titles[-1])
    expect(card_group).to_have_count(1)
    expect(card_group).to_contain_text("同一请求")
    group = card_group.locator(".relatedRequests")
    group.locator("summary").click()
    expect(group).to_contain_text("另有 2 条")
    expect(group.get_by_text(titles[0], exact=True)).to_be_visible()
    card_group.scroll_into_view_if_needed()
    capture("linked")
    page.locator(".resumeFilter .tabs").get_by_text(re.compile("^待确认 ")).click()
    for title in titles:
        expect(page.locator(".resumeTitle").filter(has_text=title)).to_have_count(1)
    expect(page.locator(".relatedRequests")).to_have_count(0)
    page.unroute("**/desk/state", add_sources)
    refresh_sources()
    print("PASS shared failure, source filters, read once, grouped preview and individual requests")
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
