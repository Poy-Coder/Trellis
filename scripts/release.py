"""Prepare and publish Trellis from the Windows checkout. Default to a read-only plan."""
import argparse
import datetime
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import time
from zipfile import BadZipFile

if __package__:
    from . import release_github as github
    from .package_windows import desktop_version, write_asset
    from .release_verify import PRIVATE, has_setup, setup_name, verify_archive, verify_setup, write_checksums
else:
    import release_github as github
    from package_windows import desktop_version, write_asset
    from release_verify import PRIVATE, has_setup, setup_name, verify_archive, verify_setup, write_checksums

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "target/releases"
FILES = ("crates/desk/Cargo.toml", "Cargo.lock", "README.md", "README.en.md", "CHANGELOG.md")
VERSION = r"(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)"
check = github.check


def version_key(version):
    check(re.fullmatch(VERSION, version, flags=re.ASCII), "请使用三段数字版本号，例如 0.11.0")
    return tuple(map(int, version.split(".")))


def downloads(text, name, old, version):
    """Source-only branches start with an empty, explicitly bounded section."""
    start = "<!-- trellis:downloads:start -->"
    end = "<!-- trellis:downloads:end -->"
    check(text.count(start) == text.count(end) == 1 and text.index(start) < text.index(end),
          f"{name} 的下载区标记缺失、重复或顺序有误")
    before, section = text.split(start)
    current, after = section.split(end)
    check(not current.strip() or current.strip().startswith(f"[Trellis v{old}]("),
          f"{name} 的下载区版本与桌面不匹配")
    zh = name == "README.md"
    change = "更新记录" if zh else "What's new"
    base = f"{github.URL}/releases"
    title = (f"[Trellis v{version}]({base}/tag/v{version}) · [{change}](CHANGELOG.md) · "
             f"[{github.SUMS}]({base}/download/v{version}/{github.SUMS})")
    rows = [title, "", "| 系统 | 下载 |" if zh else "| Platform | Download |", "| --- | --- |"]
    assets = github.filenames(version)[:-1]
    labels = ["Windows x64 便携版" if zh else "Windows x64 portable",
              "macOS 14+ · Apple 芯片" if zh else "macOS 14+ · Apple silicon", "macOS 14+ · Intel"]
    if has_setup(version):
        assets[0], assets[1] = assets[1], assets[0]
        labels.insert(0, "Windows x64 安装与升级（推荐）" if zh else "Windows x64 installer (recommended)")
    for label, asset in zip(labels, assets, strict=True):
        rows.append(f"| {label} | [{asset}]({base}/download/v{version}/{asset}) |")
    return before + start + "\n" + "\n".join(rows) + "\n" + end + after


def prepare(root, old, version, messages):
    """Compute every edit in memory first. Only touch the desktop's own versions."""
    check(version_key(version) > version_key(old), f"新版本应高于 {old}")
    check(messages and all(m.strip() and "\n" not in m and "\r" not in m for m in messages),
          "请用 -m 提供一条更新说明，可重复传入多条")
    original = {name: (root / name).read_bytes() for name in FILES}
    texts = {name: raw.decode("utf-8").replace("\r\n", "\n") for name, raw in original.items()}
    for name in FILES[:2]:
        pattern = r'(?m)(^name = "trellis"\nversion = ")' + re.escape(old) + '"'
        texts[name], count = re.subn(pattern, lambda m: m[1] + version + '"', texts[name])
        check(count == 1, f"无法定位 {name} 中的 trellis 版本")
    for name in FILES[2:4]:
        texts[name] = downloads(texts[name], name, old, version)
    history = texts["CHANGELOG.md"]
    start = history.index("## [")
    check(history.startswith(f"## [{old}]", start), "CHANGELOG.md 的最近版本与桌面不匹配")
    title = f"## [{version}]({github.URL}/releases/tag/v{version}) · {datetime.date.today()}"
    bullets = "\n".join(f"- {m.strip()}" for m in messages)
    texts["CHANGELOG.md"] = history[:start] + title + "\n\n" + bullets + "\n\n" + history[start:]
    return {name: text.replace("\n", "\r\n" if b"\r\n" in original[name] else "\n").encode()
            for name, text in texts.items()}


def notes(version, history):
    section = history.split("\n## ", 2)[1]
    check(section.startswith(f"[{version}]("), "找不到当前版本的更新记录")
    changes = section.split("\n", 1)[1].strip()
    base = github.URL
    files = github.filenames(version)
    titles = ["Windows x64 便携版", "macOS 14+ · Apple 芯片", "macOS 14+ · Intel", "SHA256SUMS.txt"]
    windows = "完整解压后运行 `Trellis.exe`。升级前请先退出工作台及对应的 Hub，备份 `data/` 后替换程序文件。"
    if has_setup(version):
        titles.insert(0, "Windows x64 安装与升级（推荐）")
        files[0], files[1] = files[1], files[0]
        windows = ("双击安装包。升级 v0.13 至 v0.17 的完整发行包或 v0.18 起带校验清单的原生版时，请先保存工作，选择原程序目录。"
                   "安装器会先备份数据库。更早或改动过的版本请备份 data 后使用便携版。")
    mac = "升级时先退出工作台和对应的 Hub，再选择「替换」。"
    if version_key(version) >= (2, 0, 0):
        windows = "运行安装器或完整解压便携包。从 v0.22 升级请另选空目录。"
        mac = "从 v0.22 升级时，请在首次启动前备份并移走旧的 `~/Library/Application Support/Trellis/data`。"
    if version_key(version) >= (2, 0, 1):
        windows = ("请先退出工作台与 Hub，另存旧数据。安装器可原地升级，校验通过后清理旧程序、"
                   "已验证的升级备份和识别出的 v0.x 旧数据。使用便携包时请另选空目录解压。")
    links = "\n".join(f"- [{title}]({base}/releases/download/v{version}/{name})"
                      for title, name in zip(titles, files, strict=True))
    return f"""## 本次更新

{changes}

## 下载

{links}

## 安装与升级

- Windows x64 使用系统 SQLite，请先安装系统更新。发行程序未签名。{windows}
- Mac 请将 `Trellis.app` 拖入「应用程序」。{mac}应用使用本地签名，未经过 Apple 公证。
- 请勿分享个人数据或访问令牌。

[使用手册]({base}/blob/v{version}/docs/V2.md) · [更新记录]({base}/blob/v{version}/CHANGELOG.md) · [数据与隐私]({base}/blob/v{version}/SECURITY.md)
"""


def git(*args):
    return subprocess.check_output(["git", *args], cwd=ROOT).decode("utf-8").rstrip("\r\n")


def paths(*args):
    command, *options = args
    return set(git(command, "-z", *options).split("\0")) - {""}


def new_sources():
    unknown = paths("ls-files", "--others", "--exclude-standard", "--",
                    "crates", "scripts", "docs", ".github", "xtask")
    # Pick up new code alongside tracked edits. Data, screenshots, notes and
    # other resources require an explicit git add, even in interactive mode.
    sources = {p for p in unknown if re.fullmatch(
        r"crates/[^/]+/(?:build\.rs|(?:src|tests)/.+\.rs|Cargo\.toml)|scripts/[\w.-]+\.(?:py|sh|ps1)"
        r"|xtask/(?:Cargo\.toml|Info\.plist\.in|build\.rs|src/(?:bin/|install/)?[\w-]+\.rs)",
        p)}
    pending = {p for p in unknown - sources if p.startswith(("crates/", "scripts/", "docs/", ".github/", "xtask/"))}
    check(not pending, "有未纳入版本管理的项目文件，请 git add 要发布的资源或移走无关文件。\n"
          + "\n".join(sorted(pending)))
    return sources


def inspect_changes(branch="main"):
    check(git("branch", "--show-current") == branch, f"请在 {branch} 上运行，脚本不会自动切换或合并分支")
    for option in ([], ["--push"]):
        remote = git("remote", "get-url", *option, "--all", "origin").removesuffix(".git")
        check(remote in (github.URL, f"git@github.com:{github.REPO}"), "origin 必须指向 Trellis 官方仓库")
    check(not git("ls-files", "-u"), "请先处理 Git 冲突")
    for ref in ("MERGE_HEAD", "CHERRY_PICK_HEAD", "REVERT_HEAD", "rebase-merge", "rebase-apply"):
        check(not (ROOT / git("rev-parse", "--git-path", ref)).exists(), "当前有未完成的 Git 操作")
    staged = paths("diff", "--cached", "--no-renames", "--name-only")
    unstaged = paths("diff", "--no-renames", "--name-only")
    check(not staged.intersection(unstaged), "有部分暂存的文件，请先核对并完成暂存")
    return staged | unstaged | new_sources()


def snapshot(names):
    return {name: github.sha((ROOT / name).read_bytes()) if (ROOT / name).exists() else None
            for name in names}


def screen(name, data):
    path = Path(name)
    check(path.parts[0] in (".github", "crates", "scripts", "docs") or
          re.fullmatch(r"xtask/(?:Cargo\.toml|Info\.plist\.in|build\.rs|src/(?:bin/|install/)?[\w-]+\.rs)", name) or
          (len(path.parts) == 1 and name in (".gitattributes", ".gitignore", "Cargo.toml", "Cargo.lock",
                                           "LICENSE", "run.ps1", "release.cmd", "试用新版.cmd", "README.md", "README.en.md",
                                           "AGENTS.md", "SECURITY.md", "CONTRIBUTING.md", "CHANGELOG.md", "THIRD_PARTY_NOTICES.md")),
          f"不在发布源码范围内，已停止  {name}")
    check(not re.search(r"(?i)(^|/)(data|target|node_modules|\.env[^/]*|\.codex|\.git|\.tools)(/|$)"
                        r"|\.(?:sqlite\w*|db|log|jsonl|pem|key|pfx|zip|exe|dll|lnk)$", name)
          and not data.startswith(b"SQLite format 3") and not PRIVATE.search(data),
          f"文件可能包含个人数据或本地配置，已停止  {name}")
    for folder in (ROOT, Path.home()):
        for value in (str(folder), folder.as_posix(), str(folder).replace("\\", "\\\\")):
            check(value.encode().lower() not in data.lower(), f"文件包含本机路径，已停止  {name}")


def run(*args, env=None):
    print(">", *args, flush=True)
    subprocess.run(args, cwd=ROOT, check=True, env=env)



def push_main(commit):
    """Check the actual remote before retrying an interrupted push."""
    base = git("rev-parse", "origin/main")
    for attempt in range(4):
        if attempt:
            time.sleep(2 ** attempt)
        try:
            current = git("ls-remote", "origin", "refs/heads/main").split()[0]
            if current == commit:
                return
            check(current == base, "远端 main 已更新，未覆盖，请先同步")
            if attempt < 3:
                run("git", "push", "origin", f"{commit}:refs/heads/main")
        except subprocess.CalledProcessError:
            print("正在重新核对远端 main", flush=True)
    raise RuntimeError("无法确认 Git 推送结果，请检查网络和仓库权限")


def windows_build_env():
    """Keep this checkout's build and test settings local to child processes."""
    env = os.environ.copy()
    setting = ROOT / ".tools/build-cache.txt"
    if not setting.is_file():
        return env, None
    cache = Path(setting.read_text(encoding="utf-8-sig").strip())
    check(cache.is_absolute() and cache.is_dir(), "请检查本机 .tools/build-cache.txt 中的缓存目录")
    cache = cache.resolve()
    # The desktop detects a source checkout from any ancestor of its EXE.
    # Demo copies and installer tests must be outside it.
    check(not cache.is_relative_to(ROOT.resolve()), "请将测试临时目录放在源码树以外")
    for subdir in ("Temp", "cargo"):
        (cache / subdir).mkdir(exist_ok=True)
    temp = str(cache / "Temp")
    env.update(TEMP=temp, TMP=temp, TMPDIR=temp, CARGO_HOME=str(cache / "cargo"))
    return env, cache


def build_windows(version, folder):
    check(os.name == "nt", "请在 Windows 上执行打包")
    env, cache = windows_build_env()
    env["CARGO_TARGET_DIR"] = str(OUT / "build")
    # Use the encoded form to support workspaces containing spaces.
    flags = [f"--remap-path-prefix={p}={to}" for p, to in
             ((Path.home(), "/build/home"), (ROOT, "/build/trellis"))]
    if cache:
        flags.insert(0, f"--remap-path-prefix={cache}=/build/cache")
    env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(flags)
    binaries = folder / "bin"
    archive = folder / github.filenames(version)[0]
    setup = folder / setup_name(version)
    packages = [archive, setup] if has_setup(version) else [archive]
    marker = folder / "windows.ok"
    if (marker.exists() and all(p.is_file() for p in packages) and
            marker.read_text().splitlines() == [github.sha(p.read_bytes()) for p in packages]):
        verify_archive(archive, version, "windows-x64", bin_dir=binaries)
        if has_setup(version):
            verify_setup(setup, archive, version)
        print("复用该提交已测试的 Windows 构建")
        return
    xtask = ("cargo", "run", "--locked", "--release", "-p", "xtask", "--")
    python = (sys.executable, "-X", "utf8")
    run(*xtask, "test", env=env)
    run(*python, "-m", "unittest", "discover", "-s", "scripts", "-p", "test_*.py", env=env)
    # Build into a fresh child so that an interrupted attempt cannot mix
    # old and new files. Verify the two public assets before promoting them.
    with tempfile.TemporaryDirectory(dir=folder, prefix="stage-") as temp:
        stage = Path(temp)
        run(*xtask, "dist", str(stage), env=env)
        run(*python, "scripts/smoke_mcp.py", "--bin-dir", str(stage / "bin"), "--all-clients", env=env)
        run(*python, "scripts/smoke_setup.py", "--folder", str(stage), env=env)
        digests = [verify_archive(stage / archive.name, version, "windows-x64", bin_dir=stage / "bin"),
                   verify_setup(stage / setup.name, stage / archive.name, version)]
        binaries.mkdir(exist_ok=True)
        for name in ("Trellis.exe", "hubd.exe"):
            write_asset(binaries / name, (stage / "bin" / name).read_bytes())
        for path in packages:
            write_asset(path, (stage / path.name).read_bytes())
    write_asset(marker, "\n".join(digests).encode("ascii"))


def record_delivery(version, commit, stage, assets=None):
    """Small local, bounded receipts. Never include command output or paths."""
    assets = assets or {}
    target = ROOT / "data" / "release-evidence.json"
    try:
        version_key(version)
        if not re.fullmatch(r"[0-9a-f]{40}", commit):
            raise ValueError("提交标识无效")
        expected = set(github.filenames(version)[:-1])
        if stage == "candidate":
            expected = {name for name in expected if "-windows-" in name}
        elif stage in ("build_failed", "publication_unverified"):
            expected = set()
        elif stage not in ("published", "verified"):
            raise ValueError("未知发布阶段")
        if set(assets) != expected or not all(re.fullmatch(r"[a-f0-9]{64}", v) for v in assets.values()):
            raise ValueError("缺少对应阶段的附件摘要")
        target.parent.mkdir(exist_ok=True)
        for node in (target.parent, target):
            if node.is_symlink() or (hasattr(node, "is_junction") and node.is_junction()):
                raise OSError("回执目录不能是链接")
        previous = []
        if target.exists():
            if target.stat().st_size > 128 * 1024:
                raise ValueError("回执文件超过限制")
            previous = json.loads(target.read_text(encoding="utf-8"))
            if not isinstance(previous, list) or not all(isinstance(o, dict) for o in previous):
                raise ValueError("旧回执格式有误")
        row = {"repo": github.REPO, "version": version, "commit": commit, "stage": stage,
               "assets": assets, "at": datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="milliseconds")}
        # Rechecking an identical release preserves the original delivery time.
        if previous and all(previous[-1].get(k) == row[k] for k in ("version", "commit", "stage", "assets")):
            return
        body = json.dumps([*previous[-63:], row], separators=(",", ":")).encode("ascii")
        if len(body) > 128 * 1024:
            raise ValueError("回执文件超过限制")
        write_asset(target, body)
    except (OSError, ValueError, TypeError, RuntimeError):
        print("未能保存本机交付回执，请单独核对发布记录。", file=sys.stderr)


def verify_delivery(version, folder, *, commit=None, latest=False):
    result = github.verify_public(version, folder, commit=commit, latest=latest)
    if isinstance(result, tuple):
        tag_sha, assets = result
        record_delivery(version, tag_sha, "published" if latest else "verified", assets)


def preflight(version, *, branch="main"):
    tag = f"v{version}"
    for command in ("gh", "curl", "cargo"):
        check(shutil.which(command), f"缺少命令 {command}")
    check(sys.platform == "win32", "正式发布需要 Windows x64 构建环境")
    check(github.api("")["permissions"]["push"], "当前 GitHub CLI 账号没有推送权限")
    existing = github.releases().get(tag)
    if existing and not existing["draft"]:
        check(existing["target_commitish"] == git("rev-parse", "HEAD") and not inspect_changes(branch),
              f"{tag} 已发布，不能覆盖。核对现有版本可运行 --verify。")
        verify_delivery(version, OUT / tag / "downloaded", commit=git("rev-parse", "HEAD"))
        return False
    if existing:
        check(existing["target_commitish"] == git("rev-parse", "HEAD") and not inspect_changes(branch),
              "已有其他提交的同名草稿，已停止")
    latest = github.api("releases/latest")["tag_name"].removeprefix("v")
    check(version_key(version) > version_key(latest), f"当前最新版本为 {latest}，请提高版本号")
    check(not git("ls-remote", "--tags", "origin", f"refs/tags/{tag}"), f"远端标签 {tag} 已存在")
    check(not git("tag", "--list", tag), f"本地标签 {tag} 已存在，请核对")
    run("git", "fetch", "--no-tags", "origin", "main")
    run("git", "merge-base", "--is-ancestor", "origin/main", "HEAD")
    return True


def deliver(version, edits, changed, previous, before, *, candidate=False, branch="main"):
    if branch != "main":
        check(re.fullmatch(rf"release/v{re.escape(version)}(?:-[a-z0-9-]+)?", branch),
              "发行分支名与版号不符")
        check(not edits and not changed and desktop_version() == version,
              "发行分支必须已提交、版号一致且工作区干净")
    if candidate:
        check(sys.platform == "win32", "候选包需要 Windows x64 构建环境")
        check(not git("tag", "--list", f"v{version}"), "同名标签已存在，请提高版本号")
    elif not preflight(version, branch=branch):
        return
    base = None
    if branch != "main":
        base = git("rev-parse", "origin/main")
        run("git", "merge-base", "--is-ancestor", base, previous)
        if not candidate:
            github.check_source(previous, branch=branch, base=base)
    check(git("rev-parse", "HEAD") == previous and inspect_changes(branch) == changed
          and snapshot(before) == before,
          "工作区已变化，请重新核对")
    for name, data in edits.items():
        write_asset(ROOT / name, data)
    names = sorted(changed | edits.keys())
    if names:
        to_stage = sorted(paths("diff", "--no-renames", "--name-only") | new_sources())
        check(set(to_stage) <= set(names), "出现了未预览的修改")
        if to_stage:
            git("--literal-pathspecs", "add", "--", *to_stage)
        check(paths("diff", "--cached", "--no-renames", "--name-only") <= set(names),
              "暂存区出现了未预览的文件")
        git("diff", "--cached", "--check")
        check(not git("diff", "--name-only"), "文件在暂存后发生变化")
        run("git", "commit", "-m", f"Release Trellis v{version}")
    commit = git("rev-parse", "HEAD")
    check(not inspect_changes(branch), "提交后工作区有其他变化")
    for name in paths("diff", "--no-renames", "--diff-filter=ACMRT", "--name-only", "origin/main", "HEAD"):
        screen(name, subprocess.check_output(["git", "show", f"{commit}:{name}"], cwd=ROOT))
    folder = OUT / f"v{version}" / commit
    folder.mkdir(parents=True, exist_ok=True)
    note_file = folder / "notes.md"
    write_asset(note_file, notes(version, (ROOT / "CHANGELOG.md").read_text(encoding="utf-8")).encode())
    try:
        build_windows(version, folder)
        check(not inspect_changes(branch) and git("rev-parse", "HEAD") == commit, "构建期间代码有变动，已停止推送")
    except (ValueError, RuntimeError, OSError, subprocess.SubprocessError, BadZipFile):
        record_delivery(version, commit, "build_failed")
        raise
    marker = folder / "windows.ok"
    if marker.is_file():
        names = [name for name in github.filenames(version) if "-windows-" in name]
        record_delivery(version, commit, "candidate", dict(zip(names, marker.read_text(encoding="ascii").splitlines())))
    if candidate:
        print(f"本地候选包已通过测试  {folder / github.filenames(version)[0]}")
        if has_setup(version):
            print(f"Windows 安装与升级  {folder / setup_name(version)}")
        suffix = f" --release-branch {branch}" if branch != "main" else ""
        print(f"本次未推送。确认后可用 python -X utf8 scripts/release.py {version} --publish{suffix} 发布同一提交。")
        return
    try:
        if branch == "main":
            push_main(commit)
        else:
            github.check_source(commit, branch=branch, base=base)
        github.download_macos(commit, version, folder, branch=branch)
        write_checksums(folder, version, bin_dir=folder / "bin")
        github.publish(version, commit, folder, note_file, branch=branch, base=base)
        verify_delivery(version, folder / "downloaded", commit=commit, latest=True)
    except (ValueError, RuntimeError, OSError, subprocess.SubprocessError, BadZipFile, KeyError):
        record_delivery(version, commit, "publication_unverified")
        raise
    run("git", "fetch", "origin", "tag", f"v{version}")


def main():
    parser = argparse.ArgumentParser(description="Trellis 一键发布。默认只预览，不写入版本或推送。")
    parser.add_argument("version", nargs="?", help="例如 0.11.0 或 v0.11.0")
    parser.add_argument("-m", "--message", action="append", default=[], help="一条更新说明，可重复")
    parser.add_argument("--release-branch", help="指定已推送且版号匹配的 release/v… 分支，不提交或推送 main")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--candidate", action="store_true", help="在本地提交并测试 Windows 候选包，不推送或发布")
    mode.add_argument("--publish", action="store_true", help="测试并公开发布。默认提交并推送 main，发行分支模式只读取已推送的提交")
    mode.add_argument("--verify", action="store_true", help="只下载并核验现有版本")
    mode.add_argument("--interactive", action="store_true", help="交互式输入版本和说明")
    args = parser.parse_args()
    old = desktop_version()
    if args.interactive:
        print(f"当前源码版本为 {old}。中断续传请填相同版本。")
        args.version = input("要发布的版本号（直接回车退出） > ").strip()
        if not args.version:
            return
    if not args.version and not args.verify:
        parser.print_help()
        return
    version = (args.version or old).removeprefix("v")
    version_key(version)
    if args.verify:
        verify_delivery(version, OUT / f"v{version}" / "downloaded")
        return
    if args.interactive and version != old:
        args.message = [input("更新说明 > ").strip()]
    branch = args.release_branch or "main"
    if args.release_branch:
        check(not args.interactive and branch.startswith("release/") and version == old,
              "请在已提交的对应发行分支上指定当前版号")
    changed = inspect_changes(branch)
    head = git("rev-parse", "HEAD")
    before = snapshot(changed | set(FILES))
    edits = prepare(ROOT, old, version, args.message) if version != old else {}
    if not edits and args.message:
        text = (ROOT / "CHANGELOG.md").read_text(encoding="utf-8").split("\n## ", 2)[1]
        check(all(f"- {m.strip()}" in text.splitlines() for m in args.message),
              "相同版本仅可续传。请使用原更新说明或省略 -m。")
    print(f"目标  {github.REPO}  {branch}  v{version}")
    print("相对 origin/main 的提交")
    print(git("log", "--oneline", "origin/main..HEAD") or "无")
    print("本次提交文件")
    for name in sorted(changed | edits.keys()):
        check(not (ROOT / name).is_symlink(), f"禁止提交符号链接 {name}")
        if name in edits or (ROOT / name).exists():
            screen(name, edits[name] if name in edits else (ROOT / name).read_bytes())
        print(" ", name)
    history = edits["CHANGELOG.md"].decode() if edits else (ROOT / "CHANGELOG.md").read_text(encoding="utf-8")
    print(notes(version, history.replace("\r\n", "\n")))
    if args.interactive:
        if input("确认提交、推送并公开发布？输入 Y 继续 > ").strip().lower() != "y":
            return
    elif not args.publish and not args.candidate:
        print("仅预览。追加 --candidate 在本地提交并测试，或 --publish 直接执行完整发布。")
        return
    deliver(version, edits, changed, head, before, candidate=args.candidate, branch=branch)


if __name__ == "__main__":
    try:
        main()
    except (ValueError, RuntimeError, OSError, subprocess.SubprocessError, BadZipFile,
            KeyError, IndexError, EOFError, KeyboardInterrupt) as error:
        sys.exit(f"已停止。{error}  修复后可用相同版本号重跑。")
