"""Exercise per-model manager consent with synthetic records and a loopback-only Hub.

Run after building trellis.exe. Requires Python Playwright and Microsoft Edge.
No real Hub process, desktop agent, credentials or model provider is needed.
"""

import argparse
import json
import os
import re
import shutil
import subprocess
import tempfile
import time
import urllib.request
from collections import deque
from contextlib import ExitStack
from http.server import ThreadingHTTPServer
from smoke_bridge import FixtureHub, prepare_stub
from pathlib import Path
from threading import Thread
from urllib.parse import urlsplit

from playwright.sync_api import expect, sync_playwright
from smoke_desk import BIN, HOST, port


TURN = "/api/manager/turn"
REVIEW = "复核附件"
OUTSIDE = "独立草稿"
OTHER_STATUS = "核对签章"
PRIVATE = "仅限本地的记忆内容"
FINAL = "请先核对附件清单"
QUESTION = "哪些任务待验收？"
NEW_MODEL = "stub-alternate"


def tool(name, **args):
    return {
        "role": "assistant", "content": None,
        "tool_calls": [{
            "id": "call-" + name, "type": "function",
            "function": {"name": name, "arguments": json.dumps(args, ensure_ascii=False)},
        }],
    }


class Stub(FixtureHub):
    def log_message(self, *_):
        pass

    def send(self, data, status=200):
        payload = json.dumps(data).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(payload)))
        self.end_headers()
        self.wfile.write(payload)

    def handle_one_request(self):
        # Record all methods, including legacy history reads, writes and clears.
        super().handle_one_request()
        if getattr(self, "command", None) and self.command not in ("GET", "POST"):
            self.server.unexpected.append((self.command, self.path))

    def reject(self):
        self.server.unexpected.append((self.command, self.path))
        self.send({"error": "Unexpected stub request"}, 404)

    def do_GET(self):
        if self.path == "/api/health":
            # The Rust --demo flag disables all model turns. Only the handshake
            # simulates live mode; no requests ever reach a real Hub.
            return self.send(dict(name="Trellis Hub", ok=True, demo=False))
        if self.path == "/api/manager/profiles":
            self.server.probes += 1
            return self.send({"profiles": [self.server.config]})
        self.reject()

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        config = self.server.config
        if self.path == "/api/manager/profiles":
            item = body["body"]
            if item.get("id") != "hub" or item.get("revision") != config["revision"]:
                return self.reject()
            if body["op"] == "profile-trust":
                config["trusted"] = item["trusted"] is True
            elif body["op"] == "profile-save" and not self.server.saves:
                if item.get("base_url") != config["base_url"] or item.get("api_key") or item["model"] != NEW_MODEL:
                    return self.reject()
                self.server.saves += 1
                config.update(model=NEW_MODEL, revision="r2", trusted=False)
            else:
                return self.reject()
            return self.send({"profiles": [config]})
        if self.path != TURN or not self.server.replies or not config["trusted"]:
            return self.reject()
        if body.get("profile_id") != config["id"] or body.get("revision") != config["revision"]:
            return self.reject()
        self.server.calls.append(body)
        self.send({"message": self.server.replies.popleft()})


def fixture():
    stamp = "2026-07-08T19:40:00Z"
    agents = [dict(id="writer", name="撰稿员"), dict(id="checker", name="审稿员")]
    rows = [
        ("writer", OUTSIDE, "review"),
        ("checker", REVIEW, "review"),
        ("checker", OTHER_STATUS, "doing"),
    ]
    tasks = [
        dict(id=f"task-{i}", title=title, driver_agent=agent, session_ref="session-test",
             status=status, updated_at=stamp, progress=85 if status == "review" else 20,
             summary="", labels=[], priority="medium", blocked=False, project_id="p", branch_id="b")
        for i, (agent, title, status) in enumerate(rows)
    ]
    return dict(
        hub=dict(server=dict(demo=False, endpoint="stub"), agents=agents, tasks=tasks,
                 projects=[dict(id="p", name="演示项目")], branches=[dict(id="b", project_id="p", name="演示")],
                 task_dependencies=[], task_events=[], inbox=[], memory_docs=[
                     dict(id="memory-test", source_id="checker", title="演示记忆",
                          content=PRIVATE, captured_at=stamp)]),
        directory="fixture", rev="1", feeds=[], jobs=[], errors=[], feed_docs=[], extracted=[],
        local=dict(flags={}, meta={}, notes=[], links=[], marks=[]),
        sessions=[dict(agent=a["id"], id="session-test", title="演示会话", detail="",
                       state="done", workspace="fixture-directory", updated_at=stamp) for a in agents],
    )


def exercise(page, stub, url):
    # Never forward state requests to the desktop's native file adapters.
    # Only the test's model configuration and consent may be modified.
    # Any task mutation (including manager-change) or off-origin URL fails.
    denied, consents = [], []

    def route(request):
        req = request.request
        path = urlsplit(req.url).path
        if req.url.startswith(url + "/"):
            if req.method == "POST" and path == "/desk/state":
                return request.fulfill(json=fixture())
            if req.method == "POST" and path == "/desk/manager-trust":
                body = req.post_data_json
                consents.append((body["identity"], body["trusted"]))
                return request.continue_()
            if req.method == "POST" and path in {
                "/desk/manager-info", "/desk/manager-ask", "/desk/manager-cancel",
                "/desk/manager-profile-save",
            }:
                return request.continue_()
            if req.method == "GET" and (path == "/" or path.endswith((".css", ".js", ".png", ".ico"))):
                return request.continue_()
        denied.append((req.method, path))
        request.abort()

    def check(count):
        assert not denied, f"Unexpected browser request(s), including any automatic edits: {denied}"
        assert not stub.unexpected, f"Unexpected Hub request(s), including legacy history: {stub.unexpected}"
        assert len(stub.calls) == count, f"Expected {count} approved model turns, got {len(stub.calls)}"
        assert not stub.replies, "Stub reply was not consumed"

    page.context.route("**/*", route)
    page.goto(url)
    menu = page.locator(".sidebar").get_by_title("管理助手", exact=True)
    menu.click()
    manager = page.locator(".manager")
    ask = manager.get_by_label("询问管理助手")
    replies = manager.locator(".managerReply")
    mode = manager.get_by_label("回答方式")
    history = manager.get_by_label("附带最近对话", exact=True)
    consent = page.get_by_role("dialog", name="启用外部模型", exact=True)
    settings = page.get_by_role("dialog", name="模型配置", exact=True)

    def question(text):
        ask.fill(text)
        ask.press("Enter")

    def enable():
        expect(consent).to_be_visible()
        expect(consent).to_contain_text(stub.config["model"])
        consent.get_by_role("button", name="同意并启用", exact=True).click()
        expect(consent).not_to_be_visible()
        expect(mode).to_have_value("ai")

    def reselect():
        expect(mode).to_have_value("local")
        mode.select_option("ai")
        expect(mode).to_have_value("ai")
        expect(consent).not_to_be_visible()
        assert len(consents) == 1, "Trusted model should not require consent again"

    question("汇总任务进度")
    expect(replies.last).to_contain_text(OUTSIDE)
    check(0)
    manager.get_by_label("助手范围").select_option("checker")
    mode.select_option("ai")
    assert stub.probes, "Desktop did not ask the Hub for current model permissions"

    # Cancelling leaves us in local mode and sends nothing to a provider.
    consent.get_by_role("button", name="取消", exact=True).click()
    expect(mode).to_have_value("local")
    assert not consents
    check(0)
    mode.select_option("ai")
    enable()
    assert len(consents) == 1 and consents[0][0] and consents[0][1] is True
    check(0)

    # A single Enter now runs the question and both rounds of scoped tools.
    second_tool = tool("list_tasks", status="doing")
    second_tool["tool_calls"][0]["id"] = "call-second-query"
    stub.replies.extend([tool("list_tasks", status="review"), second_tool,
                         dict(role="assistant", content=FINAL + " [1]。")])
    question(QUESTION)
    expect(replies.last).to_contain_text(FINAL)
    check(3)
    first = stub.calls[0]
    assert set(first) == {"base_url", "model", "protocol", "messages", "tools", "profile_id", "revision"}
    assert first["profile_id"] == "hub" and first["revision"] == "r1"
    assert all(first[k] == stub.config[k] for k in ("base_url", "model", "protocol"))
    assert [m["role"] for m in first["messages"]] == ["system", "user"]
    prompt = first["messages"][-1]["content"]
    assert prompt.endswith("\n我的问题\n" + QUESTION)
    assert "审稿员" in prompt or "checker" in prompt
    assert all(value not in str(first) for value in (
        REVIEW, OUTSIDE, OTHER_STATUS, PRIVATE, "演示会话", "session-test", "汇总任务进度",
    ))
    names = {t["function"]["name"] for t in first["tools"]}
    assert {"list_tasks", "propose_task_change"} <= names
    assert not names.intersection({"manager-change", "move_task", "execute_task", "navigate"})

    # Each automatic continuation carries only results for the selected scope.
    messages = stub.calls[1]["messages"]
    assert messages[:2] == first["messages"]
    assert [m["role"] for m in messages[2:]] == ["assistant", "tool"]
    assert messages[-1]["tool_call_id"] == "call-list_tasks"
    assert REVIEW in messages[-1]["content"]
    assert all(v not in str(stub.calls[1]) for v in (OUTSIDE, OTHER_STATUS, PRIVATE, "session-test", "task-1"))
    following = stub.calls[2]["messages"]
    assert following[:4] == messages
    assert following[-1]["tool_call_id"] == "call-second-query"
    assert OTHER_STATUS in following[-1]["content"]
    assert all(v not in str(following) for v in (OUTSIDE, PRIVATE, "session-test", "task-2"))

    # History is opt-in, and changing a task always needs its own user action.
    expect(history).not_to_be_checked()
    stub.replies.extend([
        tool("propose_task_change", query=REVIEW, field="priority", value="high"),
        dict(role="assistant", content="请核对修改预览。"),
    ])
    question("请将复核附件的优先级改为高")
    expect(replies.last).to_contain_text("请核对修改预览")
    check(5)
    assert [m["role"] for m in stub.calls[3]["messages"]] == ["system", "user"]
    assert FINAL not in str(stub.calls[3])
    card = manager.locator(".changeCard").last
    expect(card).to_contain_text(REVIEW)
    expect(card).to_contain_text("高")
    expect(card.get_by_role("button", name=re.compile("确认(修改|变更|更改)"))).to_be_visible()
    # Deliberately leave the change unconfirmed.
    check(5)

    history.check()
    stub.replies.append(dict(role="assistant", content="上次建议已核对。"))
    question("回顾刚才的建议")
    expect(replies.last).to_contain_text("上次建议已核对")
    check(6)
    past = stub.calls[5]["messages"][1:-1]
    assert [m["role"] for m in past] == ["user", "assistant", "user", "assistant"]
    assert FINAL in past[1]["content"] and "请核对修改预览" in past[3]["content"]
    assert OUTSIDE not in str(past) and PRIVATE not in str(past)
    history.uncheck()
    stub.replies.append(tool("execute_task", query=REVIEW))
    question("检查这次请求")
    expect(manager).to_contain_text("已拦截未开放的工具请求")
    check(7)
    assert [m["role"] for m in stub.calls[6]["messages"]] == ["system", "user"]
    assert len(consents) == 1

    mode.select_option("local")
    reselect()
    page.reload()
    menu.click()
    reselect()
    stub.replies.append(dict(role="assistant", content="刷新后仍可直接提问。"))
    question("刷新后测试")
    expect(replies.last).to_contain_text("刷新后仍可直接提问")
    check(8)
    assert [m["role"] for m in stub.calls[7]["messages"]] == ["system", "user"]

    # Revoking an authorization restores the first-use check for that model.
    mode.select_option("local")
    configure = manager.get_by_role("button", name="模型配置", exact=True)
    configure.click()
    expect(settings).to_be_visible()
    settings.locator('button[data-profile-id="hub"]').click()
    settings.get_by_role("button", name="撤销授权", exact=True).click()
    expect(settings.get_by_role("status")).to_contain_text("已撤销授权")
    assert consents[-1] == (consents[0][0], False)
    settings.get_by_role("button", name="使用此模型", exact=True).click()
    enable()
    assert consents == [consents[0], (consents[0][0], False), consents[0]]
    check(8)

    # A different endpoint must not silently receive the old credential.
    mode.select_option("local")
    configure.click()
    expect(settings.get_by_label("API Key", exact=True)).to_have_value("")
    settings.get_by_label("接口地址", exact=True).fill(stub.config["base_url"] + "/other")
    settings.get_by_role("button", name="保存配置", exact=True).click()
    expect(settings.get_by_role("alert")).to_contain_text("API Key")
    assert stub.saves == 0
    settings.get_by_role("button", name="取消修改", exact=True).click()

    # A new model is a separate destination even on the same host.
    settings.get_by_label("模型名称", exact=True).fill(NEW_MODEL)
    settings.get_by_role("button", name="保存配置", exact=True).click()
    settings.get_by_role("button", name="使用此模型", exact=True).click()
    expect(consent).to_contain_text(NEW_MODEL)
    assert stub.saves == 1
    check(8)
    enable()
    assert len(consents) == 4 and consents[-1][1] is True and consents[0][0] != consents[-1][0]
    stub.replies.append(dict(role="assistant", content="切换模型成功。"))
    question("测试新模型")
    expect(replies.last).to_contain_text("切换模型成功")
    check(9)
    assert stub.calls[8]["model"] == NEW_MODEL
    assert [m["role"] for m in stub.calls[8]["messages"]] == ["system", "user"]

    manager.get_by_label("助手范围").select_option("checker")
    stub.replies.extend([tool("analyze_progress", focus="next"),
                         tool("analyze_progress", focus="resume", query=REVIEW),
                         dict(role="assistant", content="已核对简报。")])
    question("我现在先做什么？")
    expect(replies.last).to_contain_text("已核对简报")
    check(12)
    for call in stub.calls[10:12]:
        assert REVIEW in call["messages"][-1]["content"]
        assert all(v not in str(call) for v in (OUTSIDE, PRIVATE, "session-test", "task-1"))

    # Out-of-band configuration changes must not silently reroute questions.
    stub.config["base_url"] += "/changed"
    question("重新查询待验收事项")
    expect(manager).to_contain_text("当前模型设置已变更")
    check(12)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin-dir", type=Path, default=BIN)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp, ExitStack() as stack:
        root = Path(tmp)
        # No adjacent hubd.exe, so a failed stub startup cannot launch a real Hub.
        exe = root / "trellis.exe"
        shutil.copy2(args.bin_dir / exe.name, exe)
        shutil.copy2(args.bin_dir / "WebView2Loader.dll", root / "WebView2Loader.dll")
        stub = stack.enter_context(ThreadingHTTPServer((HOST, 0), Stub))
        prepare_stub(stub, root)
        stub.config = dict(id="hub", name="Hub 共享配置", revision="r1", trusted=False,
                           model="stub", protocol="openai", has_key=True,
                           base_url=f"http://{HOST}:{stub.server_port}/mock-model")
        stub.probes, stub.saves, stub.calls, stub.replies, stub.unexpected = 0, 0, [], deque(), []
        Thread(target=stub.serve_forever, daemon=True).start()
        stack.callback(stub.shutdown)
        ui = port()
        url = f"http://{HOST}:{ui}"
        env = dict(os.environ, USERPROFILE=tmp, HOME=tmp, MYAGENTS_HOME=tmp, CODEX_HOME=tmp)
        proc = subprocess.Popen(
            [exe, "--data-dir", tmp, "--port", str(stub.server_port), "--preview", ui],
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
            "--disable-background-networking", "--no-proxy-server", "--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1",
        ])
        stack.callback(browser.close)
        page = browser.new_page(viewport=dict(width=1200, height=850), locale="zh-CN", service_workers="block")
        page.set_default_timeout(8000)
        exercise(page, stub, url)
        print("PASS one-time model consent, automatic scoped queries, opt-in history, "
              "model editing and switching, preview-only changes, unknown tool and "
              "configuration guards, no task writes or legacy history")


if __name__ == "__main__":
    main()
