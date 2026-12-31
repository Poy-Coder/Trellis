"""Real v2 MCP transport, device, draft and cleanup checks on a disposable Hub."""
from __future__ import annotations

import argparse
import base64
import hashlib
import json
from pathlib import Path
import re
import shutil
import sys
import tempfile
import tomllib
from smoke_bridge import DemoHub, service


def main() -> int:
    root = Path(__file__).resolve().parents[1]
    BIN = next((p for p in (root / "target/x86_64-pc-windows-gnullvm/debug", root / "target/debug", root / "Trellis") if (p / "hubd.exe").is_file()), root / "Trellis")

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
                    status = exercise(base, agent)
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
    name = "get_briefing"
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



def exercise(base: DemoHub, agent: str):
    request = base.request
    status, setup = request("POST", f"/api/agents/{agent}/setup", {"action": "issue"})
    assert status == 200
    headers = setup_headers(base, agent, setup)
    check_transport(request, headers)
    root = base.root / "demo-v2"
    vault = root / "vault"
    device = (root / "device-id").read_text(encoding="utf-8").strip()
    (vault / "me.md").write_text("先说结论。" + "例" * 1500, encoding="utf-8")

    def rpc(method, params=None):
        status, reply = request("POST", "/mcp", dict(jsonrpc="2.0", id=1, method=method,
                                params=params or {}), headers)
        assert status == 200 and "result" in reply, reply
        return reply["result"]

    def call(tool, **args):
        reply = rpc("tools/call", dict(name=tool, arguments=args))
        assert not reply["isError"], reply
        return json.loads(reply["content"][0]["text"])

    hello = rpc("initialize")["instructions"]
    assert "先说结论" in hello and "1200" in hello and len(hello) < 1400
    tools = rpc("tools/list")["tools"]
    assert len(tools) == 6 and {t["name"] for t in tools} == {
        "get_briefing", "search_experiences", "read_experience", "propose_experience",
        "search_work_history", "ack_cleanup_notice"}
    folder = vault / "devices" / device
    folder.mkdir(parents=True, exist_ok=True)
    notice = dict(id="clean-1", agents=[agent], target="old.md", kind="file",
                  stale_memory_refs=[dict(agent=agent, path="guide.md", line=3)])
    ledger = folder / "cleanup-ledger.jsonl"
    ledger.write_text(json.dumps(notice) + "\n", encoding="utf-8")
    brief = call("get_briefing")
    assert brief["me"].startswith("先说结论")
    assert brief["cleanup_notices"][0]["stale_memory_refs"][0]["line"] == 3
    assert call("ack_cleanup_notice", cleanup_ids=["clean-1"], memory_updated=True)["acknowledged"] == 1
    assert not call("get_briefing")["cleanup_notices"]
    assert json.loads(ledger.read_text(encoding="utf-8"))["acknowledgements"][agent]["memory_updated"]
    # The pending file is local-only. Reproduce the desktop handoff against
    # a real disposable file and verify both early and successful replies.
    project = base.root / "sample"
    project.mkdir()
    target = project / "draft.md"
    target.write_bytes(b"old draft")
    backup = root / "quarantine/items/owner-1/original"
    backup.parent.mkdir(parents=True)
    info = dict(target=str(target), kind="file", name=target.name, bytes=9,
                modified="2026-04-08", git_tracked=False, related=[], reasons=["duplicate"],
                replacement="final.md", owner=agent, sessions=["s1"], unowned_reason=None, protected=False)
    entry = dict(id="owner-1", original=str(target), root=str(project),
                 revision=hashlib.sha256(target.read_bytes()).hexdigest(), kind="file",
                 at="2026-04-08T12:00:00Z", after="", repo=None, restored=False, purged=False)
    queued = dict(item=info, entry=entry, backup=str(backup), config=None,
                  notice=dict(id="owner-1", agents=[agent], target=str(target), kind="file"))
    pending = root / "quarantine/pending.json"
    pending.write_text(json.dumps([queued]), encoding="utf-8")
    assert call("get_briefing")["cleanup_checklists"][0]["item"]["owner"] == agent
    assert call("ack_cleanup_notice", cleanup_ids=["owner-1"])["still_present"] == ["owner-1"]
    target.rename(backup)
    assert call("ack_cleanup_notice", cleanup_ids=["owner-1"])["verified"] == 1
    assert not call("get_briefing")["cleanup_checklists"]
    assert backup.read_bytes() == b"old draft"
    draft = call("propose_experience", title="TLS 排查", markdown="## 触发场景\n握手失败\n\n检查证书链",
                 project="net", tags=["tls"], session_id="s1")
    assert draft["status"] == "draft" and not call("search_experiences")["experiences"]
    assert rpc("tools/call", dict(name="read_experience", arguments={"id": draft["id"]}))["isError"]
    card = next((vault / "experiences").glob("*.md"))
    card.write_text(card.read_text(encoding="utf-8").replace("status: draft", "status: verified"), encoding="utf-8")
    entry = call("get_briefing", project="net")["experiences"][0]
    assert set(entry) == {"id", "title"}
    assert call("search_experiences", tags=["tls"])["experiences"][0]["summary"]
    assert call("read_experience", id=entry["id"])["sources"][0]["agent"] == agent
    batch = dict(sessions=[dict(session_id="server-1", project="net", title="网络",
                                agent="forged", date="2026-06-10", digest="TLS 证书链已更新")],
                 memories=[dict(path="guide.md", text="续签要点\npassword=never-export")],
                 artifacts=[dict(path="report.md", size=210)], capabilities=[dict(name="formatter", kind="skill")])
    assert request("POST", "/api/remote/sync", batch)[0] == 401
    status, synced = request("POST", "/api/remote/sync", batch, headers)
    assert status == 200 and synced["device"] == "remote-" + agent, synced
    result = call("search_work_history", query="TLS", device=synced["device"])["results"][0]
    assert result["agent"] == agent and result["session_id"] == "server-1"
    note = call("search_work_history", query="续签")["results"][0]
    assert "never-export" not in note["excerpt"]
    assert request("POST", f"/api/agents/{agent}/setup", {"action": "revoke"})[0] == 200
    assert request("POST", "/api/remote/sync", batch, headers)[0] == 401
    print("PASS six tools, me.md, owner verification, scoped receipt, draft verification, remote sync and history")
    return 0


if __name__ == "__main__":
    sys.exit(main())
