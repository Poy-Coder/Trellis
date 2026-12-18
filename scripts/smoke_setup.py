"""Check the exact installer resource and exercise upgrades only in temporary directories."""
import argparse
from contextlib import closing
from pathlib import Path
import re
import shutil
import sqlite3
import subprocess
import tempfile
from zipfile import ZipFile

from package_setup import compile_setup, desktop_version
from release_verify import WINDOWS_FILES, setup_name, verify_archive, verify_setup


def check(folder, previous=None, hub=None, shots=None, portable=()):
    version = desktop_version()
    archive = folder / f"Trellis-v{version}-windows-x64.zip"
    setup = folder / setup_name(version)
    verify_archive(archive, version, "windows-x64")
    verify_setup(setup, archive, version)
    subprocess.run([setup, "--verify"], check=True, timeout=30, creationflags=subprocess.CREATE_NO_WINDOW)
    with tempfile.TemporaryDirectory(prefix="Trellis 升级 ") as tmp:
        root = Path(tmp)
        test = root / "SetupTests.exe"
        compile_setup(archive, version, test, tests=True)
        # Optional real archives from before setup existed. This path performs
        # file operations only. No historical executable is launched.
        for source in portable:
            match = re.fullmatch(r"Trellis-v(0\.(?:[6-9]|1[0-2])\.0)-windows-x64\.zip", source.name)
            if not match:
                raise ValueError("Expected a portable release from 0.6.0 through 0.12.0")
            prior = match[1]
            sample = root / f"portable-{prior}"
            sample.mkdir()
            names = set(WINDOWS_FILES)
            if prior in ("0.6.0", "0.7.0"):
                names.add("hub-ui.exe")
            prefix = "" if prior == "0.6.0" else source.stem + "/"
            with ZipFile(source) as pkg:
                if sum(e.file_size for e in pkg.infolist()) > 256 * 1024 * 1024:
                    raise ValueError("Oversized portable archive")
                for name in names:
                    (sample / name).write_bytes(pkg.read(prefix + name))
        old = root / "old"
        old.mkdir()
        prior_version = version
        if previous:
            prior_version = previous.name.removeprefix("Trellis-v").removesuffix("-windows-x64.zip")
            verify_archive(previous, prior_version, "windows-x64")
        with ZipFile(previous or archive) as pkg:
            for name in WINDOWS_FILES:
                (old / name).write_bytes(pkg.read(f"Trellis-v{prior_version}-windows-x64/{name}"))
        if not previous:
            # CI is independent of network access and older GitHub releases.
            (old / "START-HERE.txt").write_text("Trellis 0.0.1  ·  Windows x64\n", encoding="utf-8")
            (old / "LICENSE").write_bytes(b"fixture")
        if hub:
            shutil.copyfile(hub, root / "updated-hub.exe")
        data = old / "data"
        data.mkdir()
        with closing(sqlite3.connect(data / "desk.db")) as db:
            db.executescript("CREATE TABLE test(value TEXT); INSERT INTO test VALUES('keep me');")
        for relative in ("feeds/probe.json", "history-review.json", "review-roots.json",
                         "backups/existing/desk.db", "subfolder/note.txt"):
            item = data / relative
            item.parent.mkdir(exist_ok=True, parents=True)
            item.write_bytes(b"synthetic data")
        untouched = {p: p.read_bytes() for p in data.rglob("*") if p.is_file()}
        run = subprocess.run([test, root, "legacy" if previous else "fixture"], cwd=root,
                             capture_output=True, timeout=120, creationflags=subprocess.CREATE_NO_WINDOW)
        print(run.stdout.decode("utf-8", "replace"), end="")
        if run.returncode:
            print(run.stderr.decode("utf-8", "replace"))
            run.check_returncode()
        assert all(p.read_bytes() == raw for p, raw in untouched.items())
        with closing(sqlite3.connect((data / "desk.db").as_uri() + "?mode=ro", uri=True)) as db:
            assert db.execute("SELECT * FROM test").fetchall() == [("keep me",)]
        for file in [data / "demo.db", *(data / "backups").glob("upgrade-*/demo.db")]:
            with closing(sqlite3.connect(file.as_uri() + "?mode=ro", uri=True)) as db:
                assert db.execute("PRAGMA integrity_check").fetchall() == [("ok",)]
                assert db.execute("SELECT COUNT(*) FROM sqlite_schema WHERE type='table'").fetchone()[0] > 0
        if shots:
            shots.mkdir(parents=True, exist_ok=True)
            for path in root.glob("*.png"):
                shutil.copy2(path, shots / path.name)
    print("PASS installer resource, SQLite rows, feeds, history and prior backups")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--folder", required=True, type=Path)
    parser.add_argument("--previous", type=Path)
    parser.add_argument("--hub", type=Path)
    parser.add_argument("--shots", type=Path)
    parser.add_argument("--portable", type=Path, action="append", default=[],
                        help="Also upgrade a historical ZIP without launching its binaries. Repeatable.")
    args = parser.parse_args()
    check(args.folder.resolve(), args.previous, args.hub, args.shots, args.portable)
