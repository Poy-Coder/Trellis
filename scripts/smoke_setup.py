"""Check the built Windows installer against isolated installations only."""
import argparse
import ctypes
import hashlib
import os
from pathlib import Path
import sqlite3
import subprocess
import tempfile
import zipfile
from contextlib import closing, contextmanager

from package_windows import desktop_version
from release_verify import NATIVE_FILES, RECEIPT, setup_name, verify_archive, verify_setup


def run(setup, *args, fail=False):
    status = subprocess.run([setup, *args], timeout=90, creationflags=subprocess.CREATE_NO_WINDOW)
    if (status.returncode == 0) == fail:
        raise RuntimeError(f"Unexpected setup exit {status.returncode}")


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def receipt(folder, names):
    return "".join(f"{digest(folder / name)}  {name}\n" for name in names).encode("ascii")


def workspace(root, legacy):
    data = root / "data"
    data.mkdir()
    for name, schema in [
        ("desk.db", "CREATE TABLE task_cards_v1(id)" if legacy else
         "CREATE TABLE desktop_preferences(name TEXT PRIMARY KEY, value TEXT)"),
        ("trellis.db", "CREATE TABLE tasks(id); CREATE TABLE branches(id)" if legacy else
         "CREATE TABLE agents(id); CREATE TABLE settings(key TEXT PRIMARY KEY, value TEXT)"),
    ]:
        with closing(sqlite3.connect(data / name)) as db:
            db.executescript(schema)
        for suffix in ("-journal", "-wal", "-shm"):
            (data / (name + suffix)).touch()
    for name in ("site-ops/keep", "vault/notes.md", "quarantine/keep", "extra.txt", "desk.db.bak",
                 "demo.db.personal", "backups/upgrade-rust-manual/notes", "project-comparison-a.json.bak"):
        path = data / name
        path.parent.mkdir(exist_ok=True, parents=True)
        path.write_bytes(b"unrelated")
    backup = data / "backups/upgrade-rust-old"
    backup.mkdir()
    (backup / "desk.db").write_bytes(b"old snapshot")
    (backup / ".trellis-upgrade-v2.sha256").write_bytes(receipt(backup, ["desk.db"]))
    return data


def snapshot(folder):
    return {p.relative_to(folder): (digest(p), p.stat().st_mtime_ns)
            for p in folder.rglob("*") if p.is_file()}


def seed_old_state(root):
    data = workspace(root, True)
    files = ["history-review.json", "review-roots.json", "project-comparison-x.json",
             "demo.db", "demo.db-wal", "desk-demo.db", "desk-demo.db-shm",
             "hubd-demo.stderr.log", ".hub-live-17873.session", "demo-feeds/old"]
    for name in files:
        p = data / name
        p.parent.mkdir(exist_ok=True)
        p.write_bytes(b"old")
    cache = root / "Trellis.exe.WebView2"
    cache.mkdir()
    (cache / "cache").write_bytes(b"old")
    (root / ".trellis-stage-empty").mkdir()
    (root / "unrelated").write_bytes(b"keep")
    return data, files


def legacy_upgrade(setup, root, version):
    data, files = seed_old_state(root)
    protected = {p: v for p, v in snapshot(data).items() if (data / p).read_bytes() == b"unrelated"}
    run(setup, "--upgrade", root)
    assert (root / RECEIPT).read_bytes() == receipt(root, NATIVE_FILES)
    assert (root / "START-HERE.txt").read_text(encoding="utf-8").startswith(f"Trellis {version} ")
    assert not list(root.glob("*.dll")) and not list(root.glob(".trellis-stage-*"))
    for name in (".trellis-previous", "Trellis.exe.WebView2"):
        assert not (root / name).exists()
    assert (root / "unrelated").read_bytes() == b"keep"
    for name in files + ["demo-feeds"]:
        assert not (data / name).exists()
    assert snapshot(data) == protected


@contextmanager
def deny_rename(path):
    # Verification can read hubd.exe. The second rename fails after Trellis.exe moved.
    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel.CreateFileW.restype = ctypes.c_void_p
    handle = kernel.CreateFileW(str(path), 0x80000000, 1, None, 3, 0, None)
    if handle == ctypes.c_void_p(-1).value:
        raise ctypes.WinError(ctypes.get_last_error())
    try:
        yield
    finally:
        kernel.CloseHandle(ctypes.c_void_p(handle))


def smoke(folder, previous, next_setup=None):
    version = desktop_version()
    prefix = f"Trellis-v{version}-windows-x64"
    setup = (folder / setup_name(version)).resolve()
    archive = folder / (prefix + ".zip")
    verify_archive(archive, version, "windows-x64", bin_dir=folder / "bin")
    verify_setup(setup, archive, version)
    run(setup, "--verify")
    with tempfile.TemporaryDirectory(prefix="trellis-install-") as temp:
        root = Path(temp) / "本机 工作台"
        run(setup, root)
        with zipfile.ZipFile(archive) as z:
            for name in (*NATIVE_FILES, RECEIPT):
                assert (root / name).read_bytes() == z.read(prefix + "/" + name)
        run(setup, root, fail=True)
        # Self-contained old receipt fixture. --previous additionally exercises real ZIPs.
        (root / "START-HERE.txt").write_bytes(b"Trellis 0.22.0 old")
        (root / "Trellis.exe").write_bytes(b"old desktop")
        (root / RECEIPT).write_bytes(receipt(root, NATIVE_FILES))
        run(setup, root / ".trellis-stage-old")
        run(setup, root / ".trellis-previous")
        legacy_upgrade(setup, root, version)
        print("PASS A legacy v0.22 cleanup and protected files", flush=True)

    with tempfile.TemporaryDirectory(prefix="trellis-current-") as temp:
        root = Path(temp) / "app"
        run(setup, root)
        data = workspace(root, False)
        before = snapshot(data)
        expected = {p: v for p, v in before.items() if "upgrade-rust-old" not in p.parts}
        run(next_setup or setup, "--upgrade", root)
        assert not (root / ".trellis-previous").exists()
        assert snapshot(data) == expected
        if next_setup:
            assert (root / "START-HERE.txt").read_text(encoding="utf-8").startswith("Trellis 2.0.2 ")
        print("PASS B v2 databases, sidecars and protected files unchanged", flush=True)
        run(setup, "--uninstall", root)
        assert not (root / "Trellis.exe").exists()
        run(setup, "--rollback", root)
        assert (root / "Trellis.exe").is_file() and snapshot(data) == expected
        (root / "hubd.exe").write_bytes(b"external")
        run(setup, "--upgrade", root, fail=True)
        assert (root / "hubd.exe").read_bytes() == b"external"
        print("PASS uninstall, restore, reject modified program", flush=True)

    with tempfile.TemporaryDirectory(prefix="trellis-rollback-") as temp:
        root = Path(temp) / "app"
        run(setup, root)
        (root / "Trellis.exe").write_bytes(b"old desktop")
        (root / "START-HERE.txt").write_bytes(b"Trellis 0.22.0 old")
        (root / RECEIPT).write_bytes(receipt(root, NATIVE_FILES))
        seed_old_state(root)
        before = snapshot(root)
        with deny_rename(root / "hubd.exe"):
            run(setup, "--upgrade", root, fail=True)
        assert before.items() <= snapshot(root).items()
        assert not (root / ".trellis-previous").exists()
        assert len(list((root / "data/backups").glob("upgrade-rust-*"))) == 3
        print("PASS C mid-transfer rollback retains old programs, state and backups", flush=True)

    with tempfile.TemporaryDirectory(prefix="trellis-checkout-") as temp:
        checkout = Path(temp)
        cargo = checkout / "crates/desk/Cargo.toml"
        cargo.parent.mkdir(parents=True)
        cargo.touch()
        root = checkout / "Trellis"
        run(setup, root)
        data = workspace(checkout, True)
        before = snapshot(data)
        run(setup, "--upgrade", root)
        assert before.items() <= snapshot(data).items()
        assert not (root / "data").exists()
        print("PASS checkout keeps external workspace", flush=True)

    with tempfile.TemporaryDirectory(prefix="trellis-junction-") as temp:
        root = Path(temp) / "app"
        run(setup, root)
        cache = root / "Trellis.exe.WebView2"
        cache.mkdir()
        target = Path(temp) / "outside"
        target.mkdir()
        (target / "keep").write_bytes(b"private")
        junction = cache / "linked"
        subprocess.run(["powershell", "-NoProfile", "-NonInteractive", "-Command",
                        "New-Item -ItemType Junction -Path $env:LINK -Target $env:DEST -ErrorAction Stop | Out-Null"],
                       env=dict(os.environ, LINK=str(junction), DEST=str(target)), check=True,
                       creationflags=subprocess.CREATE_NO_WINDOW)
        assert junction.lstat().st_file_attributes & 0x400
        run(setup, "--upgrade", root)
        assert junction.lstat().st_file_attributes & 0x400 and (target / "keep").read_bytes() == b"private"
        junction.rmdir()
        print("PASS nested reparse point and external target retained", flush=True)

    for old in previous:
        old_version = old.name.removeprefix("Trellis-v").removesuffix("-windows-x64.zip")
        verify_archive(old, old_version, "windows-x64")
        with tempfile.TemporaryDirectory(prefix="trellis-old-") as temp:
            with zipfile.ZipFile(old) as z:
                z.extractall(temp)
            legacy_upgrade(setup, Path(temp) / old.stem, version)
        print("PASS official ZIP upgrade", old_version, flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--folder", required=True, type=Path)
    parser.add_argument("--previous", type=Path, nargs="*", default=[])
    parser.add_argument("--next-setup", type=Path, help="Optional isolated v2.0.2 test build for scenario B")
    args = parser.parse_args()
    smoke(args.folder, args.previous, args.next_setup)
