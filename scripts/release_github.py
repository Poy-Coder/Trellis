"""GitHub operations for Trellis releases. No force pushes or asset replacements."""
import hashlib
import io
import json
import re
import subprocess
import time
from urllib.parse import quote
from zipfile import ZipFile

if __package__:
    from .package_windows import write_asset
    from .release_verify import PLATFORMS, has_setup, setup_name, verify_archive, verify_setup
else:
    from package_windows import write_asset
    from release_verify import PLATFORMS, has_setup, setup_name, verify_archive, verify_setup

REPO = "Poy-Coder/Trellis"
URL = f"https://github.com/{REPO}"
SUMS = "SHA256SUMS.txt"


def sha(data):
    return hashlib.sha256(data).hexdigest()


def filenames(version):
    names = [f"Trellis-v{version}-{p}.zip" for p in PLATFORMS]
    if has_setup(version):
        names.insert(1, setup_name(version))
    return names + [SUMS]


def check(condition, message):
    if not condition:
        raise ValueError(message)


def request(*args, retry=True, timeout=120):
    # Only read requests can be retried blindly. A disconnected write may
    # already have succeeded, so callers re-read the draft before retrying.
    for attempt in range(4 if retry else 1):
        if attempt:
            time.sleep(2 ** attempt)
        try:
            result = subprocess.run(args, capture_output=True, timeout=timeout)
        except subprocess.TimeoutExpired:
            detail = "连接超时"
            continue
        if not result.returncode:
            return result.stdout
        detail = result.stderr.decode("utf-8", "replace").strip()
        detail = re.sub(r"https?://\S+", "[URL]", detail)[:350]
        if re.search(r"HTTP 40[0134]\b", detail):
            break
    raise RuntimeError(f"{args[0]} 请求失败，{detail}")


def api(path, *, binary=False):
    endpoint = f"repos/{REPO}" + ("/" + path if path else "")
    data = request("gh", "api", "--hostname", "github.com", endpoint)
    return data if binary else json.loads(data)


def releases():
    return {r["tag_name"]: r for r in api("releases?per_page=100")}


def check_source(commit, *, branch="main", base=None):
    if branch != "main":
        check(base and api(f"git/ref/heads/{branch}")["object"]["sha"] == commit,
              "发行分支已变化，停止发布")
    check(api("commits/main")["sha"] == (commit if branch == "main" else base),
          "远端 main 已变化，停止发布")


def wait_macos(commit, timeout=2700, *, branch="main"):
    deadline = time.monotonic() + timeout
    previous = None
    while time.monotonic() < deadline:
        runs = api(f"actions/workflows/macos.yml/runs?branch={quote(branch, safe='')}&head_sha={commit}")
        run = next((r for r in runs["workflow_runs"] if r["head_sha"] == commit
                    and r["head_branch"] == branch and (r["event"] == "workflow_dispatch"
                    or (branch == "main" and r["event"] == "push"))), None)
        status = f'{run["status"]}  {run["html_url"]}' if run else "等待 GitHub 启动 macOS 构建"
        if status != previous:
            print(status, flush=True)
            previous = status
        if run:
            jobs = api(f'actions/runs/{run["id"]}/jobs')["jobs"]
            for job in jobs:
                if job["status"] == "completed":
                    check(job["conclusion"] == "success", f'{job["name"]} 未通过，已停发 {job["html_url"]}')
        if run and run["status"] == "completed":
            check({job["name"] for job in jobs if job["conclusion"] == "success"}
                  >= {"macOS arm64", "macOS x86_64"}, "两种 macOS 架构尚未全部通过")
            check(run["conclusion"] == "success", f'macOS 构建未通过，请查看 {run["html_url"]}')
            return run["id"]
        time.sleep(20)
    raise RuntimeError("等待 macOS 构建超时。构建完成后可重跑同一条命令。")


def download_macos(commit, version, folder, *, branch="main"):
    run_id = wait_macos(commit, branch=branch)
    artifacts = api(f"actions/runs/{run_id}/artifacts")["artifacts"]
    for platform in PLATFORMS:
        if not platform.startswith("macos-"):
            continue
        name = f"Trellis-v{version}-{platform}.zip"
        matches = [a for a in artifacts if a["name"] == f"Trellis-{platform}" and not a["expired"]]
        check(len(matches) == 1, f"{platform} 缺少唯一有效的构建产物")
        artifact = matches[0]
        source = artifact["workflow_run"]
        check(source["id"] == run_id and source["head_sha"] == commit, f"{platform} 提交不匹配")
        raw = api(f'actions/artifacts/{artifact["id"]}/zip', binary=True)
        check("sha256:" + sha(raw) == artifact["digest"], f"{platform} 下载校验失败")
        with ZipFile(io.BytesIO(raw)) as outer:
            check(outer.namelist() == [name], f"{platform} 构建版本或文件名不匹配")
            write_asset(folder / name, outer.read(name))
        print(f"已下载并核对来源  {name}")


def check_assets(release, version, folder):
    missing = filenames(version)
    for asset in release["assets"]:
        name = asset["name"]
        check(name in missing, f"远端存在额外或重复的附件 {name}")
        data = (folder / name).read_bytes()
        check(asset["state"] == "uploaded" and asset["size"] == len(data)
              and asset["digest"] == "sha256:" + sha(data), f"远端 {name} 与本地不一致，已停止，未覆盖")
        missing.remove(name)
    return missing


def verify_public(version, folder, *, commit=None, latest=False):
    tag = "v" + version
    result = api(f"releases/tags/{tag}")
    check(result["tag_name"] == tag and not result["draft"] and not result["prerelease"],
          f"{tag} 不是已公开的正式版")
    tag_sha = api(f"commits/{tag}")["sha"]
    if commit:
        check(tag_sha == commit, "标签未指向预期提交")
    if latest:
        check(api("releases/latest")["tag_name"] == tag, "该版本尚未成为最新正式版")
    folder.mkdir(parents=True, exist_ok=True)
    expected = []
    for name in filenames(version):
        url = f"{URL}/releases/download/{tag}/{name}"
        asset = next((a for a in result["assets"] if a["name"] == name), None)
        check(asset and asset["browser_download_url"] == url, f"缺少公开附件 {name}")
        raw = request("curl", "--proto", "=https", "--proto-redir", "=https", "-fsSL", url)
        check(asset["digest"] == "sha256:" + sha(raw), f"公开下载摘要错误 {name}")
        write_asset(folder / name, raw)
        if name == SUMS:
            check(raw.decode("ascii").splitlines() == expected, "发布校验清单与下载包不一致")
        elif name == setup_name(version):
            digest = verify_setup(folder / name, folder / filenames(version)[0], version)
            expected.append(f"{digest}  {name}")
        else:
            platform = name.removeprefix(f"Trellis-{tag}-").removesuffix(".zip")
            digest = verify_archive(folder / name, version, platform)
            expected.append(f"{digest}  {name}")
        print("已验证", name, flush=True)
    check_assets(result, version, folder)
    print(f'公开下载验证通过  {result["html_url"]}  {tag_sha[:10]}')
    return tag_sha, {name: digest for digest, name in (line.split("  ", 1) for line in expected)}


def publish(version, commit, folder, notes, *, branch="main", base=None):
    tag = "v" + version
    args = [tag, "--repo", REPO]
    last_error = ""
    for attempt in range(8):
        if attempt:
            time.sleep(min(2 ** attempt, 10))
        release = releases().get(tag)
        if release:
            check(release["target_commitish"] == commit and not release["prerelease"],
                  f"已有 {tag} 的目标提交或发布类型不同")
            check((release["body"] or "").replace("\r\n", "\n").strip()
                  == notes.read_text(encoding="utf-8").strip(), "远端说明与本地不同，已停止")
            missing = check_assets(release, version, folder)
            if not release["draft"]:
                check(not missing, f"已发布版本缺少附件 {missing}")
                return
        if attempt == 7:
            break
        try:
            if not release:
                print("创建发行草稿", tag, flush=True)
                request("gh", "release", "create", *args, "--target", commit, "--draft",
                        "--title", f"Trellis {tag}", "--notes-file", str(notes), retry=False)
            elif missing:
                print("上传缺失附件", *missing, flush=True)
                request("gh", "release", "upload", *args, *(str(folder / n) for n in missing),
                        retry=False, timeout=600)
            else:
                check_source(commit, branch=branch, base=base)
                print("附件校验通过，正在发布", tag, flush=True)
                request("gh", "release", "edit", *args, "--draft=false", "--latest", retry=False)
        except RuntimeError as exc:
            last_error = str(exc)
            print(f"{exc}。正在重新核对远端状态。", flush=True)
    raise RuntimeError(f"尚未确认发布成功，可重跑同一条命令。{last_error}")
