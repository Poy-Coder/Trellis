"""Collect license texts offline for a Windows or macOS desktop release."""

import argparse
import json
import re
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
WEB = ROOT / "crates/desk/web"
LICENSES = ROOT / "docs/licenses"
OUTPUT = ROOT / ".tools/public-notices/THIRD_PARTY_LICENSES.txt"
LICENSE_NAME = re.compile(r"^(?:licen[cs]e|copyright|notices?|copying|third[-_ ]*party)\b", re.I)

EGUI = {"ecolor", "eframe", "egui", "egui-winit", "egui_glow",
        "emath", "epaint", "epaint_default_fonts"}
EGUI_REV = "4c9460b644b27168d16fdadf646f4390aab2250f"
UPSTREAM = {
    "egui": ("emilk/egui", EGUI_REV),
    "accesskit": ("AccessKit/accesskit", "f3026222559c7f5f46d8f25cb7404de68eb149f0"),
    "profiling": ("aclysma/profiling", "8271551172eb6fa4cba47369aedd93790c623df9"),
}

# These crates omit the repository-wide license in the .crate archive.
# The older revisions have identical LICENSE.txt files. The newer LICENSE.md
# documents which MIT/Apache/Zlib options are available for each component.
OBJC2_MIT_REV = "4fc083f1c6d6784577e38b0ee8dbd344481e2fd2"
OBJC2_MIT = {OBJC2_MIT_REV, "5237cbf081d04ef75a1f6a207b4018e7c1ae7438",
             "e282618be4c3a3b9542957e0c8540e9588472ce8"}
OBJC2_MD = {"d7d2fa23ceaa5e6096c923b081040e5d81b3b9df", "8d214f5477365ffcbcbb7de058c86ed9a518efb7",
            "b4167b582b2f75f9a1be75495c41b765344fd03c", "7b1abfd750a2cacaea71d6a56ecfb83cb7de560b"}
DISPATCH_REV = "82d6c7a5b75dc0c71c3f46f87bb6c16a476f7748"

# The published crates omit the repository's root LICENSE. These source
# revisions were checked against https://github.com/wravery/webview2-rs.
WEBVIEW_REVISIONS = {
    "webview2-com": "edc2caf886175ccaebe86078c9cfe1ae2a187328",
    "webview2-com-sys": "edc2caf886175ccaebe86078c9cfe1ae2a187328",
    "webview2-com-macros": "dffa41a8a46d3f5565eefbff2de57d38d399f158",
}
WEBVIEW_MIT = """MIT License

Copyright (c) 2021 Bill Avery

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE."""


def cargo(command, *args):
    return subprocess.check_output(
        ["cargo", command, "--locked", "--offline", *args], cwd=ROOT, encoding="utf-8"
    )


def cargo_packages(target):
    # Metadata alone may unify optional features from other workspace members.
    # The classic UI ships only in the Windows release.
    roots = ["-p", "trellis", "-p", "hubd"]
    if not target.endswith("-apple-darwin"):
        roots += ["-p", "hub-ui"]
    meta = json.loads(cargo("metadata", "--format-version", "1", "--filter-platform", target))
    tree = cargo("tree", *roots, "--target", target,
                 "--edges", "normal,build", "--prefix", "none", "--format", "{p}")
    selected = {tuple(line.split()[:2]) for line in tree.splitlines() if line.strip()}
    for pkg in meta["packages"]:
        key = pkg["name"], "v" + pkg["version"]
        if key not in selected:
            continue
        selected.remove(key)
        if pkg["id"] not in meta["workspace_members"]:
            yield pkg["name"], pkg["version"], pkg["license"], Path(pkg["manifest_path"]).parent
    if selected:
        raise ValueError(f"Unmatched Cargo packages: {selected}")


def npm_packages():
    packages = json.loads((WEB / "package-lock.json").read_bytes())["packages"]
    for rel, pkg in packages.items():
        if not rel:
            continue
        # Vite injects its modulepreload polyfill into the compiled JavaScript.
        if (pkg.get("dev") or pkg.get("devOptional")) and rel != "node_modules/vite":
            continue
        name = rel.rsplit("node_modules/", 1)[-1]
        folder = WEB / rel
        installed = json.loads((folder / "package.json").read_bytes())
        if (installed["name"], installed["version"]) != (name, pkg["version"]):
            raise ValueError(f"Run npm ci before generating notices for {name}")
        yield name, pkg["version"], pkg["license"], folder


def choice(expression):
    if expression == "(MIT OR Apache-2.0) AND OFL-1.1 AND Ubuntu-font-1.0":
        return "MIT AND OFL-1.1 AND Ubuntu-font-1.0"
    if expression == "(MIT OR Apache-2.0) AND Unicode-3.0":
        return "MIT AND Unicode-3.0"
    if " AND " in expression:
        return expression
    choices = expression.replace("/", " OR ").split(" OR ")
    return "MIT" if "MIT" in choices else choices[0]


def font_notices(folder):
    # Copyright lines from the name records of the font files packaged in
    # epaint_default_fonts. Include both optional emoji fonts for completeness.
    yield "fonts/Ubuntu-Light.ttf", "Copyright 2011 Canonical Ltd.  Licensed under the Ubuntu Font Licence 1.0"
    yield "fonts/NotoEmoji-Regular.ttf", "Copyright 2013 Google Inc. All Rights Reserved."
    for path in sorted((folder / "fonts").glob("*.txt")):
        yield "fonts/" + path.name, path.read_text(encoding="utf-8-sig").rstrip()


def notices(name, folder, selected, standard):
    project = "egui" if name in EGUI else name
    if name in {"block2", "objc-sys", "objc2", "dispatch"} or name.startswith("objc2-"):
        revision = json.loads((folder / ".cargo_vcs_info.json").read_bytes())["git"]["sha1"]
        mit = (LICENSES / "objc2-MIT.txt").read_text(encoding="utf-8").rstrip()
        if name == "dispatch":
            # rust-dispatch's manifest names the same author and MIT terms
            # as the historical objc2 notice, but includes no license text.
            if revision != DISPATCH_REV or selected != "MIT":
                raise ValueError("Recheck the rust-dispatch author and license")
            yield f"https://github.com/SSheldon/rust-dispatch/blob/{revision}/Cargo.toml (MIT)", mit
            return
        if selected != "MIT" or revision not in OBJC2_MIT | OBJC2_MD:
            raise ValueError(f"Recheck the objc2 license for {name} at {revision}")
        repo = "https://github.com/madsmtm/objc2/blob"
        if revision in OBJC2_MD:
            yield f"{repo}/{revision}/LICENSE.md", (LICENSES / "objc2-LICENSE.md").read_text(encoding="utf-8").rstrip()
        yield f"{repo}/{OBJC2_MIT_REV}/LICENSE.txt", mit
        return
    if project in UPSTREAM:
        repo, revision = UPSTREAM[project]
        if json.loads((folder / ".cargo_vcs_info.json").read_bytes())["git"]["sha1"] != revision:
            raise ValueError(f"Refresh upstream notices in docs/licenses for {name}")
        url = f"https://github.com/{repo}/blob/{revision}"
        yield url + "/LICENSE-MIT", (LICENSES / f"{project}-MIT.txt").read_text(encoding="utf-8").rstrip()
        if name == "epaint_default_fonts":
            yield from font_notices(folder)
        if name == "accesskit":
            for rel in ("src/lib.rs", "src/geometry.rs"):
                header = (folder / rel).read_text(encoding="utf-8").split("\n\n", 2)
                yield rel, "\n\n".join(header[:2])
            yield url + "/LICENSE.chromium", (LICENSES / "LICENSE.chromium").read_text(encoding="utf-8").rstrip()
        return
    if name in {"gl_generator", "khronos_api"}:
        yield "gl-rs", "Copyright 2015 Brendan Zabarauskas and the gl-rs developers"
        yield "Apache-2.0", standard["Apache-2.0"]
        if name == "khronos_api":
            for rel in ("api/xml/gl.xml", "api/xml/wgl.xml", "api_egl/api/egl.xml"):
                with (folder / rel).open(encoding="utf-8") as xml:
                    header = xml.read(4096)
                yield rel, re.search(r"(?:<comment>|<!--)(.*?)(?:</comment>|-->)", header, re.S)[1].strip()
        return
    if name == "clipboard-win":
        yield "Boost Software License", standard["BSL-1.0"]
        return
    if name in WEBVIEW_REVISIONS:
        revision = json.loads((folder / ".cargo_vcs_info.json").read_bytes())["git"]["sha1"]
        if revision != WEBVIEW_REVISIONS[name] or selected != "MIT":
            raise ValueError(f"Recheck upstream webview2-rs LICENSE for {name}")
        yield f"https://github.com/wravery/webview2-rs/blob/{revision}/LICENSE", WEBVIEW_MIT
        return
    for f in sorted(folder.iterdir()):
        if not f.is_file() or not LICENSE_NAME.match(f.name):
            continue
        # Omit separate files for alternatives. Keep combined license texts,
        # copyright statements, subcomponent terms and additional notices.
        if any(term in f.name.lower() and spdx not in selected for term, spdx in [
            ("apache", "Apache-2.0"), ("boost", "BSL-1.0"), ("zlib", "Zlib"), ("bsd", "BSD"),
            ("gpl", "GPL")
        ]):
            continue
        body = f.read_text(encoding="utf-8-sig")
        if name == "vite":
            body = body.split("# Licenses of bundled dependencies")[0]
        yield f.name, body.rstrip()
    if name == "tracing-core":
        yield "src/spin/LICENSE", (folder / "src/spin/LICENSE").read_text(encoding="utf-8").rstrip()
    if name == "libsqlite3-sys":
        with (folder / "sqlite3/sqlite3.c").open(encoding="utf-8") as source:
            intro = source.read(4096)
        version = re.search(r"\*\* version ([0-9.]+)\.", intro)[1]
        start = intro.index("** The author disclaims copyright")
        end = intro.index("\n*****", start)
        yield f"SQLite {version} (sqlite3/sqlite3.c)", intro[start:end]


def package_text(standard, manager, name, version, expression, folder):
    selected = choice(expression)
    parts = [f"{manager}  {name}  {version}\nDeclared: {expression}\nSelected: {selected}"]
    if manager == "Cargo" and selected == "MPL-2.0":
        parts.append(f"Unmodified source: https://crates.io/api/v1/crates/{name}/{version}/download")
    for source, body in notices(name, folder, selected, standard):
        parts.append(f"--- {source} ---\n{body}")
    content = "\n\n".join(parts)
    checked = " ".join(content.lower().split())
    markers = {
        "MIT": "permission is hereby granted", "Apache-2.0": "apache license",
        "CC0-1.0": "cc0 1.0", "BSD-3-Clause": "redistribution and use",
        "Zlib": "altered source versions", "Unicode-3.0": "unicode license v3",
        "CDLA-Permissive-2.0": "community data license agreement", "ISC": "permission to use",
        "BSL-1.0": "boost software license", "OFL-1.1": "sil open font license",
        "Ubuntu-font-1.0": "ubuntu font licence version 1.0",
        "MPL-2.0": "mozilla public license version 2.0",
    }
    for license_id in selected.split(" AND "):
        if license_id not in markers or markers[license_id] not in checked:
            raise ValueError(f"Review {name} {version}, missing or unknown license {license_id}")
    return content


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--target", default="x86_64-pc-windows-gnullvm")
    parser.add_argument("--output", type=Path, default=OUTPUT)
    args = parser.parse_args()
    mac = args.target.endswith("-apple-darwin")
    rust = sorted(cargo_packages(args.target))
    web = sorted(npm_packages())
    # Some published crates declare standard licenses but omit a copy of the
    # text in their archives. Obtain the same terms from the locked sources.
    folders = {name: path for name, _, _, path in rust}
    standard = {
        "Apache-2.0": (folders["winit"] / "LICENSE").read_text(encoding="utf-8").rstrip(),
    }
    if "clipboard-win" in folders:
        standard["BSL-1.0"] = (folders["error-code"] / "LICENSE").read_text(encoding="utf-8").rstrip()
    components = "desktop, Hub and build dependencies" if mac else "desktop, Hub, classic UI and build dependencies"
    sections = [
        "Trellis | Third-party licenses and notices\n"
        f"Target: {args.target}\n"
        f"Cargo: {len(rust)} packages ({components})\n"
        f"npm: {len(web)} packages (production dependency graph and Vite core)\n\n"
        "Some entries cover build-time components or unused portions of packages.\n"
        "SQLite is listed under libsqlite3-sys. Lucide includes Feather notices.\n\n"
        "Client icons identify the corresponding integrations. Names and marks belong "
        "to their respective owners. No endorsement is implied.\n"
        "MyAgents, DeepSeek Harness and OpenAI Codex: desktop application icons.\n"
        "Claude: https://claude.com/icon.png\n"
        "Gemini CLI: https://geminicli.com/brand-kit/\n"
        "OpenCode: https://opencode.ai/brand"
    ]
    if not mac:
        sections[0] += (
            "\nBundled egui fonts are listed under epaint_default_fonts.\n"
            "For Microsoft WebView2Loader.dll, see Microsoft-WebView2-LICENSE.txt\n"
            "and Microsoft-WebView2-NOTICE.txt alongside these notices.\n"
            "https://www.nuget.org/packages/Microsoft.Web.WebView2/1.0.3800.47/License"
        )
    for manager, packages in [("Cargo", rust), ("npm", web)]:
        sections.extend(package_text(standard, manager, *pkg) for pkg in packages)
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(("\n\n" + "=" * 74 + "\n\n").join(sections) + "\n",
                           encoding="utf-8", newline="\n")
    print(f"Wrote {args.output.name}: {len(rust)} Cargo, {len(web)} npm")


if __name__ == "__main__":
    main()
