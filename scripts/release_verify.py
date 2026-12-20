"""Verify the Trellis archives and Windows installer without executing downloads."""

import hashlib
import io
import plistlib
import re
import stat
import struct
import zipfile
from pathlib import Path

if __package__:
    from . import package_windows as windows
else:
    import package_windows as windows


ROOT = Path(__file__).resolve().parents[1]
MACS = {
    "macos-arm64": (0x0100000C, "aarch64-apple-darwin"),
    "macos-x86_64": (0x01000007, "x86_64-apple-darwin"),
}
PLATFORMS = ("windows-x64", *MACS)
NATIVE_FILES = ("Trellis.exe", "hubd.exe", "LICENSE", "THIRD_PARTY_LICENSES.txt", "START-HERE.txt")
RECEIPT = ".trellis-native.sha256"
NATIVE_FOOTER = b"TRELLIS-NATIVE-02"


def native(version):
    return tuple(map(int, version.split("-")[0].split("."))) >= (0, 18, 0)


WINDOWS_FILES = {
    *windows.SUBSYSTEMS, *windows.WEBVIEW2,
    "LICENSE", "THIRD_PARTY_LICENSES.txt", "START-HERE.txt",
}
MAC_FILES = {
    "MacOS/Trellis", "MacOS/hubd", "Resources/Trellis.icns", "Info.plist",
    "Resources/LICENSE", "Resources/THIRD_PARTY_LICENSES.txt", "_CodeSignature/CodeResources",
}
# The Windows TLS library also contains a diagnostic mentioning PEM delimiters.
# A real PEM header has a line break before the encoded key.
PRIVATE = re.compile(
    rb"gh[pousr]_[a-zA-Z0-9_]{30,}|github_pat_[a-zA-Z0-9_]{35,}|(?<![a-zA-Z0-9_])sk-[a-zA-Z0-9_-]{32,}"
    rb"|-----BEGIN (?:RSA |EC |OPENSSH |ENCRYPTED )?PRIVATE KEY-----\s"
)


def _local_paths():
    paths = set()
    for folder in (ROOT, Path.home()):
        if folder == folder.parent or folder.as_posix() == "/Users/runner":
            continue
        for value in (str(folder), folder.as_posix(), str(folder).replace("\\", "\\\\")):
            for encoding in ("utf-8", "utf-16le"):
                paths.add(value.encode(encoding).lower())
    return paths


def _members(archive, prefix, names):
    expected = {prefix + name for name in names}
    seen = set()
    for entry in archive.infolist():
        name = entry.filename
        kind = stat.S_IFMT(entry.external_attr >> 16)
        # Check the raw name too. ZipInfo can truncate at NUL or convert backslashes.
        if name != entry.orig_filename or name in seen or entry.comment:
            raise ValueError("Invalid or duplicate ZIP member")
        seen.add(name)
        if entry.is_dir():
            if (kind not in (0, stat.S_IFDIR) or entry.file_size
                    or not any(path.startswith(name) for path in expected)):
                raise ValueError("Unexpected directory in package")
            continue
        if name not in expected or kind not in (0, stat.S_IFREG) or not entry.file_size:
            raise ValueError("Unexpected, empty or linked file in package")
        yield entry
    if not expected.issubset(seen):
        raise ValueError(f"Missing package files: {sorted(expected - seen)}")


def _windows_file(name, data, version, bin_dir):
    if name in windows.SUBSYSTEMS:
        windows.validate_binary(name, data)
        if native(version):
            lower = data.lower()
            if b"winsqlite3.dll" not in lower or any(item in lower for item in
                    (b"webview2loader.dll", b"mscoree.dll", b"sqlite3_set_clientdata")):
                raise ValueError(f"Unexpected native dependencies in {name}")
        if bin_dir is not None:
            original = bin_dir / name
            if original.is_symlink() or original.read_bytes() != data:
                raise ValueError(f"{name} differs from the local Windows build")
    if name in windows.WEBVIEW2 and hashlib.sha256(data).hexdigest() != windows.WEBVIEW2[name]:
        raise ValueError(f"WebView2 SDK mismatch for {name}")
    if name == "START-HERE.txt":
        if data.splitlines()[0].split()[:2] != [b"Trellis", version.encode()] or b"@VERSION@" in data:
            raise ValueError("Windows package version mismatch")


def _mac_file(entry, data, version, platform):
    if "/MacOS/" in entry.filename:
        # Thin little-endian Mach-O, CPU type and MH_EXECUTE.
        if (len(data) < 32 or not (entry.external_attr >> 16 & 0o111)
                or struct.unpack_from("<II4xI", data) != (0xFEEDFACF, MACS[platform][0], 2)):
            raise ValueError(f"Wrong architecture or executable type for {platform}")
    elif entry.filename.endswith("/Info.plist"):
        meta = plistlib.loads(data)
        fields = {
            "CFBundleShortVersionString": version, "CFBundleVersion": version,
            "CFBundleExecutable": "Trellis", "CFBundleIdentifier": "io.github.poy-coder.trellis",
            "LSMinimumSystemVersion": "14.0",
        }
        if not isinstance(meta, dict) or any(meta.get(k) != v for k, v in fields.items()):
            raise ValueError("Mac app metadata or version mismatch")


def verify_archive(path: Path, version: str, platform: str, *, bin_dir: Path | None = None) -> str:
    """Return the lowercase SHA-256 of the exact bytes checked. Version excludes 'v'."""
    if platform not in PLATFORMS or not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?", version):
        raise ValueError("Invalid Trellis version or platform")
    if path.is_symlink() or not path.is_file():
        raise ValueError(f"Missing or linked archive for {platform}")
    win = platform == "windows-x64"
    prefix = f"Trellis-v{version}-{platform}/" if win else "Trellis.app/Contents/"
    targets = windows.TARGETS if win else (MACS[platform][1],)
    paths = _local_paths()
    raw = path.read_bytes()
    with zipfile.ZipFile(io.BytesIO(raw)) as archive:
        if archive.comment or sum(i.file_size for i in archive.infolist()) > 256 * 1024 * 1024:
            raise ValueError("Unexpected ZIP comment or oversized package")
        names = WINDOWS_FILES if win else MAC_FILES
        if win and native(version):
            names = (*NATIVE_FILES, RECEIPT)
            if archive.namelist() != [prefix + name for name in names]:
                raise ValueError("Unexpected portable archive layout")
        hashes = {}
        for entry in _members(archive, prefix, names):
            name = entry.filename.rsplit("/", 1)[-1]
            data = archive.read(entry)  # Also verifies this file's CRC.
            lower = data.lower()
            if (data.startswith(b"SQLite format 3") or PRIVATE.search(data)
                    or any(p in lower for p in paths)):
                raise ValueError(f"Potential private data in {platform}/{name}")
            if name == "LICENSE" and data != (ROOT / "LICENSE").read_bytes().replace(b"\r\n", b"\n"):
                raise ValueError("Project license mismatch")
            if name == "THIRD_PARTY_LICENSES.txt":
                header = data.split(b"\n", 2)[:2]
                if not any(f"Target: {t}".encode() in header for t in targets):
                    raise ValueError(f"Third-party notices do not match {platform}")
            if win:
                _windows_file(name, data, version, bin_dir)
                if name == RECEIPT:
                    expected = "".join(f"{hashes[file]}  {file}\n" for file in NATIVE_FILES)
                    if data != expected.encode("ascii"):
                        raise ValueError("Windows file receipt mismatch")
                else:
                    hashes[name] = hashlib.sha256(data).hexdigest()
            else:
                _mac_file(entry, data, version, platform)
    return hashlib.sha256(raw).hexdigest()


def has_setup(version: str) -> bool:
    # Published portable-only releases must remain verifiable.
    return tuple(map(int, version.split("-")[0].split("."))) > (0, 12, 0)


def setup_name(version: str) -> str:
    return f"Trellis-v{version}-windows-x64-setup.exe"


def verify_setup(path: Path, archive: Path, version: str) -> str:
    """Inspect the PE without executing it. Its resource must be the verified ZIP."""
    if path.is_symlink() or not path.is_file() or path.name != setup_name(version):
        raise ValueError("Missing or unexpected installer")
    if path.stat().st_size > 270 * 1024 * 1024 or archive.is_symlink() or not archive.is_file():
        raise ValueError("Invalid Windows installer or source archive")
    raw, payload = path.read_bytes(), archive.read_bytes()
    windows.validate_binary("TrellisSetup.exe", raw)
    if archive.name != f"Trellis-v{version}-windows-x64.zip" or not payload.startswith(b"PK\x03\x04"):
        raise ValueError("Not the matching portable archive")
    if native(version):
        footer = struct.pack("<Q", len(payload)) + hashlib.sha256(payload).digest() + NATIVE_FOOTER
        offset = len(raw) - len(payload) - len(footer)
        if (offset <= 0 or not raw.endswith(footer) or raw[offset:offset + len(payload)] != payload
                or raw.count(payload) != 1 or b"mscoree.dll" in raw[:offset].lower()):
            raise ValueError("Native installer payload or digest mismatch")
    elif (raw.count(struct.pack("<I", len(payload)) + payload) != 1
            or b"Trellis.Windows.zip" not in raw or hashlib.sha256(payload).hexdigest().encode("utf-16le") not in raw):
        raise ValueError("Legacy installer resource or checksum mismatch")
    lower = raw.lower()
    if PRIVATE.search(raw) or any(p in lower for p in _local_paths()):
        raise ValueError("Potential private data in Windows installer")
    return hashlib.sha256(raw).hexdigest()


def write_checksums(folder: Path, version: str, *, bin_dir: Path | None = None) -> Path:
    """Verify every package before replacing the release's checksum list."""
    lines = []
    for platform in PLATFORMS:
        path = folder / f"Trellis-v{version}-{platform}.zip"
        digest = verify_archive(path, version, platform, bin_dir=bin_dir)
        lines.append(f"{digest}  {path.name}\n")
        if platform == "windows-x64" and has_setup(version):
            installer = folder / setup_name(version)
            digest = verify_setup(installer, path, version)
            lines.append(f"{digest}  {installer.name}\n")
    dest = folder / "SHA256SUMS.txt"
    windows.write_asset(dest, "".join(lines).encode("ascii"))
    return dest
