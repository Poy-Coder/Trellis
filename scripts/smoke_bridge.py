"""Authenticated smoke fixtures. Only work with disposable test directories.

The mock writes its own random, per-run bootstrap record. The integration
client is scoped to the demo child just launched by this test. Neither path
opens the installed desktop's data directory or stored model credentials.
"""
import ctypes
from ctypes import wintypes
import hmac
import http.client
from http.server import BaseHTTPRequestHandler
import json
import os
from pathlib import Path
import secrets
import tempfile

HOST = "127.0.0.1"


def _temporary(folder):
    root = Path(folder).resolve()
    parent = Path(tempfile.gettempdir()).resolve()
    if root == parent or not root.is_relative_to(parent):
        raise RuntimeError("Only disposable fixtures under TEMP are supported")
    return root


def _fixture_bytes(data, encrypt):
    if os.name != "nt":
        return data

    class Blob(ctypes.Structure):
        _fields_ = [("size", wintypes.DWORD), ("raw", ctypes.c_void_p)]

    buffer = ctypes.create_string_buffer(data)
    original = Blob(len(data), ctypes.addressof(buffer))
    result = Blob()
    api = ctypes.windll.crypt32
    op = api.CryptProtectData if encrypt else api.CryptUnprotectData
    if not op(ctypes.byref(original), None, None, None, None, 1, ctypes.byref(result)):
        raise RuntimeError("Demo bootstrap unavailable")
    try:
        return ctypes.string_at(result.raw, result.size)
    finally:
        ctypes.windll.kernel32.LocalFree(ctypes.c_void_p(result.raw))


def _signature(key, *fields):
    return hmac.digest(key, "\n".join(map(str, fields)).encode(), "sha256").hex()


def prepare_stub(server, folder, *, demo=False):
    root = _temporary(folder)
    root.mkdir(exist_ok=True, parents=True)
    server.fixture_key = secrets.token_bytes(32)
    name = "demo" if demo else "live"
    marker = root / f".hub-{name}-{server.server_port}.session"
    with marker.open("xb") as out:
        out.write(_fixture_bytes(server.fixture_key, True))
    marker.chmod(0o600)


class FixtureHub(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def parse_request(self):
        if not super().parse_request():
            return False
        nonce = self.headers.get("X-Trellis-Nonce", "")
        host = f"{HOST}:{self.server.server_port}"
        if self.headers.get("Host") != host or len(nonce) != 32:
            self.send_error(400)
            return False
        args = (host, self.client_address[1], nonce)
        if self.path == "/api/health":
            self.proof = _signature(self.server.fixture_key, "trellis-hub-v1", *args)
        else:
            self.proof = None
            tag = _signature(self.server.fixture_key, "trellis-desk-v1", *args, self.command, self.path)
            if not hmac.compare_digest(self.headers.get("X-Trellis-Admin", ""), tag):
                self.send_error(401)
                return False
        return True

    def end_headers(self):
        if getattr(self, "proof", None):
            self.send_header("X-Trellis-Proof", self.proof)
        super().end_headers()


class DemoHub(str):
    """Address returned by smoke_desk.service for a test-owned demo process."""

    def __new__(cls, folder, port, child):
        port = int(port)
        obj = super().__new__(cls, f"http://{HOST}:{port}")
        obj.root, obj.port, obj.child = _temporary(folder), port, child
        return obj

    def request(self, method, path, payload=None, headers=None):
        if self.child.poll() is not None or "--demo" not in self.child.args:
            raise RuntimeError("Test Hub stopped")
        marker = self.root / f".hub-demo-{self.port}.session"
        if marker.resolve().parent != self.root or marker.stat().st_size > 4096:
            raise RuntimeError("Invalid demo fixture")
        key = _fixture_bytes(marker.read_bytes(), False)
        if len(key) != 32:
            raise RuntimeError("Invalid test record")
        client = http.client.HTTPConnection(HOST, self.port, timeout=8)
        try:
            client.connect()
            sock = client.sock
            nonce = secrets.token_hex(16)
            args = (f"{HOST}:{self.port}", sock.getsockname()[1], nonce)
            client.request("GET", "/api/health", headers={"X-Trellis-Nonce": nonce})
            health = client.getresponse()
            info = json.loads(health.read(4096))
            proof = _signature(key, "trellis-hub-v1", *args)
            if (client.sock is not sock or info.get("demo") is not True or
                    not hmac.compare_digest(health.getheader("X-Trellis-Proof", ""), proof)):
                raise RuntimeError("Demo identity check failed")
            if path == "/api/health":
                return health.status, info
            fields = {"Content-Type": "application/json", **(headers or {})}
            if path.startswith("/api/"):
                fields.update({"X-Trellis-Nonce": nonce, "X-Trellis-Admin": _signature(
                    key, "trellis-desk-v1", *args, method, path)})
            client.request(method, path, json.dumps(payload).encode() if payload is not None else None, fields)
            result = client.getresponse()
            raw = result.read()
            return result.status, json.loads(raw) if raw else None
        finally:
            client.close()
