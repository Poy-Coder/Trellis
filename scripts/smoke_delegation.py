"""Exercise the complete drawer -> original source -> recall flow in a disposable demo."""
import argparse
import json
import shutil
import sqlite3
import tempfile
from contextlib import ExitStack, closing
from pathlib import Path
from playwright.sync_api import sync_playwright, expect
from smoke_desk import BIN, port, service
from smoke_mcp import demo_session


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--bin-dir', type=Path, default=BIN)
    parser.add_argument('--screenshot',type=Path,help='Write a local demo-only view for layout checks')
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix='trellis-order-') as tmp, ExitStack() as stack:
        root = Path(tmp)
        for name in ('trellis.exe', 'WebView2Loader.dll', 'hubd.exe'):
            shutil.copyfile(args.bin_dir / name, root / name)
        hub = port()
        base = stack.enter_context(service(root, 'hubd.exe', hub, '--port', hub, admin=True))
        files = [root / name for name in ('task-1.tmp', 'disk-usage.log', '交付包.zip', '共用.log', '安装脚本.ps1')]
        originals = {file: bytes([i]) * (1200 + 100 * i) for i, file in enumerate(files)}
        for file, content in originals.items():
            file.write_bytes(content)
        database = root / 'demo.db'
        assert database.is_file()
        with closing(sqlite3.connect(database)) as db:
            for i, (agent, title, group) in enumerate([
                ('codex', '验收桌面新版', files[:4]),
                ('myagents', '复核升级脚本', files[3:]),
            ]):
                db.execute("""INSERT INTO tasks (id,project_id,branch_id,title,summary,status,
                    driver_agent,session_ref,created_at,updated_at)
                    SELECT ?,project_id,branch_id,?,?,'done',?,'same-session-id',created_at,updated_at
                    FROM tasks LIMIT 1""",
                    ('test-files-' + str(i), title, '\n'.join(f'文件 "{x}"' for x in group), agent))
            db.commit()
        ui = port()
        url = stack.enter_context(service(root, 'trellis.exe', ui, '--port', hub, '--preview', ui))
        pw = stack.enter_context(sync_playwright())
        browser = pw.chromium.launch(channel='msedge', headless=True)
        stack.callback(browser.close)
        page = browser.new_page(viewport={'width': 1360, 'height': 820}, locale='zh-CN')
        page.set_default_timeout(7000)
        errors = []
        page.on('pageerror', lambda error: errors.append(str(error)))
        page.goto(url)
        page.locator('.sidebar').get_by_title('产物与清理', exact=True).click()
        drawers = page.locator('.afDrawer')
        expect(drawers).to_have_count(3)
        drawer = drawers.filter(has_text='task-1.tmp')
        head = drawer.locator('.afDrawerHead')
        expect(head).to_contain_text('清理候选 2')
        expect(head).to_contain_text('保留 1')
        expect(drawer.locator('.afContents')).to_be_hidden()
        head.click()
        expect(drawer.locator('.afEntry:visible')).to_have_count(3)
        expect(drawer.locator('input:checked')).to_have_count(2)
        expect(drawer.locator('.afEntry').filter(has_text='交付包.zip')).to_contain_text('建议保留')
        expect(drawers.filter(has_text='共用.log').locator('.afDrawerHead')).to_contain_text('保留 1')
        for width in (1300, 1020, 860):
            page.set_viewport_size({'width': width, 'height': 790})
            assert page.locator('main').evaluate('e => e.scrollWidth-e.clientWidth') <= 1
            assert drawer.evaluate('e => e.scrollWidth-e.clientWidth') <= 1
        page.set_viewport_size({'width': 1360, 'height': 820})
        if args.screenshot:
            page.set_viewport_size({'width': 1360, 'height': 1020})
            page.add_style_tag(content='.afFile small{visibility:hidden}')
            page.screenshot(path=str(args.screenshot))
        log = drawer.locator('.afEntry').filter(has_text='disk-usage.log')
        log.locator('.afMeta').click()
        log.get_by_role('button', name='保留此文件').click()
        expect(head).to_contain_text('清理候选 1')
        expect(log).to_contain_text('手动保留')
        page.reload()
        page.locator('.sidebar').get_by_title('产物与清理', exact=True).click()
        expect(head).to_contain_text('清理候选 1')
        head.click()
        log.locator('.afMeta').click()
        log.get_by_role('button', name='撤销手动保留').click()
        expect(head).to_contain_text('清理候选 2')
        expect(drawer.locator('input:checked')).to_have_count(2)
        drawer.get_by_role('button', name='派回原会话处理').click()
        queue = page.locator('.af > .workQueue')
        expect(queue).to_contain_text('1 未结')
        with closing(sqlite3.connect(database)) as db:
            orders = db.execute("SELECT body FROM capability_orders WHERE id LIKE 'job-%'").fetchall()
            assert len(orders) == 1
            job = json.loads(orders[0][0])
            assert job['target']['agent'] == 'codex' and job['status'] == 'todo'
            assert len(job['target']['thread']) == 64 and str(root) not in json.dumps(job, ensure_ascii=False)
            assert {f['name'] for f in job['target']['goal']['files']} == {f.name for f in files[:2]}
        page.reload()
        page.locator('.sidebar').get_by_title('产物与清理', exact=True).click()
        expect(queue).to_contain_text('1 未结')
        head.click()
        expect(drawer.locator('input:disabled')).to_have_count(2)
        queue.locator('summary').first.click()
        queue.locator('.workRecord > summary').first.click()
        queue.get_by_role('button', name='撤回', exact=True).click()
        queue.get_by_role('button', name='确认撤回').click()
        expect(queue).to_contain_text('0 未结')
        expect(drawer.locator('input:disabled')).to_have_count(0)
        # A second job uses the real Hub protocol. A partial return must
        # carry forward the kept item without asking to process it again.
        drawer.get_by_role('button', name='只选候选').click()
        drawer.get_by_role('button', name='派回原会话处理').click()
        expect(queue).to_contain_text('1 未结')
        _, _, call = demo_session(base, 'codex')
        pending = call('get_context')['work_orders']
        assert len(pending) == 1
        job_id = pending[0]['task_id']
        assert job_id != job['id']
        claims = {'task_id':job_id}
        first = call('claim_task', claims)['task']
        keep, retry = job['target']['goal']['files']
        reply = call('report_progress', {
            **claims, 'status':'done', 'claim_id':first['claim_id'], 'summary':'已核对一项，另一项暂时无法确认',
            'outcomes':[{'id':keep['id'],'result':'kept'},{'id':retry['id'],'result':'failed'}],
        })
        assert reply['task']['status'] == 'review'

        def open_review():
            page.reload()
            page.locator('.sidebar').get_by_title('待处理', exact=True).click()
            page.locator('.signalRow').filter(has_text='工单待验收').get_by_text('核对 2 份产物', exact=True).first.click()
            sheet = page.locator('.sheetBody .workRecord:visible')
            expect(sheet).to_contain_text('原位置仍在，元数据未变')
            return sheet

        check = open_review()
        check.get_by_role('button', name='退回未核实项').click()
        check.get_by_label('决定依据').fill('请确认「另一份文件」是否仍被使用')
        check.get_by_role('button', name='确认退回补充').click()
        expect(check).to_contain_text('待接手')
        second = call('claim_task', claims)['task']
        assert first['claim_id'] != second['claim_id']
        assert keep['id'] not in second['instruction'] and retry['id'] in second['instruction']
        assert r'\u300C另一份文件\u300D' in second['instruction'] and '「另一份文件」' not in second['instruction']
        follow = call('report_progress', {
            **claims, 'status':'done', 'claim_id':second['claim_id'], 'summary':'核对完成，均需保留',
            'outcomes':[{'id':retry['id'],'result':'kept'}],
        })
        assert follow['task']['status'] == 'review'
        check = open_review()
        expect(check.get_by_role('button', name='退回未核实项')).to_have_count(0)
        check.get_by_role('button', name='验收工单', exact=True).click()
        check.get_by_role('button', name='确认验收工单').click()
        expect(page.locator('.signalRow').filter(has_text='工单待验收')).to_have_count(0)
        assert call('get_resume_packet', claims)['task']['status'] == 'done'
        assert all(f.read_bytes() == content for f, content in originals.items())
        assert not errors, errors
        print('PASS session scope, shared retention, batch handoff, reload, recall, per-file retry, acceptance, narrow layout, unchanged files')


if __name__ == '__main__':
    main()
