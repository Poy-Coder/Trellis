"""Check version discovery, byte comparisons and per-source review using a demo only."""

import argparse
from pathlib import Path
from playwright.sync_api import expect, sync_playwright
from preview_versions import demo
from smoke_desk import BIN


def exercise(page, sample, url, originals, shots):
    errors = []
    page.on("pageerror", lambda error: errors.append(str(error)))

    def capture(label):
        if shots:
            shots.mkdir(exist_ok=True, parents=True)
            page.screenshot(path=shots / (label + ".png"), animations="disabled")

    def button(name, scope=page):
        return scope.get_by_role("button", name=name, exact=True)

    def open_versions():
        page.goto(url)
        page.locator(".sidebar").get_by_title("产物与清理", exact=True).click()
        page.locator(".dvSwitch button").filter(has_text="文档版本").click()
        expect(page.locator(".dvList")).to_be_visible()

    def expand(name):
        target = page.locator(".dvFamily").filter(
            has=page.get_by_text(name, exact=True).and_(page.locator(".dvTitle strong"))
        )
        head = target.locator(".dvHead")
        if head.get_attribute("aria-expanded") == "false":
            head.click()
        return target

    def file(scope, name):
        return scope.locator(".dvFile").filter(
            has=page.get_by_text(name, exact=True).and_(page.locator(".dvName strong"))
        )

    def layout():
        for w in (815, 1050, 1360):
            page.set_viewport_size({"width": w, "height": 960})
            for selector in (
                "main",
                ".dvList",
                ".dvFileLine",
                ".dvHead",
                ".dvBar",
                ".dvTicket",
                ".dvFolder",
                ".dvDiff",
                ".dvPair",
            ):
                assert page.locator(selector + ":visible").evaluate_all(
                    "els=>els.every(e=>e.scrollWidth-e.clientWidth<=1)"
                ), (selector, w)

    def differences(group, needle, label=None):
        button("对照两份", group).click()
        panel = group.locator(".dvDiff")
        with page.expect_response(
            lambda r: r.url.endswith("/desk/artifact-diff")
        ) as response:
            button("在本机查看差异", panel).click()
        assert response.value.ok
        body = response.value.text()
        assert all(
            s not in body
            for s in (
                "星河",
                "材料",
                "63842",
                "<h1>",
                "word/",
                "ppt/",
                "xl/",
                "读书会",
                "季度汇报",
            )
        )
        expect(panel.locator(".dvFindings")).to_contain_text(needle)
        expect(group.locator("input:checked")).to_have_count(0)
        if label:
            layout()
            capture(label)
        button("收起对照", group).click()

    def supplement():
        if not page.locator(".dvFolder").count():
            button("补查文件夹").click()
        menu = page.get_by_label("选择要补查的文件夹")
        choice = next(
            p for p in menu.locator("option").all_text_contents() if p.endswith("材料")
        )
        menu.select_option(label=choice)
        with page.expect_response(
            lambda r: r.url.endswith("/desk/artifacts")
        ) as response:
            button("只读补查").click()
        data = response.value.json()
        extra = [x for x in data["items"] if x.get("folder")]
        assert len(extra) == 4, [(x["name"], x["sources"]) for x in extra]
        assert all(not x["owner"] and not x["dispatchable"] for x in extra)

    open_versions()
    capture("first")
    expect(page.locator(".dvSummary")).to_contain_text("6 组多版本 · 1 份单独备份")
    expect(page.locator(".dvList")).not_to_contain_text("月报-2026")
    expect(page.locator(".dvTitle")).to_have_count(7)
    for name in (
        "年度预算.xlsx",
        "研究报告.docx",
        "季度汇报.pptx",
        "活动介绍.html",
        "会议纪要.md",
        "排期_备份.xlsx",
        "培训手册.pdf",
    ):
        expect(
            page.locator(".dvTitle strong").and_(page.get_by_text(name, exact=True))
        ).to_have_count(1)
    g = expand("年度预算.xlsx")
    g.locator(".dvHead").click()
    expect(g.locator(".dvBody")).not_to_be_visible()
    capture("groups")
    g.locator(".dvHead").click()
    expect(g.locator(".dvFile")).to_have_count(5)
    expect(g.locator("input:checked")).to_have_count(0)
    expect(g).to_contain_text("关联任务已完成")
    page.locator(".dvList .filter input").fill("年度预算 (1)")
    expect(page.locator(".dvFamily")).to_have_count(1)
    expect(g.locator(".dvFile")).to_have_count(5)
    page.locator(".dvList .filter input").fill("")
    layout()
    capture("versions")
    print(
        "PASS six families and one lone backup, search retains siblings, no date-only grouping"
    )
    differences(g, "工作表", "difference")
    button("核对文件内容", g).click()
    expect(g).to_contain_text("已比对 4 份")
    expect(g).to_contain_text("找到 1 组字节相同")
    expect(g.locator(".dvTags b").filter(has_text="内容相同")).to_have_count(3)
    expect(file(g, "年度预算_修订版.xlsx")).to_contain_text("内容有差异")
    button("勾选相同副本 · 2 份", g).click()
    expect(g.locator("input:checked")).to_have_count(2)
    for name in ("年度预算.xlsx", "年度预算_修订版.xlsx", "年度预算_最终版.xlsx"):
        expect(file(g, name).locator("input")).not_to_be_checked()
    capture("compare")
    g.get_by_label("对所选版本的处理要求").select_option("discard")
    button("准备交给原 Agent", g).click()
    expect(g.locator(".dvTicket")).to_have_count(2)
    layout()
    capture("tickets")
    button("派回 Codex · 1 份", g).click()
    expect(g).to_contain_text("工单")
    expect(g.locator(".dvTicket")).to_have_count(1)
    button("派回 WorkBuddy · 1 份", g).click()
    expect(g.locator("input:disabled")).to_have_count(2)
    expected = [
        (sample.first, "年度预算 (1).xlsx", "年度预算_副本.xlsx"),
        (sample.second, "年度预算_副本.xlsx", "年度预算 (1).xlsx"),
    ]
    for client, own, other in expected:
        jobs = client("get_context")["work_orders"]
        assert len(jobs) == 1
        claims = {"task_id": jobs[0]["task_id"]}
        details = client("claim_task", claims)["task"]
        sentence = details["instruction"]
        assert (
            own in sentence
            and other not in sentence
            and "年度预算_最终版" not in sentence
        )
        assert (
            "申请删除" in sentence
            and "不授予删除" in sentence
            and "另获本人明确授权" in sentence
        )
        assert (
            "星河项目" not in sentence
            and "材料" not in sentence.split("清单。")[-1][-120:]
        )
        import re

        ids = re.findall("file-[0-9a-f]{16}", sentence)
        assert len(ids) == 1
        report = client(
            "report_progress",
            {
                **claims,
                "claim_id": details["claim_id"],
                "status": "done",
                "summary": "演示核对，不执行删除",
                "outcomes": [
                    {"id": ids[0], "result": "kept", "note": "原件仍需对照，暂时保留"}
                ],
            },
        )
        assert report["task"]["status"] == "review"
    open_versions()
    g = expand("年度预算.xlsx")
    expect(g).to_contain_text("原件仍需对照，暂时保留")
    assert all(path.read_bytes() == content for path, content in originals.items())
    print(
        "PASS full-byte equality, no false equal on same size, separate review tasks, original files unchanged"
    )
    active = expand("季度汇报.pptx")
    differences(active, "幻灯片")
    active.locator("input").first.check()
    expect(active.get_by_label("对所选版本的处理要求")).to_be_disabled()
    shared = expand("培训手册.pdf")
    expect(file(shared, "培训手册.pdf")).to_contain_text("多处引用")
    backup = expand("排期_备份.xlsx")
    backup.locator("input").first.check()
    expect(backup.locator("option[value=discard]")).to_be_disabled()
    report = expand("研究报告.docx")
    differences(report, "正文与排版")
    expect(report.locator(".dvFile")).to_have_count(2)
    report.locator(".dvFile").first.get_by_text("保留此份", exact=True).click()
    expect(report).to_contain_text("手动保留")
    open_versions()
    report = expand("研究报告.docx")
    expect(report).to_contain_text("手动保留")
    print(
        "PASS active files, multiple references, only known copy and durable manual keep"
    )
    html = expand("活动介绍.html")
    expect(html.locator(".dvFile")).to_have_count(2)
    differences(html, "仅 B 有 1 行")
    supplement()
    expect(page.locator(".dvFolder")).to_contain_text("补入 4 份版本")
    page.locator(".dvList .filter input").fill("活动介绍_副本")
    html = expand("活动介绍.html")
    expect(html.locator(".dvFile")).to_have_count(4)
    expect(html.locator(".dvOrigin").filter(has_text="来源未确认")).to_have_count(2)
    button("核对文件内容", html).click()
    expect(html).to_contain_text("已比对 3 份")
    expect(html.locator(".dvTags b").filter(has_text="内容相同")).to_have_count(3)
    copy = file(html, "活动介绍_副本.html")
    copy.locator("input").check()
    button("准备核对草稿", html).click()
    expect(html.locator(".dvTicket button")).to_have_text("复制核对草稿")
    layout()
    page.locator(".dvFolder").scroll_into_view_if_needed()
    capture("folder")
    button("保留此份", copy).click()
    expect(page.locator(".dvFolder")).to_contain_text("盘点已更新")
    supplement()
    html = expand("活动介绍.html")
    expect(file(html, "活动介绍_副本.html")).to_contain_text("手动保留")
    button("退出补查").click()
    page.locator(".dvList .filter input").fill("")
    html = expand("活动介绍.html")
    expect(html.locator(".dvFile")).to_have_count(2)
    print(
        "PASS explicit folder only, direct backups, no deeper folders, manual-only unknowns, scoped pin"
    )
    file(html, "活动介绍.html").locator(".dvName").click()
    html.locator(".afLinks button").filter(has_text="发布活动页面").first.click()
    button("核对文档版本").click()
    expect(page.locator(".dvTitle")).to_have_count(1)
    supplement()
    expect(page.locator(".dvTitle")).to_have_count(1)
    expect(page.locator(".dvFolder")).to_contain_text("补入 2 份版本")
    print("PASS review from completed task includes matching local versions only")
    open_versions()
    m = expand("会议纪要.md")
    differences(m, "仅 B 有 1 行")
    print(
        "PASS local-only Word, PowerPoint, Excel, Markdown and HTML differences, independent selection"
    )
    button("核对文件内容", m).click()
    expect(m).to_contain_text("找到 1 组字节相同")
    file(m, "会议纪要.md.bak").locator("input").check()
    m.get_by_label("对所选版本的处理要求").select_option("archive")
    button("准备交给原 Agent", m).click()
    target = next(p for p in originals if p.name == "会议纪要.md.bak")
    target.write_bytes(b"changed while reviewing")
    button("重新比对", m).click()
    expect(m.locator("[role=alert]")).to_contain_text("变化")
    with page.expect_response(
        lambda r: r.url.endswith("/desk/artifact-dispatch")
    ) as response:
        m.locator(".dvTicket button").click()
    assert not response.value.ok
    assert len(sample.second("get_context").get("work_orders", [])) == 0
    target.write_bytes(originals[target])
    assert all(path.read_bytes() == content for path, content in originals.items())
    assert not errors, errors
    print("PASS stale comparison and stale dispatch rejected, all content intact")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin-dir", type=Path, default=BIN)
    parser.add_argument("--screenshots", type=Path)
    args = parser.parse_args()
    with demo(args.bin_dir) as (sample, url, originals), sync_playwright() as pw:
        browser = pw.chromium.launch(channel="msedge", headless=True)
        try:
            page = browser.new_page(
                viewport={"width": 1360, "height": 960}, locale="zh-CN"
            )
            page.set_default_timeout(6000)
            try:
                exercise(page, sample, url, originals, args.screenshots)
            except Exception:
                if args.screenshots:
                    args.screenshots.mkdir(exist_ok=True, parents=True)
                    page.screenshot(path=args.screenshots / "error.png")
                raise
        finally:
            browser.close()


if __name__ == "__main__":
    main()
