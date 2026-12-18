"""Check the actual PE, a disposable live Hub and Windows-only desktop actions."""
import argparse
from contextlib import contextmanager
import ctypes as ct
import json
import os
from pathlib import Path
import shutil
import struct
import subprocess
import tempfile
import time
import urllib.request

from playwright.sync_api import expect, sync_playwright

from preview_focus import demo
from smoke_desk import BIN, HOST, port


def icons(exe):
    kernel, shell = ct.windll.kernel32, ct.windll.shell32
    for call in (kernel.LoadLibraryExW, kernel.FindResourceW, kernel.LoadResource, kernel.LockResource):
        call.restype = ct.c_void_p
    module = ct.c_void_p(kernel.LoadLibraryExW(str(exe.resolve()), None, 0x22))
    assert module.value, "cannot read PE resources"

    def blob(kind, number):
        res = ct.c_void_p(kernel.FindResourceW(module, number, kind))
        assert res.value, f"missing PE resource {kind}/{number}"
        data = ct.c_void_p(kernel.LoadResource(module, res))
        size = kernel.SizeofResource(module, res)
        pointer = kernel.LockResource(data)
        assert size and pointer
        return ct.string_at(pointer, size)

    try:
        group = blob(14, 1)
        reserved, kind, count = struct.unpack_from("<HHH", group)
        assert (reserved, kind) == (0, 1)
        sizes = set()
        for i in range(count):
            x, y, _, _, planes, bits, length, item = struct.unpack_from("<4B2HIH", group, 6 + 14 * i)
            icon = blob(3, item)
            assert len(icon) == length and icon.startswith(b"\x89PNG\r\n\x1a\n")
            assert (planes, bits) == (1, 32)
            assert (x or 256, y or 256) == struct.unpack_from(">II", icon, 16)
            sizes.add(x or 256)
        assert sizes == {16, 20, 24, 32, 40, 48, 64, 128, 256}
    finally:
        kernel.FreeLibrary(module)
    big, small = ct.c_void_p(), ct.c_void_p()
    assert shell.ExtractIconExW(str(exe.resolve()), 0, ct.byref(big), ct.byref(small), 1)
    assert big.value and small.value
    for icon in (big, small):
        ct.windll.user32.DestroyIcon(icon)
    print("PASS embedded PE icon group, nine sizes and Windows shell extraction")


def lifecycle(bin_dir):
    with tempfile.TemporaryDirectory(prefix="trellis-lifecycle-") as tmp:
        root = Path(tmp)
        for name in ("Trellis.exe", "WebView2Loader.dll", "hubd.exe"):
            shutil.copyfile(bin_dir / name, root / name)
        profile, data = root / "home", root / "data"
        profile.mkdir()
        data.mkdir()
        env = dict(os.environ, USERPROFILE=str(profile), HOME=str(profile), LOCALAPPDATA=tmp, APPDATA=tmp,
                   TRELLIS_WORKBUDDY_HOME=str(profile / ".workbuddy"), TRELLIS_DOUBAO_HOME=str(profile / ".doubao"),
                   CODEX_HOME=str(profile / ".codex"), MYAGENTS_HOME=str(profile / ".myagents"),
                   CLAUDE_CONFIG_DIR=str(profile / ".claude"), GEMINI_CLI_HOME=str(profile),
                   XDG_DATA_HOME=str(profile / ".local/share"), XDG_CONFIG_HOME=str(profile / ".config"),
                   OPENCODE_DB=str(profile / "opencode.db"), TRELLIS_DATA_DIR=str(data))
        number = port()
        args = ["--port", number, "--data-dir", data]
        settings = dict(cwd=root, env=env, creationflags=subprocess.CREATE_NO_WINDOW,
                        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        log = data / "diagnostics" / f"hub-{number}.jsonl"

        @contextmanager
        def server():
            child = subprocess.Popen([root / "hubd.exe", *args], **settings)
            try:
                opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
                for _ in range(150):
                    assert child.poll() is None, "temporary Hub exited"
                    try:
                        with opener.open(f"http://{HOST}:{number}/api/health", timeout=1) as r:
                            state = json.load(r)
                        assert state["ok"] and not state["demo"] and state["name"] == "Trellis Hub"
                        break
                    except OSError:
                        time.sleep(.1)
                else:
                    raise AssertionError("temporary Hub did not become ready")
                yield child
            finally:
                if child.poll() is None:
                    child.kill()
                child.wait(timeout=10)

        def entries():
            return [json.loads(line) for line in log.read_text(encoding="utf-8").splitlines()]

        with server() as first:
            assert entries()[-1]["event"] == "listening"
            subprocess.run([root / "Trellis.exe", "--review-once", *args], check=True, timeout=45, **settings)
            assert not list(log.parent.glob("desktop-*")), "one-shot run claimed a desktop lifecycle"
            assert first.poll() is None
        with server() as second:
            rows = entries()
            unclean = [r for r in rows if r["event"] == "previous_exit_unconfirmed"]
            assert len(unclean) == 1 and unclean[0]["pid"] == second.pid
            last = [r for r in rows if r["pid"] == first.pid][-1]
            assert unclean[0]["previous"] == {"pid": first.pid, "utc": last["utc"]}
            assert all(set(r) <= {"component", "version", "utc", "pid", "event", "previous", "code"} for r in rows)
            assert "trellis-lifecycle-" not in log.read_text(encoding="utf-8")
    print("PASS forced Hub exit, previous PID/time, one-shot isolation and log fields")


def desktop(bin_dir):
    with demo(bin_dir) as (folder, url), sync_playwright() as pw:
        browser = pw.chromium.launch(channel="msedge", headless=True)
        page = browser.new_page(viewport={"width": 840, "height": 640})
        page.set_default_timeout(8000)
        page.goto(url)
        expect(page.locator(".brand")).to_contain_text("演示")
        expect(page.locator(".winOptions")).to_have_count(0)
        # Probe the actual backend with a harmless dismissal. Never create
        # a shortcut or open Explorer on the machine running the tests.
        assert page.evaluate("""async () => (await fetch('/desk/shortcut', {
            method:'POST', headers:{'Content-Type':'application/json',
            'X-Trellis':document.querySelector('meta[name=desk]').content},
            body:JSON.stringify({target:'dismiss'})})).status""") == 400
        assert not (folder / "diagnostics").exists()

        calls = []
        options = {"offer": True, "recording": True, "previous": {"pid": 12345, "utc": "2026-01-02T03:04:05Z"}}

        def stub_state(route):
            response = route.fetch()
            route.fulfill(response=response, json={**response.json(), "windows": options})

        def stub_command(route):
            calls.append(route.request.post_data_json.get("target", "open"))
            options["offer"] = False
            route.fulfill(json={"ok": True})

        page.route("**/desk/state", stub_state)
        for command in ("shortcut", "open-diagnostics"):
            page.route("**/desk/" + command, stub_command)
        page.reload()
        panel = page.locator(".winOptions")
        expect(panel).to_be_visible()
        assert panel.evaluate("s => s.scrollWidth <= s.clientWidth")
        panel.get_by_text("暂不添加").click()
        expect(panel).to_have_count(0)
        page.locator(".sidebar").get_by_text("接入设置", exact=True).click()
        expect(panel).to_contain_text("12345")
        for title in ("添加到桌面", "添加到开始菜单", "打开记录目录"):
            panel.get_by_text(title, exact=True).click()
            expect(panel.locator("button:disabled")).to_have_count(0)
        assert calls == ["dismiss", "desktop", "start", "open"], calls
        assert panel.evaluate("s => s.scrollWidth <= s.clientWidth")
        browser.close()
    print("PASS first-run choice and settings at minimum width, preview/demo isolation")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin-dir", type=Path, default=BIN)
    binaries = parser.parse_args().bin_dir
    icons(binaries / "Trellis.exe")
    lifecycle(binaries)
    desktop(binaries)
