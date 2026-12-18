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

    def test_windows_intro_requires_exact_version(self):
        with self.assertRaises(ValueError):
            verify._windows_file("START-HERE.txt", b"Trellis 1.2.30", self.version, None)

    def test_long_task_link_is_not_an_api_key(self):
        suffix = b"sample-" * 6
        self.assertIsNone(verify.PRIVATE.search(b"https://example.org/task-" + suffix))
        for prefix in (b"", b"key=", b'{"key":"', b"Bearer "):
            self.assertIsNotNone(verify.PRIVATE.search(prefix + b"sk-" + suffix))

    def test_last_failure_preserves_previous_checksums(self):
        dest = self.folder / "SHA256SUMS.txt"
        dest.write_bytes(b"previous")
        with patch.object(verify, "verify_archive", side_effect=["a", "b", ValueError()]):
            with self.assertRaises(ValueError):
                verify.write_checksums(self.folder, self.version)
        self.assertEqual(dest.read_bytes(), b"previous")
        with patch.object(verify, "verify_archive", side_effect=["a", "b", "c"]):
            self.assertEqual(verify.write_checksums(self.folder, self.version), dest)
        self.assertEqual(dest.read_bytes(), (
            b"a  Trellis-v1.2.3-windows-x64.zip\n"
            b"b  Trellis-v1.2.3-macos-arm64.zip\n"
            b"c  Trellis-v1.2.3-macos-x86_64.zip\n"
        ))


if __name__ == "__main__":
    unittest.main()
