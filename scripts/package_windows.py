"""Package an existing build-desk.ps1 output as a Windows x64 ZIP and .zip.sha256.

Leave SHA256SUMS.txt to the release step that verifies all three archives.
"""

import argparse
import hashlib
import json
import re
import struct
import subprocess
import sys
import tempfile
import tomllib
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
RESOURCES = ROOT / "scripts/windows"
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


def native_target():
    version = subprocess.check_output(["rustc", "-vV"], cwd=ROOT, encoding="utf-8")
    return next(line.removeprefix("host: ") for line in version.splitlines() if line.startswith("host: "))


def desktop_version():
    desk = ROOT / "crates/desk"
    version = tomllib.loads((desk / "Cargo.toml").read_text(encoding="utf-8"))["package"]["version"]
    if (not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?", version)
            or version != json.loads((desk / "web/package.json").read_bytes())["version"]):
        raise ValueError("Check desktop and web package versions before packaging")
    return version


def load_binary(path):
    if path.is_symlink() or not path.is_file():
        raise ValueError(f"Missing or linked build output: {path.name}")
    data = path.read_bytes()
    validate_binary(path.name, data)
    return data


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


def collect_files(binaries, target, stage, version):
    # Never walk a portable install. It can contain credentials, databases and logs.
    files = {name: load_binary(binaries / name) for name in SUBSYSTEMS}
    for name, expected in WEBVIEW2.items():
        if name.endswith(".txt"):
            files[name] = (RESOURCES / name).read_bytes().replace(b"\r\n", b"\n")
        if hashlib.sha256(files[name]).hexdigest() != expected:
            raise ValueError(f"WebView2 SDK mismatch for {name}. Review the DLL and notices together.")

    notices = stage / "THIRD_PARTY_LICENSES.txt"
    subprocess.run([sys.executable, "scripts/third_party.py", "--target", target,
                    "--output", str(notices)], cwd=ROOT, check=True)
    files[notices.name] = notices.read_bytes()
    files["LICENSE"] = (ROOT / "LICENSE").read_bytes().replace(b"\r\n", b"\n")
    intro = (RESOURCES / "START-HERE.txt").read_text(encoding="utf-8")
    files["START-HERE.txt"] = intro.replace("@VERSION@", version).replace("\n", "\r\n").encode("utf-8")
    return files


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


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin-dir", type=Path, default=ROOT / "target/windows/bin")
    parser.add_argument("--output-dir", type=Path, default=ROOT / "target/windows")
    parser.add_argument("--target", choices=TARGETS, help="Rust build target (defaults to rustc host)")
    args = parser.parse_args()
    target = args.target or native_target()
    if target not in TARGETS:
        parser.error("Specify the Windows x64 Rust target used for this build")

    version = desktop_version()
    folder = f"Trellis-v{version}-windows-x64"
    output = args.output_dir.resolve()
    output.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=output) as temporary:
        stage = Path(temporary)
        files = collect_files(args.bin_dir, target, stage, version)
        archive = stage / f"{folder}.zip"
        with zipfile.ZipFile(archive, "w") as package:
            for name, data in files.items():
                # Avoid embedding the build machine's paths, permissions and timestamps.
                entry = zipfile.ZipInfo(f"{folder}/{name}")
                entry.create_system = 0
                entry.external_attr = 0x20
                package.writestr(entry, data, zipfile.ZIP_DEFLATED, compresslevel=9)
        with zipfile.ZipFile(archive) as package:
            if package.namelist() != [f"{folder}/{name}" for name in files] or package.testzip():
                raise ValueError("Invalid Windows archive")
        payload = archive.read_bytes()
    checksum = f"{hashlib.sha256(payload).hexdigest()}  {archive.name}"
    write_asset(output / archive.name, payload)
    write_asset(output / (archive.name + ".sha256"), (checksum + "\n").encode("ascii"))
    print(checksum)


if __name__ == "__main__":
    main()
