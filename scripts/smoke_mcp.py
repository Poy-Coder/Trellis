"""End-to-end smoke test for the Trellis local API + MCP server.

By default a temporary demo Hub is started from Trellis/hubd.exe.
To use a running local demo instead, pass --base http://127.0.0.1:17874.
The checks intentionally modify demo tasks, inbox items and memories.

The script avoids system proxies (agents talk to loopback directly), pulls a
per-agent token from the setup API, and walks through the core MCP tools.
"""

from __future__ import annotations

import argparse
import json
from pathlib import Path
import re
import shutil
import sys
import tempfile
import urllib.error
import urllib.request


def client(base: str):
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))

    def request(method: str, path: str, payload=None, headers=None):
        data = None if payload is None else json.dumps(payload).encode("utf-8")
        all_headers = {"Accept": "application/json", "Content-Type": "application/json"}
        all_headers.update(headers or {})
        req = urllib.request.Request(base + path, data=data, headers=all_headers, method=method)
        try:
            with opener.open(req, timeout=8) as response:
                body = response.read().decode("utf-8")
                return response.status, (json.loads(body) if body else None)
        except urllib.error.HTTPError as error:
            body = error.read().decode("utf-8")
            return error.code, (json.loads(body) if body else None)

    return request


def main() -> int:
    from smoke_desk import BIN, port, service

    parser = argparse.ArgumentParser()
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--base", help="Existing demo Hub (loopback only)")
    mode.add_argument("--bin-dir", type=Path, default=BIN, help="Folder containing hubd.exe")
    parser.add_argument("--agent", default="codex")
    args = parser.parse_args()
    if args.base:
        if not re.fullmatch(r"http://(?:127\.0\.0\.1|localhost):[0-9]{1,5}/?", args.base):
            parser.error("--base must be a local demo Hub URL, e.g. http://127.0.0.1:17874")
        return exercise(args.base.rstrip("/"), args.agent)
    with tempfile.TemporaryDirectory(prefix="trellis-mcp-") as tmp:
        folder = Path(tmp)
        shutil.copyfile(args.bin_dir / "hubd.exe", folder / "hubd.exe")
        number = port()
        with service(folder, "hubd.exe", number, "--port", number) as base:
            return exercise(base, args.agent, maintenance=True)


def demo_session(base: str, agent: str):
    """Connect only to a demo server used by a local smoke test."""
    request = client(base)
    status, health = request("GET", "/api/health")
    if (status != 200 or health.get("name") != "Trellis Hub"
            or health.get("demo") is not True or health.get("ok") is not True):
        raise RuntimeError("Refusing to modify a non-demo Hub.")

    status, setup = request("GET", f"/api/agents/{agent}/setup")
    if status != 200:
        raise RuntimeError(f"demo setup failed ({status})")
    match = re.search(r"th_[0-9a-f]+", setup["snippet"])
    if not match:
        raise RuntimeError("demo setup unavailable")
    token = match.group(0)
    headers = {"Authorization": "Bearer " + token}

    def rpc(method: str, params=None, request_id=1):
        payload = {"jsonrpc": "2.0", "id": request_id, "method": method}
        if params is not None:
            payload["params"] = params
        return request("POST", "/mcp", payload, headers)

    def call(name: str, arguments=None, request_id=2):
        status, response = rpc("tools/call", {"name": name, "arguments": arguments or {}}, request_id)
        if status != 200:
            print(name, "HTTP failure", status, response)
            return None
        result = response.get("result", {})
        text = "\n".join(block.get("text", "") for block in result.get("content", []))
        if result.get("isError"):
            print(name, "tool error:", text)
            return None
        return json.loads(text) if text else {}

    status, initialized = rpc(
        "initialize",
        {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "trellis-smoke", "version": "0.1"},
        },
    )
    assert status == 200 and "result" in initialized, (status, initialized)
    print("initialize ->", initialized["result"]["protocolVersion"], initialized["result"]["serverInfo"]["name"])

    status, _ = request(
        "POST",
        "/mcp",
        {"jsonrpc": "2.0", "method": "notifications/initialized"},
        headers,
    )
    assert status == 202, status
    print("notifications/initialized ->", status)

    return request, rpc, call


def exercise(base: str, agent: str, *, maintenance: bool = False) -> int:
    request, rpc, call = demo_session(base, agent)
    status, listed = rpc("tools/list", request_id=3)
    tools = [tool["name"] for tool in listed["result"]["tools"]]
    assert len(tools) == 9, tools
    print("tools ->", ", ".join(tools))

    context = call("get_context")
    assert context and context["you"]["name"], context
    print("get_context ->", len(context["active_tasks"]), "active tasks for", context["you"]["name"])

    if maintenance and agent in ("codex", "myagents", "workbuddy", "claude-code"):
        target = dict(entry="demo-budget", agent=agent, kind="skill", name="季度报表",
                      origin="skills/demo/SKILL.md", scope="", version="1", mode="enabled",
                      fingerprint="a" * 64, action="optimize", protected=True, dependents=1)
        status, created = request("POST", "/api/capability-orders", {"op":"create","target":target})
        assert status == 200
        order_id = created["order"]["id"]
        assert order_id in created["prompt"]
        pending = call("get_context")
        assert pending["capability_orders"][0]["task_id"] == order_id
        assert all(t["id"] != order_id for t in pending["active_tasks"])
        assert call("get_resume_packet", {"task_id":order_id})["task"]["instruction"] == created["prompt"]
        assert call("claim_task", {"task_id":order_id})["task"]["status"] == "doing"
        report = call("report_progress", {"task_id":order_id,"status":"done",
                                         "summary":"演示验证已完成，无实际改动"})
        assert report["task"]["status"] == "review"
        assert not call("get_context").get("capability_orders")
        _, desk = request("GET", "/api/state?capability_orders=true")
        review = desk["capability_orders"][0]
        assert review["status"] == "review" and review["id"] == order_id
        status, resolved = request("POST", "/api/capability-orders", {
            "op":"resolve", "id":order_id, "revision":review["revision"], "decision":"accept"})
        assert status == 200 and resolved["order"]["status"] == "done"
        print("PASS dedicated maintenance delivery, claim, report, desktop review and acceptance")

    task = next((t for t in context["active_tasks"] if t["status"] == "todo"), None)
    assert task, "demo data has no todo task"
    claimed = call("claim_task", {"task_id": task["id"], "session_ref": "smoke-test"})
    assert claimed and claimed["task"]["status"] == "doing", claimed
    print("claim_task ->", task["id"], claimed["task"]["status"], "driver:", claimed["task"]["driver_agent"])

    progress = call(
        "report_progress",
        {
            "task_id": task["id"],
            "progress": 37,
            "summary": "smoke test: protocol roundtrip works",
            "next_action": "continue with real work",
            "evidence": ["scripts/smoke_mcp.py"],
        },
    )
    assert progress and progress["task"]["progress"] >= 37, progress
    print("report_progress ->", progress["task"]["status"], progress["task"]["progress"])

    other = next((t for t in context["active_tasks"] if t["id"] != task["id"]), task)
    memory = call(
        "submit_memory",
        {
            "title": "smoke test memory",
            "related_task_ids": [task["id"], other["id"], task["id"], "no-such-task"],
            "summary": "任务和记忆都应该属于 Hub，而不是某个 Agent 会话。",
            "evidence": ["scripts/smoke_mcp.py"],
            "confidence": 0.9,
        },
    )
    assert memory and memory["inbox_item"]["title"] == "smoke test memory", memory
    print("submit_memory ->", memory["inbox_item"]["id"])

    proposal = call(
        "propose_task",
        {
            "title": "smoke test proposal",
            "objective": "验证提议任务进入收件箱。",
            "next_action": "在收件箱采纳它",
        },
    )
    assert proposal and proposal["inbox_item"]["kind"] == "proposal", proposal
    print("propose_task ->", proposal["inbox_item"]["id"])

    completed = call(
        "report_progress",
        {"task_id": task["id"], "status": "done", "summary": "smoke test finished"},
    )
    assert completed and completed["task"]["status"] == "review", completed
    print("done policy -> review:", completed["task"]["status"])

    packet = call("get_resume_packet", {"task_id": task["id"]})
    assert packet and packet["ok"] and packet["task"]["id"] == task["id"], packet
    assert memory["inbox_item"]["id"] in [m["id"] for m in packet["pending_inbox_for_task"]]
    pending = call("get_resume_packet", {"task_id": other["id"], "compact": True})
    assert "smoke test memory" in [m["title"] for m in pending["pending_inbox_for_task"]]
    assert "smoke test memory" not in [m["title"] for m in pending["accepted_memories"]]
    print("get_resume_packet ->", packet["task"]["id"], "inbox_for_task:", len(packet["pending_inbox_for_task"]))

    released = call("release_task", {"task_id": task["id"]})
    assert released and released["task"]["driver_agent"] is None, released
    print("release_task -> driver cleared")

    memory_hits = call("memory_search", {"query": "协作", "source_id": "myagents", "limit": 5})
    assert memory_hits and memory_hits["returned"] >= 1, memory_hits
    first_hit = memory_hits["results"][0]
    assert first_hit["read_only"] is True, first_hit
    print("memory_search ->", memory_hits["total"], "matches; first:", first_hit["title"])

    memory_doc = call("memory_read", {"doc_id": first_hit["doc_id"]})
    assert memory_doc and memory_doc["immutable"] is True and memory_doc["content"].strip(), memory_doc
    print("memory_read ->", memory_doc["doc_id"], "snapshot:", memory_doc["snapshot"], "chars:", len(memory_doc["content"]))

    status, state = request("GET", "/api/state")
    assert status == 200
    titles = {item["title"] for item in state["inbox"]}
    assert "smoke test memory" in titles and "smoke test proposal" in titles
    print("state -> inbox now", len(state["inbox"]), "pending")

    status, resolved = request(
        "POST",
        f"/api/inbox/{memory['inbox_item']['id']}/resolve",
        {"accepted": True},
    )
    assert status == 200 and resolved["status"] == "accepted", resolved
    status, state = request("GET", "/api/state")
    accepted_doc = next(
        (doc for doc in state["memory_docs"] if doc["title"] == "smoke test memory"),
        None,
    )
    assert accepted_doc and accepted_doc["source_id"] == agent, accepted_doc
    assert accepted_doc["task_ids"] == list(dict.fromkeys([task["id"], other["id"]]))
    for ref in [task, other]:
        brief = call("get_resume_packet", {"task_id": ref["id"], "compact": True})
        assert "recent_updates" not in brief and brief["compact"] is True
        assert accepted_doc["id"] in [m["doc_id"] for m in brief["accepted_memories"]]
        assert "smoke test memory" not in [m["title"] for m in brief["pending_inbox_for_task"]]
        hits = call("memory_search", {"task_id": ref["id"], "query": "smoke test memory"})
        assert accepted_doc["id"] in [m["doc_id"] for m in hits["results"]]
    packet = call("get_resume_packet", {"task_id": task["id"]})
    brief = call("get_resume_packet", {"task_id": task["id"], "compact": True})
    sizes = [len(json.dumps(p, ensure_ascii=False, separators=(",", ":")).encode()) for p in (packet, brief)]
    assert sizes[0] > sizes[1], sizes
    print("get_resume_packet bytes (full / compact):", *sizes)
    assert call("memory_search", {"task_id": "no-such-task", "query": ""})["returned"] == 0
    assert accepted_doc["immutable"] is True and "任务和记忆都应该属于 Hub" in accepted_doc["content"]
    print("accept memory -> vault snapshot", accepted_doc["snapshot_label"], "source", accepted_doc["source_id"])

    accepted_hits = call("memory_search", {"query": "smoke test memory", "source_id": agent})
    assert accepted_hits and accepted_hits["returned"] >= 1, accepted_hits
    print("memory_search after accepting inbox memory ->", accepted_hits["returned"], "hit(s)")
    print("\nMCP smoke test passed.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
