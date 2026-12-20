"""Common checks for native executables and legacy public Windows downloads."""
import re
import struct
import tempfile
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
TARGETS = ("x86_64-pc-windows-msvc", "x86_64-pc-windows-gnullvm", "x86_64-pc-windows-gnu")
SUBSYSTEMS = {"Trellis.exe": 2, "hubd.exe": 3, "WebView2Loader.dll": None}  # GUI, console, DLL

# Microsoft.Web.WebView2 1.0.3800.47, https://www.nuget.org/packages/Microsoft.Web.WebView2/1.0.3800.47
# NuGet SHA-256 56c9f26bdd07916a2d1949fb58a5c7e434dfa1173577dca879206050c4e718db
# Pin build/native/x64/WebView2Loader.dll together with the package's LICENSE.txt
# and NOTICE.txt (LF, trailing spaces removed). Review all three on SDK updates.
WEBVIEW2 = {
    "WebView2Loader.dll": "86545b66cdb0603bc26b626fb9ad610cb6e71f28d468f5ea66df23b03dda96d5",
    "Microsoft-WebView2-LICENSE.txt": "2b39e78c5ea2ac66e1351236372b7d676ceca22b432fd9275f10b77f64abc3ef",
    "Microsoft-WebView2-NOTICE.txt": "106423785c5b7eba0a8e61d1837f2132e9c828e20ad530f565d981c1df60dd90",
}


def desktop_version():
    desk = ROOT / "crates/desk"
    version = tomllib.loads((desk / "Cargo.toml").read_text(encoding="utf-8"))["package"]["version"]
    if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?", version):
        raise ValueError("Check the desktop version before packaging")
    return version


def validate_binary(name: str, data: bytes) -> None:
    if name not in SUBSYSTEMS and name != "TrellisSetup.exe":
        raise ValueError(f"Unknown Windows executable: {name}")
    offset = int.from_bytes(data[60:64], "little")
    if (not data.startswith(b"MZ") or offset < 64 or offset + 94 > len(data)
            or data[offset:offset + 6] != b"PE\0\0\x64\x86"):
        raise ValueError(f"Expected an x64 PE file: {name}")
    flags, magic = struct.unpack_from("<HH", data, offset + 22)
    subsystem, = struct.unpack_from("<H", data, offset + 24 + 68)
    expected = 2 if name == "TrellisSetup.exe" else SUBSYSTEMS[name]
    if (magic != 0x20B or not flags & 2 or bool(flags & 0x2000) != (expected is None)
            or (expected is not None and subsystem != expected)):
        raise ValueError(f"Wrong executable type: {name}")


def write_asset(path, data):
    # A file moved out of TemporaryDirectory keeps that directory's owner-only
    # ACL on Windows. Create it beside its final destination to inherit the
    # output directory's permissions and still replace the old file atomically.
    handle = tempfile.NamedTemporaryFile(dir=path.parent, delete=False)
    temporary = Path(handle.name)
    try:
        with handle:
            handle.write(data)
        temporary.replace(path)
    finally:
        temporary.unlink(missing_ok=True)
