"""Exercise the release plan and Git push against two disposable local repos."""
import json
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
            self.assertEqual(json.loads(plan[name])["version"], self.new)
        for name in release.FILES[4:6]:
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

    def test_setup_source_files_included_with_release(self):
        sources = {"scripts/windows/setup/Window.cs", "scripts/windows/setup/app.manifest"}
        with patch.object(release, "paths", return_value=sources):
            self.assertEqual(release.new_sources(), sources)
        with patch.object(release, "paths", return_value=sources | {"scripts/windows/setup/extra.txt"}):
            with self.assertRaises(ValueError):
                release.new_sources()

    def test_private_files_are_rejected(self):
        for name in ("data/history-review.json", "crates/.env", "scripts/demo.db", "docs/old.zip"):
            with self.assertRaises(ValueError):
                release.screen(name, b"example")
        with self.assertRaises(ValueError):
            release.screen("README.md", str(Path.home()).encode())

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
