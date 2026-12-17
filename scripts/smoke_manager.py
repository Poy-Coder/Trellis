"""Exercise staged manager consent with synthetic records and a loopback-only Hub.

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
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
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


def tool(name, **args):
    return {
        "role": "assistant", "content": None,
        "tool_calls": [{
            "id": "call-" + name, "type": "function",
            "function": {"name": name, "arguments": json.dumps(args, ensure_ascii=False)},
        }],
    }


class Stub(BaseHTTPRequestHandler):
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
        if self.path == "/api/model/settings":
            return self.send(self.server.config)
        if self.path == TURN:
            self.server.probes += 1
            return self.send({"version": 1})
        self.reject()

    def do_POST(self):
        if self.path != TURN or not self.server.replies:
            return self.reject()
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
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
    # All browser mutations (including manager-change) and off-origin URLs fail.
    denied = []

    def route(request):
        req = request.request
        path = urlsplit(req.url).path
        if req.url.startswith(url + "/"):
            if req.method == "POST" and path == "/desk/state":
                return request.fulfill(json=fixture())
            if req.method == "POST" and path in {
                "/desk/manager-info", "/desk/manager-ask", "/desk/manager-cancel",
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
    page.locator(".sidebar").get_by_title("管理助手", exact=True).click()
    manager = page.locator(".manager")
    ask = manager.get_by_label("询问管理助手")
    preview = manager.locator(".preview")
    replies = manager.locator(".managerReply")

    def question(text):
        ask.fill(text)
        ask.press("Enter")

    def prepare(text, history=False):
        question(text)
        expect(preview).to_be_visible()
        expect(preview).to_contain_text(text)
        if history:
            expect(preview.get_by_role("checkbox")).not_to_be_checked()
        return preview.get_by_role("button", name="发送给模型", exact=True)

    question("汇总任务进度")
    expect(replies.last).to_contain_text(OUTSIDE)
    check(0)
    manager.get_by_label("助手范围").select_option("checker")
    manager.get_by_label("回答方式").select_option("ai")
    assert stub.probes, "The stateless manager endpoint was not checked"

    # Consent 1: only scope and question. No task, session, memory or old chat.
    send = prepare(QUESTION)
    for marker in (REVIEW, OUTSIDE, OTHER_STATUS, PRIVATE, "演示会话"):
        expect(preview).not_to_contain_text(marker)
    check(0)
    stub.replies.append(tool("list_tasks", status="review"))
    send.click()
    results = preview.get_by_role("button", name="发送查询结果", exact=True)
    expect(results).to_be_visible()
    expect(preview).to_contain_text(REVIEW)
    for marker in (OUTSIDE, OTHER_STATUS, PRIVATE):
        expect(preview).not_to_contain_text(marker)
    check(1)
    first = stub.calls[0]
    assert set(first) == {"base_url", "model", "protocol", "messages", "tools"}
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

    # Consent 2: exactly the selected agent's review result, with its call ID.
    stub.replies.append(dict(role="assistant", content=FINAL + " [1]。"))
    results.click()
    expect(replies.last).to_contain_text(FINAL)
    check(2)
    messages = stub.calls[1]["messages"]
    assert messages[:2] == first["messages"]
    assert [m["role"] for m in messages[2:]] == ["assistant", "tool"]
    assert messages[-1]["tool_call_id"] == "call-list_tasks"
    assert REVIEW in messages[-1]["content"]
    assert all(v not in str(stub.calls[1]) for v in (OUTSIDE, OTHER_STATUS, PRIVATE, "session-test", "task-1"))

    # History is opt-in, and changing a task always needs its own user action.
    send = prepare("请将复核附件的优先级改为高", history=True)
    expect(preview).not_to_contain_text(FINAL)
    check(2)
    stub.replies.append(tool("propose_task_change", query=REVIEW, field="priority", value="high"))
    send.click()
    local = preview.get_by_role("button", name="仅看本机结果", exact=True)
    expect(local).to_be_visible()
    check(3)
    assert [m["role"] for m in stub.calls[2]["messages"]] == ["system", "user"]
    assert FINAL not in str(stub.calls[2])
    local.click()
    card = manager.locator(".changeCard").last
    expect(card).to_contain_text(REVIEW)
    expect(card).to_contain_text("高")
    expect(card.get_by_role("button", name=re.compile("确认(修改|变更|更改)"))).to_be_visible()
    # Deliberately leave the change unconfirmed.
    check(3)

    send = prepare("检查这次请求")
    stub.replies.append(tool("execute_task", query=REVIEW))
    send.click()
    expect(manager).to_contain_text("已拦截未开放的工具请求")
    check(4)

    send = prepare("重新查询待验收事项")
    stub.config["base_url"] += "/changed"
    send.click()
    expect(manager).to_contain_text("当前模型设置已变更")
    check(4)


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
        stub.config = dict(model="stub", protocol="openai", has_key=True,
                           base_url=f"http://{HOST}:{stub.server_port}/mock-model")
        stub.probes, stub.calls, stub.replies, stub.unexpected = 0, [], deque(), []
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
        print("PASS local query, scoped two-step tool consent, preview-only change, "
              "unknown tool and configuration guards, no writes or legacy history")


if __name__ == "__main__":
    main()
