"""Build a standalone per-user Windows installer from the verified portable ZIP."""
import argparse
import ctypes as ct
import hashlib
import json
import os
from pathlib import Path
import struct
import subprocess
import tempfile
from zipfile import ZipFile

if __package__:
    from .package_windows import ROOT, desktop_version, write_asset
    from .release_verify import WINDOWS_FILES, setup_name, verify_archive, verify_setup
else:
    from package_windows import ROOT, desktop_version, write_asset
    from release_verify import WINDOWS_FILES, setup_name, verify_archive, verify_setup

SOURCES = ROOT / "scripts/windows/setup"


def desktop_icon(exe):
    """Convert the desktop's compiled RT_GROUP_ICON resource to an ICO for csc."""
    kernel = ct.windll.kernel32
    for call in (kernel.LoadLibraryExW, kernel.FindResourceW, kernel.LoadResource, kernel.LockResource):
        call.restype = ct.c_void_p
    module = ct.c_void_p(kernel.LoadLibraryExW(str(exe.resolve()), None, 0x22))
    if not module.value:
        raise ValueError("Cannot load desktop icon resources")

    def blob(kind, index):
        resource = ct.c_void_p(kernel.FindResourceW(module, index, kind))
        if not resource.value:
            raise ValueError("Missing desktop icon resource")
        pointer = kernel.LockResource(ct.c_void_p(kernel.LoadResource(module, resource)))
        size = kernel.SizeofResource(module, resource)
        if not pointer or size <= 0:
            raise ValueError("Empty desktop icon resource")
        return ct.string_at(pointer, size)

    try:
        group = blob(14, 1)
        reserved, kind, count = struct.unpack_from("<HHH", group)
        if reserved or kind != 1 or not 1 <= count <= 32 or len(group) != 6 + 14 * count:
            raise ValueError("Invalid desktop icon group")
        table = bytearray(group[:6])
        images = bytearray()
        for index in range(count):
            begin = 6 + 14 * index
            length, resource_id = struct.unpack_from("<IH", group, begin + 8)
            raw = blob(3, resource_id)
            if len(raw) != length:
                raise ValueError("Invalid icon length")
            table.extend(group[begin:begin + 12])
            table.extend(struct.pack("<I", 6 + 16 * count + len(images)))
            images.extend(raw)
        return table + images
    finally:
        kernel.FreeLibrary(module)


def compile_setup(archive, version, dest, *, tests=False):
    digest = verify_archive(archive, version, "windows-x64")
    csc = Path(os.environ["SystemRoot"]) / "Microsoft.NET/Framework64/v4.0.30319/csc.exe"
    if not csc.is_file():
        raise FileNotFoundError("Missing the Windows .NET Framework x64 C# compiler")
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        exe = work / "Trellis.exe"
        with ZipFile(archive) as release:
            exe.write_bytes(release.read(f"Trellis-v{version}-windows-x64/Trellis.exe"))
        icon = work / "app.ico"
        icon.write_bytes(desktop_icon(exe))
        # Switch the launchable executable last. Never include personal files.
        names = sorted(WINDOWS_FILES - {"Trellis.exe"}) + ["Trellis.exe"]
        fields = ", ".join(json.dumps(name) for name in names)
        generated = work / "Version.cs"
        generated.write_text(f"""using System.Reflection;
[assembly: AssemblyTitle("Trellis Setup")]
[assembly: AssemblyProduct("Trellis")]
[assembly: AssemblyVersion("{version}.0")]
[assembly: AssemblyFileVersion("{version}.0")]
namespace TrellisSetup {{
    internal static class Build {{
        internal const string Version = "{version}";
        internal const string Digest = "{digest}";
        internal static readonly string[] Files = {{ {fields} }};
    }}
}}""", encoding="utf-8")
        sources = [SOURCES / name for name in ("Payload.cs", "Location.cs", "Legacy.cs", "Transaction.cs",
                                               "UpgradeBackup.cs", "Integration.cs", "Window.cs")]
        args = ["/target:winexe", "/main:TrellisSetup.Program"]
        if tests:
            sources.append(SOURCES / "Tests.cs")
            args = ["/target:exe", "/main:TrellisSetup.Tests"]
        refs = ["System", "System.Core", "System.Windows.Forms", "System.Drawing", "System.IO.Compression",
                "Microsoft.CSharp"]
        subprocess.run([csc, "/nologo", "/noconfig", "/utf8output", "/codepage:65001", "/platform:x64",
                        "/optimize+", "/debug-", "/warnaserror+", *args,
                        *(f"/reference:{name}.dll" for name in refs), f"/out:{dest.resolve()}",
                        f"/resource:{archive.resolve()},Trellis.Windows.zip",
                        f"/win32manifest:{SOURCES / 'app.manifest'}", f"/win32icon:{icon}",
                        generated, *sources], cwd=work, check=True)


def build(archive, version, folder):
    folder.mkdir(parents=True, exist_ok=True)
    dest = folder / setup_name(version)
    with tempfile.TemporaryDirectory(dir=folder) as tmp:
        built = Path(tmp) / dest.name
        compile_setup(archive, version, built)
        digest = verify_setup(built, archive, version)
        subprocess.run([built, "--verify"], check=True, timeout=30, creationflags=subprocess.CREATE_NO_WINDOW)
        write_asset(dest, built.read_bytes())
    write_asset(dest.with_suffix(".exe.sha256"), f"{digest}  {dest.name}\n".encode("ascii"))
    return dest, digest


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--archive", type=Path, required=True)
    parser.add_argument("--output-dir", type=Path)
    args = parser.parse_args()
    version = desktop_version()
    path, checksum = build(args.archive.resolve(), version, (args.output_dir or args.archive.parent).resolve())
    print(checksum, path.name)
