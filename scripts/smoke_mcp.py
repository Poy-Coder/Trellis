"""End-to-end smoke test for the Trellis local API + MCP server.

Only the temporary demo Hub created by this test is used.
The checks intentionally modify demo tasks, inbox items and memories.

The script avoids system proxies (agents talk to loopback directly), pulls a
per-agent token from the setup API, and walks through the core MCP tools.
"""

from __future__ import annotations

import argparse
import base64
import json
from pathlib import Path
import re
import shutil
import sys
import tempfile
import tomllib
from smoke_bridge import DemoHub, service


def main() -> int:
    BIN = Path(__file__).resolve().parents[1] / "Trellis"

    parser = argparse.ArgumentParser()
    parser.add_argument("--bin-dir", type=Path, default=BIN, help="Folder containing hubd.exe")
    choice = parser.add_mutually_exclusive_group()
    choice.add_argument("--agent", default="codex")
    choice.add_argument("--all-clients", action="store_true", help="Check every built-in with an isolated demo Hub")
    args = parser.parse_args()
    clients = {args.agent: True}
    if args.all_clients:
        registry = Path(__file__).resolve().parents[1] / "crates/local/clients.json"
        clients = {c["id"]: c["mcp"] for c in json.loads(registry.read_text(encoding="utf-8"))}
    for agent, enabled in clients.items():
        with tempfile.TemporaryDirectory(prefix="trellis-mcp-") as tmp:
            folder = Path(tmp)
            shutil.copyfile(args.bin_dir / "hubd.exe", folder / "hubd.exe")
            with service(folder) as base:
                if enabled:
                    status = exercise(base, agent, maintenance=True)
                    if status:
                        return status
                else:
                    status, data = base.request("POST", f"/api/agents/{agent}/setup", {"action": "issue"})
                    assert 400 <= status < 500 and "snippet" not in data
                print("PASS", agent, "MCP" if enabled else "local only")
    return 0


def check_transport(request, headers):
    current = "2026-07-28"
    version = "io.modelcontextprotocol/protocolVersion"
    caps = "io.modelcontextprotocol/clientCapabilities"
    identity = "io.modelcontextprotocol/serverInfo"

    def post(method, params=None, *, protocol=current, patch=None, omit=None, path="/mcp"):
        meta = {version: protocol, caps: {}}
        fields = {**headers, "Mcp-Method": method, "MCP-Protocol-Version": protocol}
        if method == "tools/call":
            fields["Mcp-Name"] = params["name"]
        fields.update(patch or {})
        if omit:
            fields.pop(omit, None)
        body = dict(jsonrpc="2.0", id="probe", method=method, params={"_meta": meta, **(params or {})})
        status, msg = request("POST", path, body, fields)
        assert msg["id"] == "probe" and msg["jsonrpc"] == "2.0"
        if status == 200:
            assert msg["result"]["resultType"] == "complete"
            assert msg["result"]["_meta"][identity]["name"] == "trellis-hub"
        return status, msg

    # Clients can discover capabilities or invoke an RPC directly without an
    # initialization round trip. The trailing slash has identical auth.
    status, reply = post("server/discover", path="/mcp/")
    assert status == 200
    result = reply["result"]
    supported = result["supportedVersions"]
    assert current in supported and result["capabilities"]["tools"] == {}
    assert result["cacheScope"] == "private" and result["ttlMs"] == 0
    assert request("POST", "/mcp/", {"jsonrpc":"2.0","id":1,"method":"tools/list"})[0] == 401
    for method in ("tools/list", "resources/list", "resources/templates/list", "prompts/list"):
        status, listed = post(method)
        assert status == 200 and listed["result"]["cacheScope"] == "private"
        if method == "tools/list":
            schemas = [t["inputSchema"] for t in listed["result"]["tools"]]
            assert all(s["type"] == "object" and not (s.keys() & {"oneOf", "anyOf", "allOf"}) for s in schemas)
    name = "get_context"
    encoded = "=?base64?" + base64.b64encode(name.encode()).decode() + "?="
    for value in (name, encoded):
        status, report = post("tools/call", dict(name=name), patch={"Mcp-Name": value})
        result = report["result"]
        assert status == 200 and not result["isError"]
        assert result["structuredContent"] == json.loads(result["content"][0]["text"])
    for patch in [{"Mcp-Name":"memory_read"}, {"Mcp-Method":"tools/list"},
                  {"MCP-Protocol-Version":"2025-11-25"}, {"Mcp-Name":"=?base64?invalid!?="}]:
        status, msg = post("tools/call", dict(name=name), patch=patch)
        assert status == 400 and msg["error"]["code"] == -32020
    for key in ("Mcp-Name", "Mcp-Method", "MCP-Protocol-Version"):
        status, msg = post("tools/call", dict(name=name), omit=key)
        assert status == 400 and msg["error"]["code"] == -32020
    status, msg = post("tools/list", {"_meta": {version: current}})
    assert status == 400 and msg["error"]["code"] == -32602
    status, msg = post("unknown")
    assert status == 404 and msg["error"]["code"] == -32601
    status, msg = post("tools/list", protocol="2099-01-01")
    assert status == 400 and msg["error"]["code"] == -32022
    assert msg["error"]["data"]["supported"] == supported
    batch = [dict(jsonrpc="2.0", method="notifications/initialized"), dict(jsonrpc="2.0", method="ping", id=3)]
    status, msg = request("POST", "/mcp", batch, headers)
    assert status == 200 and len(msg) == 1 and msg[0]["id"] == 3
    status, _ = request("POST", "/mcp", batch, {**headers, "MCP-Protocol-Version": current})
    assert status == 400
    call = dict(jsonrpc="2.0", method="tools/call", params=dict(name=name))
    assert request("POST", "/mcp", call, headers)[0] == 202
    assert request("POST", "/mcp", [call, call], headers)[0] == 202
    for invalid in (None, False, {}, []):
        status, msg = request("POST", "/mcp", {**call, "id": invalid}, headers)
        assert status == 400 and msg["error"]["code"] == -32600
    for bad_args in (None, [], "{}", False):
        status, msg = post("tools/call", dict(name=name, arguments=bad_args))
        assert status == 400 and msg["error"]["code"] == -32602
    status, msg = request("POST", "/mcp", {**call, "id": 1, "params": dict(name=name, arguments=None)}, headers)
    assert status == 200 and not msg["result"]["isError"]
    status, msg = request("POST", "/mcp", dict(jsonrpc="2.0", id=0, method="not-a-method"), headers)
    assert status == 200 and msg["error"]["code"] == -32601
    for revision in ("2025-03-26", "2025-06-18", "2025-11-25", "unknown"):
        hello = dict(jsonrpc="2.0", id=0, method="initialize", params=dict(protocolVersion=revision))
        status, msg = request("POST", "/mcp", hello, headers)
        expected = revision if revision != "unknown" else "2025-11-25"
        assert status == 200 and msg["result"]["protocolVersion"] == expected
        status, msg = request("POST", "/mcp", dict(jsonrpc="2.0", id=1, method="tools/call",
                              params=dict(name=name)), {**headers, "MCP-Protocol-Version": expected})
        assert status == 200 and "resultType" not in msg["result"]
        assert ("structuredContent" in msg["result"]) == (expected != "2025-03-26")
    print("PASS stateless and legacy MCP, mirrored headers, discovery, reconnect and scope")


def setup_headers(base, agent, setup):
    """Validate the actual client shape. Never dial an address supplied by a snippet."""
    snippet = setup["snippet"]
    expected = base + "/mcp"
    if agent == "codex":
        server = tomllib.loads(snippet)["mcp_servers"]["trellis"]
        assert server["enabled"] and server["url"] == expected
        headers = server["http_headers"]
    elif agent == "dsh":
        # DSH receives a patch plus a package manifest. Inspect the fixed
        # scalar fields without interpreting YAML tags or loading a plugin.
        patch, manifest = snippet.split("\n{", 1)
        assert json.loads("{" + manifest)["dsh"]["bundle"]["patch"] == "./cordis.patch.yml"
        assert "transport: streamable-http" in patch and f"url: {expected}\n" in patch
        auth = re.search(r"Authorization: '(Bearer th_[0-9a-f]+)'", patch)
        assert auth
        headers = {"Authorization": auth.group(1)}
    else:
        config = json.loads(snippet)
        if agent == "myagents":
            server = config
            assert server["id"] == "trellis"
        else:
            server = config["mcp" if agent == "opencode" else "mcpServers"]["trellis"]
        assert server["httpUrl" if agent == "gemini-cli" else "url"] == expected
        headers = server["headers"]
    assert re.fullmatch(r"Bearer th_[0-9a-f]+", headers["Authorization"])
    return {"Authorization": headers["Authorization"]}


def demo_session(base: str, agent: str, *, transport=False):
    """Connect only to a demo server used by a local smoke test."""
    if not isinstance(base, DemoHub) or not re.fullmatch(r"[a-z-]+", agent):
        raise ValueError("A disposable demo service and a client ID are required")
    request = base.request
    status, health = request("GET", "/api/health")
    if (status != 200 or health.get("name") != "Trellis Hub"
            or health.get("demo") is not True or health.get("ok") is not True):
        raise RuntimeError("Refusing to modify a non-demo Hub.")

    status, setup = request("POST", f"/api/agents/{agent}/setup", {"action": "issue"})
    if status != 200:
        raise RuntimeError(f"demo setup failed ({status})")
    headers = setup_headers(base, agent, setup)
    if transport:
        check_transport(request, headers)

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
    request, rpc, call = demo_session(base, agent, transport=maintenance)
    status, listed = rpc("tools/list", request_id=3)
    tools = [tool["name"] for tool in listed["result"]["tools"]]
    assert len(tools) == 15 and {"report_session", "search_tasks", "request_handoff",
                                 "ask_experience", "read_experience", "reply_experience"} <= set(tools), tools
    for state in ("active", "waiting", "done"):
        pulse = call("report_session", {"session_ref": "smoke-session", "state": state})
        assert pulse["state"] == state and pulse["expires_in_seconds"] == 900
        status, snapshot = request("GET", "/api/state")
        assert status == 200
        rows = [r for r in snapshot["session_activity"]
                if r["agent"] == agent and r["id"] == "smoke-session"]
        assert len(rows) == 1 and rows[0]["state"] == state
    print("tools ->", ", ".join(tools))

    def grant(task_id, action):
        path = f"/api/tasks/{task_id}/access"
        status, info = request("POST", path, {"action": "query"})
        assert status == 200 and info["driver"] is None
        status, result = request("POST", path, {"action": action, "agent": agent, "version": info["version"]})
        assert status == 200 and result["agent"] == agent
    grant("t-dsh", "claim")
    grant("t-codex-memory", "read")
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
        claim = call("claim_task", {"task_id":order_id})["task"]
        assert claim["status"] == "doing" and claim["claim_id"]
        _, current = request("GET", "/api/state?capability_orders=true")
        assert all("claim_id" not in order for order in current["capability_orders"])
        assert "experience" not in current
        status, questions = request("GET", "/api/state?capability_orders=true&experience=true")
        assert status == 200 and questions["experience"]["items"] == []
        assert claim["claim_id"] not in json.dumps(current)
        report = call("report_progress", {"task_id":order_id,"status":"done","claim_id":claim["claim_id"],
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

    task = next((t for t in context["active_tasks"] if t["id"] == "t-dsh"), None)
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

    # Only a human action on the desktop may reopen work. Replaying a stale
    # drop or a late agent delivery must leave both stopped states intact.
    move = f"/api/tasks/{task['id']}/move"
    prior = "doing"
    for state in ("shelved", "abandoned"):
        status, held = request("POST", move, {"status": state, "expected": prior})
        assert status == 200 and held["status"] == state and held["progress"] == progress["task"]["progress"]
        assert held["session_ref"] == "smoke-test" and held["next_action"] == "continue with real work"
        assert all(t["id"] != task["id"] for t in call("get_context")["active_tasks"])
        status, _ = request("POST", move, {"status": "done", "expected": "doing"})
        assert 400 <= status < 500
        status, reply = rpc("tools/call", {"name": "report_progress",
                                           "arguments": {"task_id": task["id"], "status": "done"}})
        assert status == 200 and reply["result"]["isError"]
        prior = state
    status, resumed = request("POST", move, {"status": "doing", "expected": prior})
    assert status == 200 and resumed["driver_agent"] == agent
    assert resumed["progress"] == progress["task"]["progress"]
    assert any(t["id"] == task["id"] for t in call("get_context")["active_tasks"])
    print("PASS shelve, abandon and reopen with original progress and session")

    other = next(t for t in context["active_tasks"] if t["id"] == "t-codex-memory")
    memory = call(
        "submit_memory",
        {
            "title": "smoke test memory",
            "related_task_ids": [task["id"], other["id"], task["id"]],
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

    assert not call("get_resume_packet", {"task_id": task["id"]})["ok"]
    grant(task["id"], "read")
    if agent != "myagents":
        hits = call("memory_search", {"query": "", "source_id": "myagents", "limit": 5})
        assert hits and hits["returned"] == 0
    print("PASS release ends access, read-only handoff and source isolation")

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
    assert brief["continuity_rule"] == packet["continuity_rule"]
    for phrase in ("memory_search", "已采纳决定", "合并询问", "未答复不代表同意"):
        assert phrase in packet["continuity_rule"]
    sizes = [len(json.dumps(p, ensure_ascii=False, separators=(",", ":")).encode()) for p in (packet, brief)]
    assert sizes[0] > sizes[1], sizes
    print("get_resume_packet bytes (full / compact):", *sizes)
    assert call("memory_search", {"task_id": "no-such-task", "query": ""})["returned"] == 0
    assert accepted_doc["immutable"] is True and "任务和记忆都应该属于 Hub" in accepted_doc["content"]
    print("accept memory -> vault snapshot", accepted_doc["snapshot_label"], "source", accepted_doc["source_id"])
    memory_doc = call("memory_read", {"doc_id": accepted_doc["id"]})
    assert memory_doc and memory_doc["immutable"] and memory_doc["content"].strip()

    accepted_hits = call("memory_search", {"query": "smoke test memory", "source_id": agent})
    assert accepted_hits and accepted_hits["returned"] >= 1, accepted_hits
    print("memory_search after accepting inbox memory ->", accepted_hits["returned"], "hit(s)")
    print("\nMCP smoke test passed.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
