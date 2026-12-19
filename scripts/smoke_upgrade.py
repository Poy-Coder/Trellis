"""Require matching Hub identity, then verify normal confirmed edits in a disposable demo."""
import argparse
from contextlib import ExitStack
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import re
import shutil
import subprocess
from smoke_bridge import prepare_stub
import tempfile
from threading import Thread
import urllib.error
import urllib.request

from smoke_desk import BIN, HOST, port, service


class Legacy(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        if self.path == '/api/health':
            self.send_response(200)
            self.end_headers()
            self.wfile.write(b'{"name":"Trellis Hub","ok":true,"demo":true}')
        elif self.path == '/api/manager/turn':
            self.send_error(404)
        else:
            self.server.unexpected.append(self.path)
            self.send_error(403)

    def do_POST(self):
        self.server.unexpected.append(self.path)
        self.send_error(403)


def test(path):
    with tempfile.TemporaryDirectory(prefix='trellis-upgrade-') as tmp, ExitStack() as stack:
        folder = Path(tmp)
        for file in ('trellis.exe', 'hubd.exe', 'WebView2Loader.dll'):
            shutil.copy2(path / file, folder / file)
        local = urllib.request.build_opener(urllib.request.ProxyHandler({}))
        hub_port = port()
        # Exercise a verified shared listener and an earlier, unverified version.
        demo = stack.enter_context(service(folder, 'hubd.exe', hub_port, '--port', hub_port, admin=True))

        def state():
            status, data = demo.request("GET", "/api/state")
            assert status == 200 and data["server"]["demo"] is True
            return data
        current = state()['tasks'][0]
        old = stack.enter_context(ThreadingHTTPServer((HOST, 0), Legacy))
        old.unexpected = []
        prepare_stub(old, folder, demo=True)
        Thread(target=old.serve_forever, daemon=True).start()
        stack.callback(old.shutdown)
        # A successful legacy health response alone cannot authorize a launch.
        refused = subprocess.run(
            [folder / 'trellis.exe', '--demo', '--data-dir', folder,
             '--port', str(old.server_port), '--preview', port()], cwd=folder,
            capture_output=True, creationflags=subprocess.CREATE_NO_WINDOW, timeout=20)
        assert refused.returncode == 1 and not old.unexpected
        assert state()['tasks'][0] == current
        ui = port()
        base = stack.enter_context(service(folder, 'trellis.exe', ui,
                                           '--port', hub_port, '--preview', ui))
        with local.open(base, timeout=5) as resp:
            token = re.search('name="desk" content="([^"]+)"', resp.read().decode())[1]
        payload = {k: current[k] for k in ('id', 'title', 'status', 'priority', 'updated_at', 'labels')}
        payload.update(field='labels', value=['升级测试'])
        req = urllib.request.Request(base + '/desk/manager-change', data=json.dumps(payload).encode(),
                                     headers={'Content-Type': 'application/json', 'X-Trellis': token})
        with local.open(req, timeout=8) as resp:
            assert json.load(resp)['labels'] == ['升级测试']
        try:
            local.open(req, timeout=8)
            raise AssertionError('Replay of stale preview was accepted')
        except urllib.error.HTTPError as exc:
            assert exc.code == 400
        saved = next(t for t in state()['tasks'] if t['id'] == current['id'])
        assert saved['labels'] == ['升级测试']
        assert saved['status'] == current['status']
        assert not old.unexpected, old.unexpected
        print('PASS unverified Hub refused, matched Hub shared, confirmed edit and stale-preview rejection')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--bin-dir', type=Path, default=BIN)
    test(parser.parse_args().bin_dir)
