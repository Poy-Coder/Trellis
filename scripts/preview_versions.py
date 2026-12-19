"""Preview document versions in a fresh demo. All files are disposable fixtures."""

import argparse
from contextlib import closing, contextmanager
from io import BytesIO
from pathlib import Path
import sqlite3
import os
import time
import webbrowser
from zipfile import ZipFile, ZIP_STORED, ZIP_DEFLATED
from preview_methods import demo as method_demo
from smoke_desk import ROOT


def office_fixtures():
    # With the optional Office libraries, exercise complete documents.
    # Keep CI usable with the standard library and deterministic ZIP parts.
    def package(parts, method=ZIP_DEFLATED):
        output = BytesIO()
        with ZipFile(output, "w", compression=method) as archive:
            for name, content in parts.items():
                archive.writestr(name, content)
        return output.getvalue()

    def document(kind, value):
        stream = BytesIO()
        try:
            if kind == "docx":
                from docx import Document

                obj = Document()
                obj.add_heading("星河项目研究报告", 0)
                obj.add_paragraph(value)
            elif kind == "pptx":
                from pptx import Presentation

                obj = Presentation()
                slide = obj.slides.add_slide(obj.slide_layouts[0])
                slide.shapes.title.text = "季度汇报"
                slide.placeholders[1].text = value
            else:
                from openpyxl import Workbook

                obj = Workbook()
                obj.active.append(["科目", "金额"])
                obj.active.append(["宣传物料", int(value)])
            obj.save(stream)
            return stream.getvalue()
        except ImportError:
            data = {"[Content_Types].xml": "<Types/>"}
            main = {
                "xlsx": "xl/workbook.xml",
                "docx": "word/document.xml",
                "pptx": "ppt/presentation.xml",
            }[kind]
            data[main] = "<demo/>"
            key = {
                "xlsx": "xl/worksheets/sheet1.xml",
                "pptx": "ppt/slides/slide1.xml",
            }.get(kind, main)
            data[key] = "<demo>" + value + "</demo>"
            return package(data)

    original = document("xlsx", "63842")

    def budget(amount):
        with ZipFile(BytesIO(original)) as source:
            parts = {name: source.read(name) for name in source.namelist()}
        sheet = "xl/worksheets/sheet1.xml"
        assert b"63842" in parts[sheet]
        parts[sheet] = parts[sheet].replace(b"63842", amount)
        return package(parts, ZIP_STORED)

    base = budget(b"63842")
    return {
        "年度预算.xlsx": base,
        "年度预算 (1).xlsx": base,
        "年度预算_副本.xlsx": base,
        "年度预算_修订版.xlsx": budget(b"64432"),
        "年度预算_最终版.xlsx": budget(b"105900"),
        "研究报告.docx": document("docx", "已核实全部样本，附补充说明。"),
        "备份/研究报告.docx": document("docx", "初步整理样本。"),
        "季度汇报.pptx": document("pptx", "本季度进展"),
        "季度汇报-v2.pptx": document("pptx", "本季度进展和下一季度计划"),
    }


@contextmanager
def demo(bin_dir):
    originals = {}

    def fixtures(folder):
        target = folder / "星河项目" / "材料"
        target.mkdir(parents=True)
        (target / "备份").mkdir()
        examples = [
            (
                "codex",
                "确认年度预算口径",
                "done",
                [
                    "年度预算.xlsx",
                    "年度预算 (1).xlsx",
                    "年度预算_修订版.xlsx",
                    "年度预算_最终版.xlsx",
                ],
            ),
            ("workbuddy", "复核预算明细", "done", ["年度预算_副本.xlsx"]),
            ("codex", "发布活动页面", "done", ["活动介绍.html", "活动介绍-排版.html"]),
            ("codex", "更新季度汇报", "doing", ["季度汇报.pptx", "季度汇报-v2.pptx"]),
            (
                "codex",
                "提交研究报告",
                "done",
                ["研究报告.docx", "备份/研究报告.docx", "研究报告.pdf"],
            ),
            (
                "workbuddy",
                "移交读书会资料",
                "done",
                ["会议纪要.md", "会议纪要.md.bak", "会议纪要-定稿.md"],
            ),
            (
                "codex",
                "汇总不同月份",
                "done",
                ["月报-202610.xlsx", "月报-202611.xlsx", "月报-202612.xlsx"],
            ),
            ("codex", "查找历史排期", "done", ["排期_备份.xlsx"]),
            ("codex", "交付培训资料", "done", ["培训手册.pdf", "培训手册_修订版.pdf"]),
            ("workbuddy", "复核印刷用文件", "done", ["培训手册.pdf"]),
        ]
        fixtures_by_name = office_fixtures()
        now = int(time.time())
        database = folder / "demo.db"
        assert database.is_file()
        with closing(sqlite3.connect(database)) as db:
            for n, (agent, title, status, names) in enumerate(examples):
                paths = [target / label for label in names]
                for i, path in enumerate(paths):
                    if path in originals:
                        continue
                    content = bytes([65 + i]) * (2400 + 3650 * n + 800 * i)
                    if names[i] in fixtures_by_name:
                        content = fixtures_by_name[names[i]]
                    elif n == 2:
                        content = (
                            "<!doctype html>\n<h1>活动介绍</h1>\n"
                            + ("<p>周末读书会</p>\n" if i else "")
                        ).encode()
                    elif n == 5:
                        content = (
                            "# 读书会\n\n下一步，整理笔记。\n"
                            + ("第二次校对。\n" if i == 2 else "")
                        ).encode()
                    path.write_bytes(content)
                    stamp = now - 86400 * (40 + n * 4) + i * 1800
                    os.utime(path, (stamp, stamp))
                    originals[path] = content
                db.execute(
                    """INSERT INTO tasks (id,project_id,branch_id,title,summary,status,
                    driver_agent,session_ref,created_at,updated_at)
                    SELECT ?,project_id,branch_id,?,?,?,?,?,created_at,updated_at
                    FROM tasks LIMIT 1""",
                    (
                        f"test-docs-{n}",
                        title,
                        "\n".join(f'文件 "{p}"' for p in paths),
                        status,
                        agent,
                        f"version-task-{n}",
                    ),
                )
            db.commit()
        # Deliberately absent from every task and conversation. No normal
        # inventory or automatic refresh should discover these files.
        for name in (
            "活动介绍_副本.html",
            "备份/活动介绍.html",
            "资料/活动介绍-修订版.html",
            "备份/更早/活动介绍_旧版.html",
            ".隐藏/活动介绍_新版.html",
            "~$活动介绍.html",
            "上次调研.md",
            "上次调研 (1).md",
        ):
            path = target / name
            path.parent.mkdir(exist_ok=True, parents=True)
            content = (
                originals[target / "活动介绍.html"]
                if name.endswith(".html")
                else b"demo research"
            )
            path.write_bytes(content)
            originals[path] = content

    with method_demo(bin_dir, fixtures) as (sample, url):
        yield sample, url, originals


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--bin-dir", type=Path, default=ROOT / "target/document-versions"
    )
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    with demo(args.bin_dir) as (sample, url, originals):
        sample.pair()
        if args.check:
            assert len(originals) > 16 and sample.manage()["items"][0]["ready"]
            print(
                "PASS mixed demo with isolated document fixtures and a reviewed trial"
            )
            return
        print(f"\n隔离演示已启动　{url}")
        print(
            "打开「产物与清理 → 文档版本」，在年度预算组点击「核对文件内容」，再勾选要处理的副本。"
        )
        print("也可以到「技能与插件 → 工作方法 · 实验」查看两次虚构试用的数据。")
        print("演示只使用临时文件，不会改动正式数据或联络真实 Agent。")
        webbrowser.open(url, new=2)
        try:
            input("在此窗口按回车退出并清理演示库。")
        except (KeyboardInterrupt, EOFError):
            pass


if __name__ == "__main__":
    main()
