"""Exercise the release checks with in-memory fixtures and temporary archives."""

import hashlib
import plistlib
import struct
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest.mock import patch

if __package__:
    from . import release_verify as verify
else:
    import release_verify as verify


class ReleaseVerifyTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.folder = Path(temp.name)
        self.version = "1.2.3"
        self.archive = self.folder / "download.zip"

    def mac(self, **changes):
        executable = struct.pack("<IIII16x", 0xFEEDFACF, 0x0100000C, 0, 2)
        files = {
            "MacOS/Trellis": executable, "MacOS/hubd": executable,
            "Resources/LICENSE": (verify.ROOT / "LICENSE").read_bytes().replace(b"\r\n", b"\n"),
            "Resources/THIRD_PARTY_LICENSES.txt": b"Trellis\nTarget: aarch64-apple-darwin\n",
            "Resources/Trellis.icns": b"icon", "_CodeSignature/CodeResources": b"signature",
            "Info.plist": plistlib.dumps(dict(
                CFBundleVersion=self.version, CFBundleShortVersionString=self.version,
                LSMinimumSystemVersion="14.0", CFBundleExecutable="Trellis",
                CFBundleIdentifier="io.github.poy-coder.trellis")),
        }
        files.update(changes)
        with zipfile.ZipFile(self.archive, "w") as archive:
            for name, body in files.items():
                if body is not None:
                    entry = zipfile.ZipInfo("Trellis.app/Contents/" + name)
                    entry.external_attr = 0o100755 << 16
                    archive.writestr(entry, body)

    def test_architecture_and_version(self):
        self.mac()
        digest = hashlib.sha256(self.archive.read_bytes()).hexdigest()
        self.assertEqual(verify.verify_archive(self.archive, self.version, "macos-arm64"), digest)
        for version, platform in (("1.2.4", "macos-arm64"), (self.version, "macos-x86_64")):
            with self.assertRaises(ValueError):
                verify.verify_archive(self.archive, version, platform)

    def test_reject_missing_unexpected_or_private_contents(self):
        for name, data in (("MacOS/hubd", None), ("../outside", b"unexpected"),
                           ("Resources/Trellis.icns", b"SQLite format 3\0"),
                           ("Resources/Trellis.icns", str(verify.ROOT).encode("utf-16le"))):
            with self.subTest(name=name), self.assertRaises(ValueError):
                self.mac(**{name: data})
                verify.verify_archive(self.archive, self.version, "macos-arm64")

    def test_mac_binary_rejects_embedded_github_credentials(self):
        header = struct.pack("<IIII16x", 0xFEEDFACF, 0x0100000C, 0, 2)
        for prefix in (b"ghp_", b"gho_", b"ghu_", b"ghs_", b"ghr_", b"github_pat_"):
            with self.subTest(prefix=prefix), self.assertRaisesRegex(ValueError, "Potential private data"):
                self.mac(**{"MacOS/hubd": header + prefix + b"x" * 40})
                verify.verify_archive(self.archive, self.version, "macos-arm64")

    def test_windows_intro_requires_exact_version(self):
        with self.assertRaises(ValueError):
            verify._windows_file("START-HERE.txt", b"Trellis 1.2.30", self.version, None)

    def test_long_task_link_is_not_an_api_key(self):
        suffix = b"sample-" * 6
        self.assertIsNone(verify.PRIVATE.search(b"https://example.org/task-" + suffix))
        for prefix in (b"", b"key=", b'{"key":"', b"Bearer "):
            self.assertIsNotNone(verify.PRIVATE.search(prefix + b"sk-" + suffix))

    def test_setup_must_match_the_exact_portable_archive_and_digest(self):
        payload = b"PK\x03\x04windows-fixture"
        archive = self.folder / f"Trellis-v{self.version}-windows-x64.zip"
        archive.write_bytes(payload)
        setup = self.folder / verify.setup_name(self.version)
        resource = payload + struct.pack("<Q", len(payload))
        digest = hashlib.sha256(payload).digest() + verify.NATIVE_FOOTER
        head = b"MZ-stub"
        check = lambda: verify.verify_setup(setup, archive, self.version)
        with self.assertRaises(ValueError):
            check()
        with patch.object(verify.windows, "validate_binary"):
            for bad in (head + resource, head + digest, head + digest + resource * 2,
                        head + digest + resource[:-1] + b"z", head + digest + payload):
                setup.write_bytes(bad)
                with self.assertRaises(ValueError):
                    check()
            for bad in (head + resource + digest[:-1], head + resource + digest + b"x",
                        head + resource * 2 + digest, head + resource + bytes(len(digest))):
                setup.write_bytes(bad)
                with self.assertRaises(ValueError):
                    check()
            setup.write_bytes(head + resource + digest)
            self.assertEqual(check(), hashlib.sha256(setup.read_bytes()).hexdigest())

    def test_previous_releases_are_verifiable_without_installer(self):
        with patch.object(verify, "verify_archive", return_value="a"):
            dest = verify.write_checksums(self.folder, "0.12.0")
        self.assertEqual(len(dest.read_text().splitlines()), 3)
        self.assertNotIn(".exe", dest.read_text())

    def test_last_failure_preserves_previous_checksums(self):
        dest = self.folder / "SHA256SUMS.txt"
        dest.write_bytes(b"previous")
        with patch.object(verify, "verify_archive", return_value="a"), self.assertRaises(ValueError):
            verify.write_checksums(self.folder, self.version)
        self.assertEqual(dest.read_bytes(), b"previous")
        self.enterContext(patch.object(verify, "verify_setup", return_value="d"))
        with patch.object(verify, "verify_archive", side_effect=["a", "b", ValueError()]):
            with self.assertRaises(ValueError):
                verify.write_checksums(self.folder, self.version)
        self.assertEqual(dest.read_bytes(), b"previous")
        with patch.object(verify, "verify_archive", side_effect=["a", "b", "c"]):
            self.assertEqual(verify.write_checksums(self.folder, self.version), dest)
        self.assertEqual(dest.read_bytes(), (
            b"a  Trellis-v1.2.3-windows-x64.zip\n"
            b"d  Trellis-v1.2.3-windows-x64-setup.exe\n"
            b"b  Trellis-v1.2.3-macos-arm64.zip\n"
            b"c  Trellis-v1.2.3-macos-x86_64.zip\n"
        ))


if __name__ == "__main__":
    unittest.main()
