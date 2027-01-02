"""Offline release recovery tests. All GitHub reads and writes are simulated."""

from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

if __package__:
    from . import release_github as gh
else:
    import release_github as gh


class ReleaseGitHubTests(unittest.TestCase):
    version = "1.2.3"
    commit = "a" * 40

    def setUp(self):
        self.folder = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.notes = self.folder / "notes.md"
        self.notes.write_text("Release notes\n", encoding="utf-8")
        self.assets = []
        for name in gh.filenames(self.version):
            data = name.encode("ascii")
            (self.folder / name).write_bytes(data)
            self.assets.append(dict(name=name, size=len(data), state="uploaded",
                                    digest="sha256:" + gh.sha(data)))
        self.request = self.enterContext(patch.object(gh, "request"))
        self.api = self.enterContext(patch.object(gh, "api"))
        self.enterContext(patch.object(gh.time, "sleep"))
        self.enterContext(patch.object(gh, "print", create=True))

    def release(self, *, draft=True, count=None):
        return {"v" + self.version: dict(draft=draft, prerelease=False, body="Release notes\r\n",
                                        target_commitish=self.commit, assets=self.assets[:count])}

    def test_verify_public_checks_setup_against_downloaded_zip(self):
        tag = "v" + self.version
        names = gh.filenames(self.version)
        self.assertEqual(len(names), 5)
        self.assertEqual(names[1], gh.setup_name(self.version))
        self.assertEqual(len(gh.filenames("0.12.0")), 4)
        data = {name: name.encode("ascii") for name in names[:-1]}
        data[gh.SUMS] = "".join(f"{gh.sha(buf)}  {name}\n" for name, buf in data.items()).encode()
        for asset in self.assets:
            raw = data[asset["name"]]
            asset.update(size=len(raw), digest="sha256:" + gh.sha(raw),
                         browser_download_url=f"{gh.URL}/releases/download/{tag}/{asset['name']}")
        self.api.side_effect = [dict(self.release(draft=False)[tag], tag_name=tag,
                                     html_url=f"{gh.URL}/releases/tag/{tag}"), {"sha": self.commit}]
        self.request.side_effect = list(data.values())
        target = self.folder / "downloaded"
        with patch.object(gh, "verify_setup", return_value=gh.sha(data[names[1]])) as setup, \
                patch.object(gh, "verify_archive", side_effect=lambda p, *args: gh.sha(p.read_bytes())) as archive:
            gh.verify_public(self.version, target, commit=self.commit)
        setup.assert_called_once_with(target / names[1], target / names[0], self.version)
        self.assertEqual(archive.call_count, 3)

    def test_disconnected_writes_resume_from_remote_state(self):
        # Each response is lost after the server has processed all or part of the request.
        states = [{}, self.release(count=0), self.release(count=2),
                  self.release(), self.release(draft=False)]
        self.request.side_effect = RuntimeError("EOF")
        self.api.return_value = {"sha": self.commit}
        with patch.object(gh, "releases", side_effect=states):
            gh.publish(self.version, self.commit, self.folder, self.notes)
        writes = self.request.call_args_list
        self.assertEqual([c.args[2] for c in writes], ["create", "upload", "upload", "edit"])
        self.assertTrue(all(c.kwargs["retry"] is False for c in writes))
        self.assertIn("--draft", writes[0].args)
        self.assertIn("--draft=false", writes[-1].args)
        for upload, start in ((writes[1], 0), (writes[2], 2)):
            self.assertNotIn("--clobber", upload.args)
            expected = tuple(str(self.folder / a["name"]) for a in self.assets[start:])
            self.assertEqual(upload.args[6:], expected)

    def test_last_publish_attempt_still_checks_the_server(self):
        states = [self.release()] * 7 + [self.release(draft=False)]
        self.request.side_effect = RuntimeError("EOF")
        self.api.return_value = {"sha": self.commit}
        with patch.object(gh, "releases", side_effect=states):
            gh.publish(self.version, self.commit, self.folder, self.notes)
        self.assertEqual(self.request.call_count, 7)

    def test_existing_different_asset_is_never_overwritten(self):
        self.assets[0]["digest"] = "sha256:" + "0" * 64
        with patch.object(gh, "releases", return_value=self.release(count=1)):
            with self.assertRaises(ValueError):
                gh.publish(self.version, self.commit, self.folder, self.notes)
        self.request.assert_not_called()

    def test_moved_main_leaves_verified_draft_unpublished(self):
        self.api.return_value = {"sha": "b" * 40}
        with patch.object(gh, "releases", return_value=self.release()):
            with self.assertRaises(ValueError):
                gh.publish(self.version, self.commit, self.folder, self.notes)
        self.request.assert_not_called()

    def test_release_branch_requires_both_pinned_heads(self):
        branch, base = "release/v1.2.3-native", "b" * 40
        for source, main in [(base, base), (self.commit, self.commit)]:
            with self.subTest(source=source, main=main), patch.object(gh, "releases", return_value=self.release()):
                self.api.side_effect = [{"object": {"sha": source}}, {"sha": main}]
                with self.assertRaises(ValueError):
                    gh.publish(self.version, self.commit, self.folder, self.notes, branch=branch, base=base)
                self.request.assert_not_called()
        self.api.side_effect = [{"object": {"sha": self.commit}}, {"sha": base}]
        with patch.object(gh, "releases", side_effect=[self.release(), self.release(draft=False)]):
            gh.publish(self.version, self.commit, self.folder, self.notes, branch=branch, base=base)
        self.assertEqual(self.request.call_count, 1)
        self.assertEqual(self.request.call_args.args[2], "edit")

    def test_branch_build_matches_commit_branch_and_manual_dispatch(self):
        branch = "release/v1.2.3-native"
        run = dict(id=7, head_sha=self.commit, head_branch=branch, event="workflow_dispatch",
                   html_url="example", status="completed", conclusion="success")
        self.api.return_value = {"workflow_runs": [dict(run, id=1, head_branch="main"),
                                                  dict(run, id=2, event="pull_request"),
                                                  dict(run, id=3, head_sha="b" * 40),
                                                  dict(run, id=4, event="push"), run]}
        self.api.side_effect = [self.api.return_value, {"jobs": [
            dict(name=f"macOS {arch}", status="completed", conclusion="success", html_url="test")
            for arch in ("arm64", "x86_64")
        ]}]
        self.assertEqual(gh.wait_macos(self.commit, branch=branch), 7)
        self.assertIn("branch=release%2Fv1.2.3-native", self.api.call_args_list[0].args[0])
        self.api.assert_called_with("actions/runs/7/jobs")

    def test_macos_rejects_wrong_commit_and_wrong_digest_before_writing(self):
        path = self.folder / f"Trellis-v{self.version}-macos-arm64.zip"
        original = path.read_bytes()
        for sha, calls in (("b" * 40, 1), (self.commit, 2)):
            artifact = dict(name="Trellis-macos-arm64", expired=False, id=10,
                            workflow_run={"id": 7, "head_sha": sha}, digest="sha256:" + "0" * 64)
            self.api.reset_mock()
            self.api.side_effect = [{"artifacts": [artifact]}, b"mismatched bytes"]
            with self.subTest(commit=sha), patch.object(gh, "wait_macos", return_value=7):
                with self.assertRaises(ValueError):
                    gh.download_macos(self.commit, self.version, self.folder)
                self.assertEqual(self.api.call_count, calls)
                self.assertEqual(path.read_bytes(), original)
        self.request.assert_not_called()


if __name__ == "__main__":
    unittest.main()
