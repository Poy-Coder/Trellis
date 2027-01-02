"""Exercise the release plan and Git push against two disposable local repos."""
import json
import os
from pathlib import Path
import shutil
import tempfile
import tomllib
import unittest
from unittest.mock import patch

if __package__:
    from . import release
else:
    import release


class ReleasePlanTests(unittest.TestCase):
    def setUp(self):
        base = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.checkout = base / "checkout"
        self.remote = base / "remote.git"
        self.old = release.desktop_version()
        major = release.version_key(self.old)[0]
        self.new = f"{major + 1}.0.0"
        for name in (*release.FILES, ".gitignore"):
            dest = self.checkout / name
            dest.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(release.ROOT / name, dest)
        self.enterContext(patch.object(release, "ROOT", self.checkout))
        self.enterContext(patch.object(release, "OUT", self.checkout / "target"))

    def test_build_cache_is_optional_and_scoped_to_children(self):
        original = dict(os.environ)
        self.assertEqual(release.windows_build_env(), (original, None))
        setting = self.checkout / ".tools/build-cache.txt"
        setting.parent.mkdir()
        for path in ("", "relative", str(self.checkout), str(setting.parent)):
            setting.write_text(path, encoding="utf-8")
            with self.assertRaises(ValueError):
                release.windows_build_env()
        cache = self.checkout.parent.resolve() / "本机 cache"
        cache.mkdir()
        setting.write_text(f"{cache}\n", encoding="utf-8-sig")
        env, root = release.windows_build_env()
        self.assertEqual(root, cache)
        for key, folder in {"TEMP": "Temp", "TMP": "Temp", "TMPDIR": "Temp", "CARGO_HOME": "cargo"}.items():
            self.assertEqual(Path(env[key]), cache / folder)
            self.assertTrue(Path(env[key]).is_dir())
        self.assertEqual(dict(os.environ), original)

    def test_plan_leaves_sources_untouched_and_updates_only_desktop(self):
        old = {n: (self.checkout / n).read_bytes() for n in release.FILES}
        plan = release.prepare(self.checkout, self.old, self.new, ["调整看板", "修复筛选"])
        self.assertTrue(all((self.checkout / n).read_bytes() == data for n, data in old.items()))
        def packages(raw):
            return tomllib.loads(raw.decode())["package"]
        before = packages(old["Cargo.lock"])
        for p in before:
            if p["name"] == "trellis":
                p["version"] = self.new
        self.assertEqual(packages(plan["Cargo.lock"]), before)
        for name in release.FILES[2:4]:
            for asset in release.github.filenames(self.new):
                self.assertIn(f"/download/v{self.new}/{asset}", plan[name].decode())
        self.assertIn("修复筛选", release.notes(self.new, plan["CHANGELOG.md"].decode()))
        for v in ("1.0", "1.0.0-rc1", "../1.0.0", "01.2.3", self.old):
            with self.assertRaises(ValueError):
                release.prepare(self.checkout, self.old, v, ["说明"])

    def test_upgrade_recommended_once_across_releases(self):
        for old, new in ((self.old, self.new), (self.new, "99.0.1")):
            changes = release.prepare(self.checkout, old, new, ["安装包"])
            for name, data in changes.items():
                (self.checkout / name).write_bytes(data)
            for text in (changes["README.md"].decode(), changes["README.en.md"].decode(),
                         release.notes(new, changes["CHANGELOG.md"].decode())):
                first, second = release.github.filenames(new)[:2]
                self.assertEqual(text.count(f"/download/v{new}/{second}"), 1)
                self.assertLess(text.index(second), text.index(first))

    def test_downloads_accept_a_source_only_page_and_require_explicit_boundaries(self):
        start = "<!-- trellis:downloads:start -->"
        end = "<!-- trellis:downloads:end -->"
        page = f"intro\n{start}\n{end}\nmanual\n"
        rendered = release.downloads(page, "README.md", self.old, self.new)
        self.assertTrue(rendered.startswith(f"intro\n{start}\n"))
        self.assertTrue(rendered.endswith(f"{end}\nmanual\n"))
        for filename in release.github.filenames(self.new):
            self.assertEqual(rendered.count(f"/download/v{self.new}/{filename}"), 1)
        for broken in ("", page + end, page.replace(start, ""), end + start,
                       page.replace(end, "handwritten\n" + end), rendered):
            with self.assertRaises(ValueError):
                release.downloads(broken, "README.md", self.old, self.new)

    def test_setup_source_files_included_with_release(self):
        sources = {"xtask/src/bin/trellis-setup.rs", "xtask/src/install/backup.rs", "xtask/Info.plist.in"}
        with patch.object(release, "paths", return_value=sources):
            self.assertEqual(release.new_sources(), sources)
        with patch.object(release, "paths", return_value=sources | {"xtask/extra.txt"}):
            with self.assertRaises(ValueError):
                release.new_sources()

    def test_macos_requires_both_jobs_and_stops_on_first_failure(self):
        run = dict(id=42, head_sha="commit", head_branch="main", event="push",
                   status="completed", conclusion="success", html_url="test")
        jobs = [dict(name=f"macOS {arch}", status="completed", conclusion="success", html_url="test")
                for arch in ("arm64", "x86_64")]

        def wait():
            with patch.object(release.github, "api", side_effect=[{"workflow_runs": [run]}, {"jobs": jobs}]):
                return release.github.wait_macos("commit")

        self.assertEqual(wait(), 42)
        jobs.pop()
        with self.assertRaises(ValueError):
            wait()
        run["status"] = "in_progress"
        jobs[0]["conclusion"] = "failure"
        with self.assertRaisesRegex(ValueError, "arm64"):
            wait()

    def test_private_files_are_rejected(self):
        for name in ("data/history-review.json", "crates/.env", "scripts/demo.db", "docs/old.zip"):
            with self.assertRaises(ValueError):
                release.screen(name, b"example")
        with self.assertRaises(ValueError):
            release.screen("README.md", str(Path.home()).encode())

    def test_agent_brief_uses_the_same_filters_as_readme(self):
        release.screen("AGENTS.md", b"Project overview")
        for name, body in [("AGENTS.md", str(Path.home()).encode()), ("AGENTS.local.md", b"private")]:
            with self.assertRaises(ValueError):
                release.screen(name, body)

    def test_local_receipts_separate_candidates_publication_and_lookup(self):
        commit = "d" * 40
        path = self.checkout / "data" / "release-evidence.json"
        assets = {k: "b" * 64 for k in release.github.filenames(self.new)[:-1]}
        windows = {k: v for k, v in assets.items() if "-windows-" in k}
        release.record_delivery(self.new, commit, "candidate", windows)
        first = path.read_bytes()
        release.record_delivery(self.new, commit, "candidate", windows)
        self.assertEqual(path.read_bytes(), first)
        with patch.object(release.github, "verify_public", return_value=(commit, assets)):
            release.verify_delivery(self.new, self.checkout, commit=commit, latest=True)
            release.verify_delivery(self.new, self.checkout)
        items = json.loads(path.read_bytes())
        self.assertEqual([item["stage"] for item in items], ["candidate", "published", "verified"])
        self.assertEqual(items[-1]["assets"], assets)
        self.assertNotIn(str(self.checkout), path.read_text())
        with patch.object(release.github, "verify_public", side_effect=ValueError("private-marker")):
            with self.assertRaises(ValueError):
                release.verify_delivery(self.new, self.checkout)
        self.assertNotIn("private-marker", path.read_text())

    def test_release_branch_must_be_clean_and_match_the_desktop_version(self):
        for branch, edits, changed in [
                ("other", {}, set()), ("release/v9.9.9", {}, set()),
                ("release/v" + self.old, {"README.md": b"edit"}, set()),
                ("release/v" + self.old, {}, {"some-file"})]:
            with self.subTest(branch=branch), patch.object(release, "preflight") as preflight:
                with self.assertRaises(ValueError):
                    release.deliver(self.old, edits, changed, "a" * 40, {}, branch=branch)
                preflight.assert_not_called()

    @unittest.skipUnless(os.name == "nt", "Windows release staging")
    def test_windows_promotes_only_after_both_smoke_tests(self):
        self.checkout.mkdir(exist_ok=True)
        calls = []
        def simulate(*args, **kwargs):
            calls.append(args)
            if "dist" in args:
                folder = Path(args[-1])
                (folder / "bin").mkdir()
                for file in ("Trellis.exe", "hubd.exe"):
                    (folder / "bin" / file).write_bytes(file.encode())
                for file in release.github.filenames(self.new)[:2]:
                    (folder / file).write_bytes(file.encode())
            if "scripts/smoke_setup.py" in args:
                raise ValueError("simulated installer failure")
        with patch.object(release, "run", side_effect=simulate):
            with self.assertRaisesRegex(ValueError, "simulated installer failure"):
                release.build_windows(self.new, self.checkout)
        self.assertTrue(any("scripts/smoke_mcp.py" in call for call in calls))
        self.assertFalse((self.checkout / "windows.ok").exists())
        self.assertFalse((self.checkout / "bin").exists())
        self.assertFalse(list(self.checkout.glob("stage-*")))

    def test_local_release_and_retry_only_push_once(self):
        git = release.git
        git("init", "-q", "--initial-branch=main")
        git("config", "user.name", "Demo")
        git("config", "user.email", "demo@example.org")
        git("config", "commit.gpgsign", "false")
        git("add", "--", *release.FILES, ".gitignore")
        git("commit", "-qm", "Fixture")
        git("init", "-q", "--bare", "--initial-branch=main", str(self.remote))
        git("remote", "add", "origin", str(self.remote))
        git("push", "-q", "-u", "origin", "main")
        # Only spoof the origin identity check. All actual Git I/O stays local.
        def local_git(*args):
            if args[:2] == ("remote", "get-url"):
                return release.github.URL
            return git(*args)
        self.enterContext(patch.object(release, "git", side_effect=local_git))
        self.enterContext(patch.object(release, "preflight", return_value=True))
        build = self.enterContext(patch.object(release, "build_windows"))
        download = self.enterContext(patch.object(release.github, "download_macos"))
        publish = self.enterContext(patch.object(release.github, "publish"))
        self.enterContext(patch.object(release.github, "verify_public"))
        self.enterContext(patch.object(release, "write_checksums"))
        execute = release.run
        def local_run(*args):
            if args[:4] != ("git", "fetch", "origin", "tag"):
                execute(*args)
        run = self.enterContext(patch.object(release, "run", side_effect=local_run))
        script = self.checkout / "crates/desk/src/feature.rs"
        script.parent.mkdir(parents=True)
        script.write_text("// demo\n", encoding="utf-8")
        edited = release.prepare(self.checkout, self.old, self.new, ["新功能"])
        changed = release.inspect_changes()
        self.assertEqual(changed, {"crates/desk/src/feature.rs"})
        initial = git("rev-parse", "HEAD")
        state = release.snapshot(changed | set(release.FILES))
        build.side_effect = RuntimeError("failed test")
        with self.assertRaisesRegex(RuntimeError, "failed test"):
            release.deliver(self.new, edited, changed, initial, state)
        self.assertEqual(git("rev-parse", "origin/main"), initial)
        failure = json.loads((self.checkout / "data" / "release-evidence.json").read_bytes())[-1]
        self.assertEqual(failure["stage"], "build_failed")
        self.assertNotIn("failed test", str(failure))
        publish.assert_not_called()
        build.side_effect = None
        current = git("rev-parse", "HEAD")
        self.assertNotEqual(current, initial)
        with patch.object(release.sys, "platform", "win32"), patch.object(release, "preflight") as preflight:
            release.deliver(self.new, {}, set(), current, release.snapshot(release.FILES), candidate=True)
            preflight.assert_not_called()
        self.assertEqual(git("rev-parse", "origin/main"), initial)
        self.assertEqual(build.call_args.args[1], release.OUT / f"v{self.new}" / current)
        download.assert_not_called()
        publish.assert_not_called()
        for _ in range(2):
            release.deliver(self.new, {}, set(), current, release.snapshot(release.FILES))
        self.assertEqual(git("rev-parse", "origin/main"), current)
        self.assertEqual(sum(c.args[:2] == ("git", "push") for c in run.call_args_list), 1)
        self.assertEqual(git("show", "origin/main:crates/desk/src/feature.rs"), "// demo")
        self.assertEqual(download.call_args.args[0], current)
        self.assertEqual(publish.call_args.args[:2], (self.new, current))


if __name__ == "__main__":
    unittest.main()
