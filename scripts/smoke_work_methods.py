"""End-to-end checks for optional method reuse on a disposable demo Hub."""

import argparse
import json
from pathlib import Path

from playwright.sync_api import expect, sync_playwright

from preview_methods import RECIPE, demo
from smoke_desk import BIN


def schema(sample):
    status, response = sample.rpc("tools/list")
    tools = response["result"]["tools"]
    assert status == 200
    names = {t["name"] for t in tools}
    enabled = sample.manage()["enabled"]
    assert {"search_tasks", "request_handoff"} <= names
    assert len(names) == (14 if enabled else 12)
    for name in ("review_work_method", "find_work_methods"):
        assert (name in names) == enabled
    return next(t for t in tools if t["name"] == "report_progress")["inputSchema"][
        "properties"
    ]


def exercise(page, sample, url, shots):
    errors = []
    page.on("pageerror", lambda e: errors.append(str(e)))

    def capture(label):
        if shots:
            shots.mkdir(parents=True, exist_ok=True)
            page.screenshot(path=shots / (label + ".png"), animations="disabled")

    def click(name):
        page.get_by_role("button", name=name, exact=True).click()

    def open_tab():
        page.goto(url)
        expect(page.locator(".brand")).to_contain_text("演示")
        page.locator(".sidebar").get_by_title("技能与插件", exact=True).click()
        click("工作方法 · 实验")
        expect(page.locator(".wmIntro")).to_be_visible()

    def responsive():
        for width in (810, 1020, 1376):
            page.set_viewport_size({"width": width, "height": 960})
            for selector in (".wmPage", ".capViews", ".wmBlock"):
                assert page.locator(selector).evaluate_all(
                    "els=>els.every(el=>el.scrollWidth<=el.clientWidth+1)"
                ), (selector, width)

    def card():
        return sample.manage()["items"][0]

    assert "work_method" not in schema(sample)
    assert not sample.manage()["enabled"]
    open_tab()
    panel = page.locator(".wmPage")
    row = page.locator(".wmCard")
    expect(panel).to_contain_text("默认关闭")
    responsive()
    capture("off")
    click("开启手动模式")
    expect(panel).to_contain_text("实验已开启")
    assert "work_method" in schema(sample)
    assert "work_methods" in sample.first("get_context")["workflow"]
    click("用此示例试用")
    form = page.locator(".wmForm")
    form.get_by_label("中枢项目").select_option(sample.project)
    form.get_by_label("试用客户端").select_option("codex")
    field = form.get_by_label("怎么做")
    field.fill("无效内容 test@example.org")
    click("保存试用")
    expect(panel.get_by_role("alert")).to_contain_text("短的通用方法")
    assert not sample.manage()["items"]
    field.fill(RECIPE["steps"])
    responsive()
    click("保存试用")
    expect(row).to_contain_text("仅试用端可见")
    assert card()["recipe"] == RECIPE
    print("PASS default off, optional schema, manual creation, private detail rejected")

    task = sample.task("一季度")
    next_task = sample.task("新一季", "workbuddy")
    assert "work_method" not in sample.packet(next_task)
    assert sample.packet(task)["ok"] is False
    offer = sample.first("claim_task", {"task_id": task})["work_method"]
    assert offer["stage"] == "trial"
    ref = {"id": offer["id"], "round": offer["round"]}
    record = {
        "task_id": task,
        "status": "done",
        "summary": "演示自检已通过",
        "work_method": {**ref, "baseline": 3, "actual": 1, "checked": True},
    }
    assert sample.first("report_progress", record)["work_method"]["awaiting_acceptance"]
    assert sample.first("report_progress", record)["work_method"]["duplicate"]
    assert card()["wins"] == 0
    click("刷新记录")
    expect(row).to_contain_text("1 项待验收")
    click("移除")
    expect(row.get_by_role("button", name="确认移除")).to_be_visible()
    sample.accept(task)
    assert card()["wins"] == 1
    click("刷新记录")
    expect(row).to_contain_text("1 项达标")
    expect(row.get_by_role("button", name="确认移除")).to_have_count(0)
    second = sample.task("二季度")
    assert sample.first("claim_task", {"task_id": second})["work_method"] == offer
    record["task_id"] = second
    record["work_method"].update(baseline=2, actual=0)
    assert sample.first("report_progress", record)["task"]["status"] == "review"
    click("刷新记录")
    expect(row).to_contain_text("1 项待验收")
    expect(row).not_to_contain_text("复核后共享")
    sample.accept(second)
    assert "work_method" not in sample.packet(next_task)
    open_tab()
    expect(row).to_contain_text("待你复核")
    capture("ready")
    click("复核后共享")
    expect(row).to_contain_text("确认共享给")
    expect(row.locator(".wmResult")).to_have_count(2)
    assert "work_method" not in sample.packet(next_task)
    responsive()
    capture("review")
    click("确认共享")
    expect(row).to_contain_text("已共享")
    packet = sample.packet(next_task)
    shared = packet["work_method"]
    assert shared["method"] == RECIPE and shared["stage"] == "shared"
    assert set(shared) == {"method", "id", "round", "stage", "guidance"}
    for private in (task, second, "一季度", "二季度", "codex", "演示自检", "samples"):
        assert private not in json.dumps(shared, ensure_ascii=False)
    assert sample.packet(task)["ok"] is False
    alt = sample.task("另一项目", "workbuddy", "p-trellis")
    assert "work_method" not in sample.packet(alt)
    capture("shared")
    print(
        "PASS evidence, explicit approval, task access, project boundary and restricted output"
    )

    click("关闭实验")
    expect(row).to_have_count(0)
    assert "work_method" not in schema(sample)
    assert "work_method" not in sample.packet(next_task)
    click("开启手动模式")
    expect(row).to_contain_text("已共享")
    assert sample.second("claim_task", {"task_id": next_task})["work_method"] == shared
    failure = sample.second(
        "report_progress",
        {
            "task_id": next_task,
            "status": "blocked",
            "blocked_reason": "核验失败",
            "work_method": {**ref, "checked": False},
        },
    )
    assert failure["work_method"]["paused"] and failure["task"]["blocked"]
    assert "work_method" not in sample.packet(sample.task("下一项", "workbuddy"))
    click("刷新记录")
    expect(row).to_contain_text("核验未通过")
    capture("paused")
    click("重新试用")
    click("开始新一轮")
    expect(row).to_contain_text("第 2 轮")
    assert card()["wins"] == 0 and not card()["samples"]
    click("暂停推荐")
    expect(row).to_contain_text("已暂停")
    click("移除")
    click("取消")
    expect(row).to_have_count(1)
    click("移除")
    click("确认移除")
    expect(row).to_have_count(0)
    assert sample.manage()["items"] == []
    click("请 Agent 复盘")
    edit = page.locator(".wmReview.wmForm")
    edit.get_by_label("查找任务").fill("核对预算")
    edit.locator(".wmLeads button").first.click()
    excerpt = "逐组复查时发现同一笔金额被录入两次"
    edit.locator("textarea").fill(excerpt)
    edit.get_by_label("候选归属项目").select_option(sample.project)
    edit.get_by_label("复盘客户端").select_option("codex")
    responsive()
    capture("review-order")
    click("授权并生成复盘工单")
    review = page.locator("article.wmReview")
    expect(review).to_contain_text("等待复盘")
    order = sample.manage()["reviews"][0]
    assert order["excerpts"] == [excerpt]
    request = {"review_id": order["id"]}
    assert sample.first("review_work_method", request)["excerpts"] == [excerpt]
    assert order["id"] not in json.dumps(sample.first("get_context"))
    assert sample.first("review_work_method", {
        **request, "response": {"proposal": RECIPE, "reason": "分组可定位重复", "sources": [1]}
    })["candidate"]
    assert not sample.manage()["items"]
    click("刷新记录")
    expect(review).to_contain_text("候选待核对")
    review.locator("summary").first.click()
    review.get_by_label("试用客户端").select_option("workbuddy")
    review.get_by_label("方法名称").fill("按币种复查重复项")
    responsive()
    capture("candidate")
    click("保存试用")
    expect(row).to_contain_text("按币种复查重复项")
    assert card()["wins"] == 0
    match = sample.task("再核对", "workbuddy")
    result = sample.second("find_work_methods", {"task_id": match, "query": "重复项"})
    assert result["methods"] == [sample.packet(match)["work_method"]]
    assert excerpt not in json.dumps(result, ensure_ascii=False)
    assert "分组可定位重复" not in json.dumps(result, ensure_ascii=False)
    assert sample.second("find_work_methods", {"task_id": alt, "query": "重复项"})["methods"] == []
    print("PASS scoped retrospective, editable approval and method search without private evidence")
    search = page.get_by_label("查找本机方法")
    search.fill("不相符的关键词")
    expect(row).to_have_count(0)
    search.fill("汇率")
    expect(row).to_have_count(1)
    click("在其他项目试用")
    row.get_by_label("中枢项目").select_option("p-trellis")
    row.get_by_label("试用客户端").select_option("workbuddy")
    draft = row.locator(".wmForm")
    draft.get_by_label("方法名称").fill("先核对币种，再逐笔查重")
    draft.get_by_label("对比指标").select_option("seconds")
    click("刷新记录")
    expect(draft.get_by_role("status")).to_have_count(0)
    update = sample.task("跨项目试用期间", "workbuddy")
    origin = sample.second("claim_task", {"task_id": update})["work_method"]
    sample.second("report_progress", {
        "task_id": update, "status": "done", "summary": "核对通过",
        "work_method": {
            "id": origin["id"], "round": origin["round"],
            "baseline": 2, "actual": 1, "checked": True,
        },
    })
    expect(row).to_contain_text("1 项待验收", timeout=10000)
    expect(draft).to_be_visible()
    expect(draft.get_by_role("status")).to_contain_text("原方法已有更新")
    sample.accept(update)
    click("刷新记录")
    expect(row).to_contain_text("1 项达标")
    expect(draft.get_by_label("中枢项目")).to_have_value("p-trellis")
    expect(draft.get_by_label("试用客户端")).to_have_value("workbuddy")
    expect(draft.get_by_label("方法名称")).to_have_value("先核对币种，再逐笔查重")
    expect(draft.get_by_label("对比指标")).to_have_value("seconds")
    capture("trial-draft")
    click("保存试用")
    expect(row).to_have_count(2)
    scope = sample.manage()
    assert len(scope["reviews"]) == 1 and card()["project"] == "p-trellis"
    assert card()["recipe"]["title"] == "先核对币种，再逐笔查重"
    assert card()["recipe"]["metric"] == "seconds"
    assert card()["samples"] == [] and card()["mode"] == "trial"
    assert card()["id"] != scope["reviews"][0]["method"]
    assert sample.packet(alt)["work_method"]["id"] == card()["id"]
    print("PASS local search and explicit fresh trial in another project")
    click("关闭实验")
    click("开启随任务积累")
    expect(panel).to_contain_text("正在随任务积累")
    source = sample.task("随交付积累")
    assert "method_capture" in sample.first("claim_task", {"task_id": source})
    capture_record = {
        "proposal": RECIPE, "evidence": "分币种核对发现重复项，修正后小计一致", "checked": True
    }
    response = sample.first("report_progress", {
        "task_id": source, "status": "done", "summary": "演示交付",
        "work_method": capture_record,
    })
    assert response["work_method"]["candidate"]
    expect(panel).to_contain_text("无需单独处理", timeout=10000)
    expect(row).to_have_count(2)
    sample.accept(source)
    followup = sample.task("自动接续")
    packet = sample.first("claim_task", {"task_id": followup})
    assert packet["work_method"]["stage"] == "trial"
    assert "method_capture" not in packet
    assert capture_record["evidence"] not in json.dumps(packet["work_method"], ensure_ascii=False)
    assert packet["work_method"]["id"] != sample.packet(match)["work_method"]["id"]
    expect(row).to_have_count(3, timeout=10000)
    assert card()["wins"] == 0 and card()["samples"] == []
    responsive()
    page.locator(".wmIntro").scroll_into_view_if_needed()
    capture("automatic")
    print("PASS ordinary acceptance to private reuse with no review clicks or manual refresh")
    click("请 Agent 复盘")
    edit.locator("textarea").fill(excerpt)
    edit.get_by_label("候选归属项目").select_option(sample.project)
    edit.get_by_label("复盘客户端").select_option("codex")
    expect(edit.get_by_role("checkbox")).to_be_checked()
    click("授权并生成复盘工单")
    expect(review).to_contain_text("已排队")
    context = sample.first("get_context")
    ident = context["method_review"]["review_id"]
    assert excerpt not in json.dumps(context["method_review"], ensure_ascii=False)
    assert ident not in json.dumps(sample.second("get_context"))
    assert sample.first("review_work_method", {"review_id": ident})["excerpts"] == [excerpt]
    sample.first("review_work_method", {
        "review_id": ident, "response": {"reason": "缺少对照", "sources": [1]}
    })
    assert "method_review" not in sample.first("get_context")
    expect(review).to_contain_text("依据不足", timeout=10000)
    click("停止随任务积累")
    expect(panel).to_contain_text("开启随任务积累")
    print("PASS scoped order pickup, automatic refresh and opt-out")
    assert not errors, errors
    print(
        "PASS disable and re-enable, early failure, pause, fresh trial, removal and responsive UI"
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin-dir", type=Path, default=BIN)
    parser.add_argument("--screenshots", type=Path)
    args = parser.parse_args()
    with demo(args.bin_dir) as (sample, url), sync_playwright() as pw:
        browser = pw.chromium.launch(channel="msedge", headless=True)
        try:
            page = browser.new_page(viewport={"width": 1376, "height": 960})
            page.set_default_timeout(6500)
            try:
                exercise(page, sample, url, args.screenshots)
            except Exception:
                if args.screenshots:
                    args.screenshots.mkdir(parents=True, exist_ok=True)
                    page.screenshot(path=args.screenshots / "error.png")
                raise
        finally:
            browser.close()


if __name__ == "__main__":
    main()
