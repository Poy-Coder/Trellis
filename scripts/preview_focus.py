"""Try the current Windows build with two sample tasks and disposable local data."""

import argparse
from contextlib import ExitStack, contextmanager
from pathlib import Path
import shutil
import tempfile
import webbrowser

from release import windows_build_env
from smoke_desk import ROOT, feed, port, service


@contextmanager
def demo(bin_dir):
    _, cache = windows_build_env()
    temp = cache / "Temp" if cache else None
    with tempfile.TemporaryDirectory(prefix="trellis-focus-", dir=temp) as tmp, ExitStack() as stack:
        folder = Path(tmp)
        for name in ("trellis.exe", "WebView2Loader.dll", "hubd.exe"):
            shutil.copyfile(bin_dir / name, folder / name)
        feed(folder, "editor", "idle", "--name", "编辑", "--title", "校对项目介绍",
             "--task-id", "primary", "--task-title", "校对项目介绍", "--task-status", "doing")
        feed(folder, "budget", "waiting", "--name", "预算助理", "--title", "复核季度预算",
             "--detail", "差旅费按自然季度还是财务季度？",
             "--task-id", "primary", "--task-title", "复核季度预算", "--task-status", "doing",
             "--task-blocked", "--memory-id", "policy", "--memory-title", "报表约定",
             "--memory", "按自然季度归档，金额取两位小数。")
        hub, ui = port(), port()
        while ui == hub:
            ui = port()
        stack.enter_context(service(folder, "hubd.exe", hub, "--port", hub))
        url = stack.enter_context(service(folder, "trellis.exe", ui, "--port", hub, "--preview", ui))
        yield folder, url


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin-dir", type=Path, default=ROOT / "target/focus")
    parser.add_argument("--check", action="store_true", help="check startup without opening a browser")
    args = parser.parse_args()
    for name in ("Trellis.exe", "hubd.exe", "WebView2Loader.dll"):
        if not (args.bin_dir / name).is_file():
            parser.error(f"找不到 {args.bin_dir / name}，请先按 docs/FOCUS.md 构建试用版。")
    with demo(args.bin_dir) as (_, url):
        if args.check:
            print("PASS temporary demo Hub and desktop preview")
            return
        print(f"已启动本机演示，浏览器地址为 {url}")
        print("先看「复核季度预算」的接续简报，记下决定后试试拟回复。")
        print("再到「继续工作」切换到「校对项目介绍」，从最近专注返回。")
        print("仅使用临时示例。请在此窗口按回车退出并清理，演示中的改动不会保留。")
        webbrowser.open(url, new=2)
        try:
            input()
        except (KeyboardInterrupt, EOFError):
            pass


if __name__ == "__main__":
    main()
