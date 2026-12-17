"""Check the desktop against a running legacy Hub using a temporary demo DB only."""
import argparse
from contextlib import ExitStack
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import re
import shutil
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
        # A separate demo Hub owns the database so the test also covers concurrent access.
        demo = stack.enter_context(service(folder, 'hubd.exe', hub_port, '--port', hub_port))

        def state():
            with local.open(demo + '/api/state', timeout=4) as resp:
                data = json.load(resp)
                assert data['server']['demo'] is True
                return data
        current = state()['tasks'][0]
        old = stack.enter_context(ThreadingHTTPServer((HOST, 0), Legacy))
        old.unexpected = []
        Thread(target=old.serve_forever, daemon=True).start()
        stack.callback(old.shutdown)
        ui = port()
        base = stack.enter_context(service(folder, 'trellis.exe', ui,
                                           '--port', str(old.server_port), '--preview', ui))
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
        print('PASS legacy Hub compatibility, confirmed edit and stale-preview rejection without restart')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--bin-dir', type=Path, default=BIN)
    test(parser.parse_args().bin_dir)
