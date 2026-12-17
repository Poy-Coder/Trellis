"""Run the packaged Mac app in an isolated home with a demo Hub and no live clients."""

import json
import os
import re
import signal
import socket
import subprocess
import sys
import tempfile
import time
import urllib.request
from contextlib import contextmanager
from pathlib import Path


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


@contextmanager
def running(command, env):
    proc = subprocess.Popen(command, env=env, start_new_session=True)
    try:
        yield proc
    finally:
        # Only the disposable preview and its own bundled Hub share this group.
        try:
            os.killpg(proc.pid, signal.SIGTERM)
        except ProcessLookupError:
            pass
        proc.wait(timeout=10)


def main():
    binary = Path(sys.argv[1]).resolve() / "Contents/MacOS/Trellis"
    http = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    with tempfile.TemporaryDirectory(prefix="trellis-mac-") as tmp:
        env = dict(os.environ, HOME=tmp, TRELLIS_CREDENTIAL_SERVICE="trellis.demo.smoke")
        hub, ui = free_port(), free_port()
        while hub == ui:
            ui = free_port()
        base = f"http://127.0.0.1:{ui}/"
        app = [binary, "--demo", "--port", str(hub)]
        with running([*app, "--preview", str(ui)], env) as preview:
            for _ in range(160):
                assert preview.poll() is None, "Preview exited during startup"
                try:
                    with http.open(base, timeout=1) as response:
                        page = response.read().decode()
                    break
                except OSError:
                    time.sleep(.15)
            else:
                raise TimeoutError("The packaged Mac preview did not start")
            key = re.search('name="desk" content="([^"]+)"', page)[1]
            req = urllib.request.Request(base + "desk/state", data=b"{}",
                headers={"Content-Type": "application/json", "X-Trellis": key})
            with http.open(req, timeout=10) as response:
                state = json.load(response)
            assert state["hub"]["server"]["demo"] and state["hub"]["tasks"]
            with http.open(base + "app.js", timeout=5) as response:
                assert "继续工作" in response.read().decode()
            data = Path(tmp) / "Library/Application Support/Trellis/data"
            assert (data / "demo.db").is_file() and (data / "desk-demo.db").is_file()
            print("PASS packaged Hub, embedded web app and per-user demo databases", flush=True)
            if os.environ.get("GITHUB_ACTIONS") == "true":
                with running(app, env) as desktop:
                    time.sleep(5)
                    assert desktop.poll() is None, "Native Mac window exited"
                    subprocess.run(app, env=env, timeout=10, check=True)
                    lock = data.parent / "desktop.lock"
                    for _ in range(50):
                        if lock.exists() and not lock.stat().st_size:
                            break
                        time.sleep(.1)
                    assert desktop.poll() is None and lock.stat().st_size == 0
                    print("PASS native launch and second-instance restore")


if __name__ == "__main__":
    main()
