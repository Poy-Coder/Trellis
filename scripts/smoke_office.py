"""Local demo only. Test read-only mapping, work resumption and artifact search."""
import argparse
import os
import re
import shutil
import sqlite3
import tempfile
import time
from contextlib import ExitStack, closing
from pathlib import Path

from playwright.sync_api import sync_playwright, expect
from smoke_desk import BIN, ROOT, service, feed, port


def exercise(page, folder, screens):
    def go(name):
        page.locator('.sidebar').get_by_title(name,exact=True).click()
    def shot(name):
        if screens:
            expect(page.locator('.toast')).to_have_count(0)
            # The temporary demo directory can include a real Windows username.
            page.evaluate("""prefix => {
                const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT)
                window.demoPaths = []
                while (walker.nextNode()) {
                    const node = walker.currentNode
                    if (!node.data.includes(prefix)) continue
                    window.demoPaths.push([node, node.data])
                    node.data = node.data.replaceAll(prefix, 'D:\\\\Demo')
                }
            }""", str(folder))
            try:
                page.screenshot(path=ROOT / 'docs/screenshots' / ('desk-'+name+'.png'),animations='disabled')
            finally:
                page.evaluate("() => { for (const [node, value] of window.demoPaths) node.data = value; delete window.demoPaths }")
    def click(text):
        dialog.get_by_role('button',name=text,exact=True).click()
    dialog=page.get_by_role('dialog')
    go('管理助手')
    page.get_by_title('管理助手',exact=True).wait_for()
    ask=page.get_by_label('询问管理助手')
    ask.fill('帮我接入「Nova」')
    ask.press('Enter')
    expect(dialog).to_have_accessible_name('接入助手')
    expect(dialog.get_by_label('新 Agent 名称')).to_have_value('Nova')
    folderpath=folder/'demo-feeds'/'Nova'
    inp=dialog.get_by_label('本机文件或目录',exact=True)
    inp.fill(str(folderpath))
    click('只读检查')
    expect(dialog.locator('.sourcePath')).to_contain_text('tasks.db')
    expect(dialog.locator('.discoverGrid').first.get_by_label('记录用途')).to_have_value('tasks')
    click('试读记录')
    expect(dialog.locator('.sampleList')).to_contain_text('2 项任务')
    expect(dialog).not_to_contain_text('private_marker')
    click('确认接入')
    expect(dialog).to_have_count(0)
    expect(page.locator('.sidebar')).to_contain_text('Nova')
    page.reload()
    go('任务看板')
    title='整理销售月报'
    article='撰写秋季专栏'
    expect(page.locator('.lane.todo .card').filter(has_text=article)).to_have_count(1)
    card=page.locator('.lane.doing .card').filter(has_text=title)
    expect(card).to_have_count(1)
    card.get_by_text('详情',exact=True).click()
    click('暂存进度')
    note='正文已经完成，核对西南区小计后提交。'
    dialog.get_by_label('接续备注').fill(note+' '+str(folder/'月报 初稿.xlsx'))
    click('今天')
    click('保存暂存')
    expect(dialog).to_have_accessible_name('任务详情')
    dialog.get_by_title('关闭',exact=True).click()
    page.reload()
    go('继续工作')
    entry=page.locator('.resumeEntry').filter(has_text=title)
    expect(entry).to_contain_text(note)
    expect(entry).to_contain_text('到期接续')
    shot('resume')
    entry.get_by_role('button', name='生成交接工单',exact=True).click()
    text=dialog.get_by_label('工单内容')
    path=str(folder/'月报 初稿.xlsx')
    expect(text).to_have_value(re.compile('核对西南区'))
    assert path not in text.input_value()
    click('附加产物')
    dialog.get_by_label(path,exact=True).check()
    expect(text).to_have_value(re.compile(re.escape(path)))
    assert text.input_value().count(path)==1
    click('取消附加')
    assert path not in text.input_value()
    dialog.get_by_title('关闭',exact=True).click()
    entry.get_by_role('button', name='找产物',exact=True).click()
    expect(page.locator('.afContext')).to_contain_text(title)
    expect(page.locator('.afEntry')).to_have_count(1,timeout=15000)
    expect(page.locator('.afEntry')).to_contain_text('月报 初稿.xlsx')
    page.get_by_text('清除限定',exact=True).click()
    expect(page.locator('.afEntry')).to_have_count(4,timeout=15000)
    expect(page.locator('.afMetric.af-output .afNumber strong')).to_have_text('2')
    expect(page.locator('.afMetric.af-script .afNumber strong')).to_have_text('1')
    expect(page.locator('.afMetric.af-old-script .afNumber strong')).to_have_text('1')
    expect(page.locator('.afMetric.af-old .afNumber strong')).to_have_text('1')
    shot('artifacts')
    source=page.get_by_label('引用来源',exact=True)
    source.select_option('task')
    expect(page.locator('.afEntry')).to_have_count(1)
    source.select_option('memory')
    expect(page.locator('.afEntry')).to_have_count(4)
    source.select_option('')
    for width in (1050,860):
        page.set_viewport_size({'width':width,'height':750})
        assert page.locator('main').evaluate('e=>e.scrollWidth-e.clientWidth')<=1
    page.set_viewport_size({'width':1350,'height':840})
    page.locator('.afMetric.af-candidate').click()
    expect(page.locator('.afEntry')).to_have_count(1)
    expect(page.locator('.afEntry')).to_contain_text('export.log')
    go('管理助手')
    ask.fill('记忆中的月报放在哪？')
    ask.press('Enter')
    expect(source).to_have_value('memory')
    expect(page.locator('.afEntry')).to_have_count(1)
    expect(page.locator('.afEntry')).to_contain_text('月报 初稿.xlsx')
    go('待处理')
    row=page.locator('.alertRow').filter(has_text=title)
    expect(row).to_contain_text('到期接续')
    row.click()
    expect(dialog.get_by_role('checkbox')).to_be_checked()
    click('恢复跟进')
    expect(row).to_have_count(0)
    page.reload()
    go('记忆库')
    expect(page.locator('.docRow').filter(has_text='接续 · '+title)).to_have_count(1)
    go('任务看板')
    page.locator('.lane.todo .card').filter(has_text=article).get_by_text('详情',exact=True).click()
    click('记下产物')
    dialog.locator('textarea').fill(str(folder/'秋季专栏.docx'))
    click('保存记忆')
    click('找产物')
    expect(page.locator('.afEntry')).to_have_count(1)
    expect(page.locator('.afEntry')).to_contain_text('秋季专栏.docx')
    go('任务看板')
    card.get_by_text('详情',exact=True).click()
    click('找产物')
    expect(page.locator('.afEntry')).to_have_count(1)
    expect(page.locator('.afEntry')).to_contain_text('月报 初稿.xlsx')
    print('PASS archived progress, cross-task isolation and selective path handoff')
    go('接入设置')
    page.get_by_role('button',name='管理映射').click()
    click('移除映射')
    click('确认仅移除本地映射')
    expect(page.locator('.sidebar')).not_to_contain_text('Nova')
    print('PASS unknown SQLite mapping, local reminder, ticket, filtered artifacts, cleanup and detach')


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--bin-dir',type=Path,default=BIN)
    parser.add_argument('--screenshots',action='store_true')
    args=parser.parse_args()
    with tempfile.TemporaryDirectory(prefix='trellis-office-') as tmp, ExitStack() as stack:
        folder=Path(tmp)
        for fn in ('trellis.exe','hubd.exe','WebView2Loader.dll'):
            shutil.copyfile(args.bin_dir/fn,folder/fn)
        source=folder/'demo-feeds'/'Nova'
        source.mkdir(parents=True)
        db=source/'tasks.db'
        with closing(sqlite3.connect(db)) as conn:
            conn.execute('create table tasks(id text,sessionId text,title text,status text,updatedAt integer, secret text)')
            conn.executemany('insert into tasks values(?,?,?,?,?,?)',[
                ('t1','s1','整理销售月报','in_progress',int(time.time()),'private_marker'),
                ('t2','s1','撰写秋季专栏','todo',int(time.time()),'private_marker')])
            conn.commit()
        refs=[folder/name for name in ['月报 初稿.xlsx','秋季专栏.docx','报表清洗.py','export.log']]
        for f in refs:
            f.write_bytes(b'demo'*100)
        old=time.time()-120*86400
        for f in refs[1:]:
            os.utime(f,(old,old))
        (source/'.env').write_text('private_marker')
        initial={f:f.read_bytes() for f in [db,*refs]}
        feed(folder,'publisher','done','--name','编辑部','--title','发布准备',
             '--memory-id','outputs','--memory-title','发布文件位置','--memory',
             '\n'.join('文件 "'+str(f)+'"' for f in refs))
        hub=port()
        stack.enter_context(service(folder,'hubd.exe',hub,'--port',hub))
        ui=port()
        url=stack.enter_context(service(folder,'trellis.exe',ui,'--port',hub,'--preview',ui))
        pw=stack.enter_context(sync_playwright())
        b=pw.chromium.launch(channel='msedge',headless=True)
        stack.callback(b.close)
        page=b.new_page(viewport={'width':1350,'height':840},locale='zh-CN')
        errors=[]
        page.on('pageerror',lambda e:errors.append(str(e)))
        page.on('response',lambda r:errors.append((r.url,r.status)) if '/desk/' in r.url and not r.ok else None)
        page.set_default_timeout(8000)
        page.goto(url)
        try:
            exercise(page,folder,args.screenshots)
        finally:
            assert not errors,errors
        assert all(path.read_bytes()==content for path,content in initial.items())
        assert len(list(source.iterdir()))==2
        print('PASS untouched original files and no SQLite sidecars')


if __name__=='__main__':
    main()
