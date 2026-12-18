"""Verify capability flows against a disposable desktop and demo Hub."""
import argparse
from contextlib import closing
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
        conf = codex / "config.toml"
        conf.write_text('[mcp_servers.demo]\nenabled = true\nargs = ["PRIVATE-ARGS"]\n', encoding="utf-8")
        data.mkdir()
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
