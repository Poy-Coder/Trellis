"""Try the opt-in work method experiment with disposable demo data only."""

import argparse
from contextlib import contextmanager, ExitStack
from pathlib import Path
import shutil
import tempfile
import webbrowser

from smoke_desk import ROOT, port, service
from smoke_mcp import demo_session


RECIPE = {
    "title": "先分币种核小计，再核汇率",
    "keyword": "核对预算",
    "steps": "先按原币种逐项核对小计，找出不一致的组，再检查汇率日期和舍入规则。",
    "verify": "分组小计与原表相符，换算后合计与目标表一致。",
    "avoid": "缺少原币种明细，或汇率口径还没确定。",
    "metric": "rework",
}


class Example:
    """Protocol calls are scoped to the fresh test Hub by demo_session."""

    def __init__(self, hub):
        self.request, self.rpc, self.first = demo_session(hub, "codex")
        _, _, self.second = demo_session(hub, "workbuddy")
        self.project = self.post("projects", name="星河预算 · 演示")["id"]

    def post(self, path, **body):
        status, result = self.request("POST", "/api/" + path, body)
        if status != 200:
            raise RuntimeError(f"Demo {path} failed ({status}) {result}")
        return result

    def manage(self, action="view", **data):
        return self.post("work-methods", action=action, **data)

    def task(self, label, client="codex", project=None):
        task = self.post(
            "tasks", title="核对预算 · " + label, project_id=project or self.project
        )
        path = "tasks/" + task["id"] + "/access"
        old = self.post(path, action="query")
        self.post(path, action="claim", agent=client, version=old["version"])
        return task["id"]

    def accept(self, task):
        return self.post(f"tasks/{task}/move", status="done")

    def pair(self):
        self.manage("toggle", enabled=True)
        sample = {"proposal": RECIPE, "baseline": 3, "actual": 1, "checked": True}
        for label in ("一季度", "二季度"):
            task = self.task(label)
            self.first("claim_task", {"task_id": task})
            result = self.first(
                "report_progress",
                {
                    "task_id": task,
                    "status": "done",
                    "work_method": sample,
                    "summary": "演示任务自检通过，数值为虚构的示例。",
                },
            )
            record = result["work_method"]
            if not record.get("recorded"):
                raise RuntimeError(record.get("reason", "Demo trial failed"))
            self.accept(task)
            sample = {
                "id": record["id"],
                "round": record["round"],
                "baseline": 2,
                "actual": 0,
                "checked": True,
            }
        return self.task("三季度", "workbuddy")

    def packet(self, task):
        return self.second("get_resume_packet", {"task_id": task, "compact": True})


@contextmanager
def demo(bin_dir, setup=None):
    with (
        tempfile.TemporaryDirectory(prefix="trellis-methods-") as tmp,
        ExitStack() as stack,
    ):
        folder = Path(tmp).resolve()
        if folder.is_relative_to(ROOT.resolve()):
            raise RuntimeError("Please use a temporary folder outside the source tree.")
        for name in ("trellis.exe", "WebView2Loader.dll", "hubd.exe"):
            shutil.copyfile(bin_dir / name, folder / name)
        number = port()
        hub = stack.enter_context(
            service(folder, "hubd.exe", number, "--port", number, admin=True)
        )
        sample = Example(hub)
        if setup is not None:
            setup(folder)
        ui = port()
        url = stack.enter_context(
            service(folder, "trellis.exe", ui, "--port", number, "--preview", ui)
        )
        yield sample, url


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin-dir", type=Path, default=ROOT / "target/work-methods")
    parser.add_argument(
        "--check", action="store_true", help="exercise demo data without a browser"
    )
    args = parser.parse_args()
    with demo(args.bin_dir) as (sample, url):
        assert not sample.manage()["enabled"]
        task = sample.pair()
        card = sample.manage()["items"][0]
        assert card["ready"] and card["mode"] == "trial"
        assert "work_method" not in sample.packet(task)
        if args.check:
            sample.manage("share", id=card["id"], version=card["version"])
            assert sample.packet(task)["work_method"]["method"] == RECIPE
            print(
                "PASS fresh demo, two accepted tasks, no early sharing and scoped reuse"
            )
            return
        print(f"\n本机隔离演示　{url}\n所有任务和返工次数均为示例，退出后清理。")
        print(
            "打开「技能与插件 → 工作方法 · 实验」，查看两项任务的对照，可试试复核后共享。"
        )
        print("在这里按回车查看新 Agent 获得的内容，输入 q 退出演示。")
        webbrowser.open(url, new=2)
        try:
            while input().strip().lower() != "q":
                packet = sample.packet(task)
                offer = packet.get("work_method")
                if offer:
                    r = offer["method"]
                    print("\nWorkBuddy 读取「核对预算 · 三季度」时收到的方法")
                    for k in ("title", "keyword", "steps", "verify", "avoid", "metric"):
                        print("  ", r[k])
                else:
                    print("WorkBuddy 没有收到可复用的方法。")
                print("按回车重新查看，输入 q 退出。")
        except (KeyboardInterrupt, EOFError):
            pass


if __name__ == "__main__":
    main()
