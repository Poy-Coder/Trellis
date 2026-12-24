"""Check the built Windows installer against isolated installations only."""
import argparse
from pathlib import Path
import sqlite3
import subprocess
import tempfile
import zipfile
from contextlib import closing

from package_windows import desktop_version
from release_verify import NATIVE_FILES, RECEIPT, setup_name, verify_archive, verify_setup


def run(setup, *args, fail=False):
    status = subprocess.run([setup, *args], timeout=60, creationflags=subprocess.CREATE_NO_WINDOW)
    if (status.returncode == 0) == fail:
        raise RuntimeError(f"Unexpected setup exit {status.returncode}")


def workspace(root):
    data = root / "data"
    data.mkdir()
    with closing(sqlite3.connect(data / "desk.db")) as db:
        db.execute("CREATE TABLE demo(value TEXT)")
        db.execute("INSERT INTO demo VALUES('保留测试')")
        db.commit()
    (data / "extra.txt").write_bytes(b"unrelated")
    return data


def check_data(data, original):
    assert (data / "desk.db").read_bytes() == original
    assert (data / "extra.txt").read_bytes() == b"unrelated"
    copies = list((data / "backups").glob("upgrade-rust-*/desk.db"))
    assert 1 <= len(copies) <= 3 and all(p.read_bytes() == original for p in copies)


def smoke(folder, previous):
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
        data = workspace(root)
        original = (data / "desk.db").read_bytes()
        run(setup, "--upgrade", root)
        run(setup, "--rollback", root)
        run(setup, "--uninstall", root)
        assert not (root / "Trellis.exe").exists()
        run(setup, "--rollback", root)
        assert (root / "Trellis.exe").is_file()
        check_data(data, original)
        (root / "hubd.exe").write_bytes(b"external")
        run(setup, "--upgrade", root, fail=True)
        assert (root / "hubd.exe").read_bytes() == b"external"
        check_data(data, original)
    print("PASS native setup, rollback, uninstall, backups, unknown files", flush=True)
    with tempfile.TemporaryDirectory(prefix="trellis-checkout-") as temp:
        checkout = Path(temp)
        cargo = checkout / "crates/desk/Cargo.toml"
        cargo.parent.mkdir(parents=True)
        cargo.touch()
        root = checkout / "Trellis"
        run(setup, root)
        data = workspace(checkout)
        original = (data / "desk.db").read_bytes()
        run(setup, "--upgrade", root)
        check_data(data, original)
        assert not (root / "data").exists()
        print("PASS checkout upgrade backs up the desktop workspace", flush=True)
    for old in previous:
        old_version = old.name.removeprefix("Trellis-v").removesuffix("-windows-x64.zip")
        verify_archive(old, old_version, "windows-x64")
        with tempfile.TemporaryDirectory(prefix="trellis-old-") as temp:
            with zipfile.ZipFile(old) as z:
                z.extractall(temp)
            root = Path(temp) / old.stem
            before = {p.name: p.read_bytes() for p in root.iterdir()}
            data = workspace(root)
            original = (data / "desk.db").read_bytes()
            run(setup, "--upgrade", root)
            assert (root / RECEIPT).is_file() and not list(root.glob("*.dll"))
            check_data(data, original)
            run(setup, "--rollback", root)
            assert {p.name: p.read_bytes() for p in root.iterdir() if p.is_file()} == before
            check_data(data, original)
        print("PASS upgrade and rollback", old_version, flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--folder", required=True, type=Path)
    parser.add_argument("--previous", type=Path, nargs="*", default=[])
    args = parser.parse_args()
    smoke(args.folder, args.previous)
