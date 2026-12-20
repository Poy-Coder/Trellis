//! Generate notices offline from exactly the packages selected by Cargo.
//! The package graph for a platform is narrower than workspace metadata.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

fn output(args: &[&str]) -> Result<String> {
    let result = Command::new(env!("CARGO"))
        .current_dir(root())
        .args(args)
        .args(["--locked", "--offline"])
        .stderr(Stdio::inherit())
        .output()?;
    ensure!(result.status.success(), "cargo {} failed", args[0]);
    Ok(String::from_utf8(result.stdout)?)
}
fn selected(expression: &str) -> String {
    match expression {
        "(MIT OR Apache-2.0) AND OFL-1.1 AND Ubuntu-font-1.0" => {
            "MIT AND OFL-1.1 AND Ubuntu-font-1.0".into()
        }
        "(MIT OR Apache-2.0) AND Unicode-3.0" => "MIT AND Unicode-3.0".into(),
        v if v.contains(" AND ") => v.into(),
        v => {
            let options = v.replace('/', " OR ");
            if options.split(" OR ").map(str::trim).any(|v| v == "MIT") {
                "MIT".into()
            } else {
                options.split(" OR ").map(str::trim).next().unwrap().into()
            }
        }
    }
}
fn paths(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut files = fs::read_dir(dir)?
        .map(|e| e.map(|e| e.path()))
        .collect::<std::io::Result<Vec<_>>>()?;
    files.sort();
    Ok(files)
}
fn text(path: &Path) -> Result<String> {
    let v = fs::read_to_string(path).with_context(|| format!("Read {}", path.display()))?;
    Ok(v.trim_start_matches('\u{feff}')
        .trim_end()
        .replace("\r\n", "\n"))
}
fn revision(dir: &Path) -> Result<String> {
    let meta: Value = serde_json::from_str(&text(&dir.join(".cargo_vcs_info.json"))?)?;
    Ok(meta["git"]["sha1"]
        .as_str()
        .context("Missing crate revision")?
        .into())
}
struct Licenses {
    apache: String,
    boost: Option<String>,
}
fn add(body: &mut String, name: &str, content: &str) {
    body.push_str(&format!("\n\n--- {name} ---\n{}", content.trim_end()));
}
fn collect(
    name: &str,
    dir: &Path,
    license: &str,
    common: &Licenses,
    body: &mut String,
) -> Result<()> {
    let docs = root().join("docs/licenses");
    let project = match name {
        "ecolor"
        | "eframe"
        | "egui"
        | "egui-winit"
        | "egui_glow"
        | "emath"
        | "epaint"
        | "epaint_default_fonts" => Some((
            "egui",
            "emilk/egui",
            "4c9460b644b27168d16fdadf646f4390aab2250f",
        )),
        "accesskit" => Some((
            name,
            "AccessKit/accesskit",
            "f3026222559c7f5f46d8f25cb7404de68eb149f0",
        )),
        "profiling" => Some((
            name,
            "aclysma/profiling",
            "8271551172eb6fa4cba47369aedd93790c623df9",
        )),
        _ => None,
    };
    if let Some((file, repo, rev)) = project {
        ensure!(revision(dir)? == rev, "Refresh upstream notices for {name}");
        let url = format!("https://github.com/{repo}/blob/{rev}");
        add(
            body,
            &format!("{url}/LICENSE-MIT"),
            &text(&docs.join(format!("{file}-MIT.txt")))?,
        );
        if name == "epaint_default_fonts" {
            add(
                body,
                "fonts/Ubuntu-Light.ttf",
                "Copyright 2011 Canonical Ltd. Licensed under the Ubuntu Font Licence 1.0",
            );
            add(
                body,
                "fonts/NotoEmoji-Regular.ttf",
                "Copyright 2013 Google Inc. All Rights Reserved.",
            );
            for path in paths(&dir.join("fonts"))? {
                if path.extension().is_some_and(|e| e == "txt") {
                    add(
                        body,
                        &format!("fonts/{}", path.file_name().unwrap().to_string_lossy()),
                        &text(&path)?,
                    );
                }
            }
        }
        if name == "accesskit" {
            for rel in ["src/lib.rs", "src/geometry.rs"] {
                add(
                    body,
                    rel,
                    &text(&dir.join(rel))?
                        .split("\n\n")
                        .take(2)
                        .collect::<Vec<_>>()
                        .join("\n\n"),
                );
            }
            add(
                body,
                &format!("{url}/LICENSE.chromium"),
                &text(&docs.join("LICENSE.chromium"))?,
            );
        }
        return Ok(());
    }
    if matches!(
        name,
        "block2" | "objc-sys" | "objc2" | "dispatch" | "dispatch2"
    ) || name.starts_with("objc2-")
    {
        let rev = revision(dir)?;
        ensure!(license == "MIT", "Check {name} license");
        let mit = text(&docs.join("objc2-MIT.txt"))?;
        if name == "dispatch" {
            ensure!(
                rev == "82d6c7a5b75dc0c71c3f46f87bb6c16a476f7748",
                "Refresh dispatch notice"
            );
            add(
                body,
                &format!("https://github.com/SSheldon/rust-dispatch/blob/{rev}/Cargo.toml (MIT)"),
                &mit,
            );
        } else {
            let base = "https://github.com/madsmtm/objc2/blob";
            let original = "4fc083f1c6d6784577e38b0ee8dbd344481e2fd2";
            if [
                "8852b424193ca41602281b3d7540d7c8ed51e49a",
                "d7d2fa23ceaa5e6096c923b081040e5d81b3b9df",
                "8d214f5477365ffcbcbb7de058c86ed9a518efb7",
                "b4167b582b2f75f9a1be75495c41b765344fd03c",
                "7b1abfd750a2cacaea71d6a56ecfb83cb7de560b",
            ]
            .contains(&rev.as_str())
            {
                add(
                    body,
                    &format!("{base}/{rev}/LICENSE.md"),
                    &text(&docs.join("objc2-LICENSE.md"))?,
                );
            } else {
                ensure!(
                    [
                        original,
                        "5237cbf081d04ef75a1f6a207b4018e7c1ae7438",
                        "e282618be4c3a3b9542957e0c8540e9588472ce8"
                    ]
                    .contains(&rev.as_str()),
                    "Refresh objc2 notice for {name} {rev}"
                );
            }
            add(body, &format!("{base}/{original}/LICENSE.txt"), &mit);
        }
        return Ok(());
    }
    if matches!(name, "gl_generator" | "khronos_api") {
        add(
            body,
            "gl-rs",
            "Copyright 2015 Brendan Zabarauskas and the gl-rs developers",
        );
        add(body, "Apache-2.0", &common.apache);
        if name == "khronos_api" {
            for rel in ["api/xml/gl.xml", "api/xml/wgl.xml", "api_egl/api/egl.xml"] {
                let content = text(&dir.join(rel))?;
                let comment = [("<comment>", "</comment>"), ("<!--", "-->")]
                    .into_iter()
                    .filter_map(|(a, b)| {
                        let (prefix, rest) = content.split_once(a)?;
                        let (note, _) = rest.split_once(b)?;
                        Some((prefix.len(), note.trim()))
                    })
                    .min()
                    .context("Missing Khronos notice")?
                    .1;
                add(body, rel, comment);
            }
        }
        return Ok(());
    }
    if name == "clipboard-win" {
        add(
            body,
            "Boost Software License",
            common.boost.as_deref().context("Missing Boost license")?,
        );
        return Ok(());
    }
    for path in paths(dir)? {
        let label = path.file_name().unwrap().to_string_lossy();
        let lower = label.to_lowercase();
        if !path.is_file()
            || ![
                "license",
                "licence",
                "copyright",
                "notice",
                "notices",
                "copying",
                "third-party",
                "third_party",
                "thirdparty",
            ]
            .iter()
            .any(|p| {
                lower
                    .strip_prefix(p)
                    .is_some_and(|r| !r.starts_with(char::is_alphanumeric))
            })
        {
            continue;
        }
        if [
            ("apache", "Apache-2.0"),
            ("boost", "BSL-1.0"),
            ("zlib", "Zlib"),
            ("bsd", "BSD"),
            ("gpl", "GPL"),
        ]
        .iter()
        .any(|(hint, id)| lower.contains(hint) && !license.contains(id))
        {
            continue;
        }
        add(body, &label, &text(&path)?);
    }
    if name == "tracing-core" {
        add(
            body,
            "src/spin/LICENSE",
            &text(&dir.join("src/spin/LICENSE"))?,
        )
    }
    Ok(())
}

fn validate(body: &str, selected: &str) -> Result<()> {
    let check = body
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    for license in selected.split(" AND ") {
        let marker = match license {
            "MIT" => "permission is hereby granted",
            "Apache-2.0" => "apache license",
            "CC0-1.0" => "cc0 1.0",
            "BSD-3-Clause" => "redistribution and use",
            "Zlib" => "altered source versions",
            "Unicode-3.0" => "unicode license v3",
            "CDLA-Permissive-2.0" => "community data license agreement",
            "ISC" => "permission to use",
            "BSL-1.0" => "boost software license",
            "OFL-1.1" => "sil open font license",
            "Ubuntu-font-1.0" => "ubuntu font licence version 1.0",
            "MPL-2.0" => "mozilla public license version 2.0",
            id => bail!("Review unknown license {id}"),
        };
        ensure!(check.contains(marker), "Missing {license} notice");
    }
    Ok(())
}
pub fn generate(target: &str) -> Result<String> {
    let metadata: Value = serde_json::from_str(&output(&[
        "metadata",
        "--format-version",
        "1",
        "--filter-platform",
        target,
    ])?)?;
    let tree = output(&[
        "tree",
        "-p",
        "trellis",
        "-p",
        "hubd",
        "-p",
        "xtask",
        "--target",
        target,
        "--edges",
        "normal,build",
        "--prefix",
        "none",
        "--format",
        "{p}",
    ])?;
    let mut required = BTreeSet::new();
    for row in tree.lines().filter(|line| !line.trim().is_empty()) {
        let mut words = row.split_whitespace();
        let name = words.next().context("Invalid package")?;
        let version = words
            .next()
            .and_then(|s| s.strip_prefix('v'))
            .context("Invalid version")?;
        ensure!(
            !matches!(
                name,
                "wry" | "webview2-com" | "webview2-com-sys" | "cc" | "cmake"
            ),
            "Unexpected native build dependency {name}"
        );
        required.insert((name, version));
    }
    let mut packages = BTreeMap::new();
    for p in metadata["packages"]
        .as_array()
        .context("Missing package list")?
    {
        let key = (p["name"].as_str().unwrap(), p["version"].as_str().unwrap());
        if required.remove(&key) && !p["source"].is_null() {
            let path = Path::new(p["manifest_path"].as_str().unwrap())
                .parent()
                .unwrap();
            packages.insert(
                key,
                (
                    p["license"].as_str().context("Missing package license")?,
                    path,
                ),
            );
        }
    }
    ensure!(
        required.is_empty(),
        "Unmatched Cargo packages: {required:?}"
    );
    let standard = |key: &str| {
        packages
            .iter()
            .find(|((name, _), _)| *name == key)
            .map(|(_, (_, p))| text(&p.join("LICENSE")))
            .transpose()
    };
    let common = Licenses {
        apache: standard("winit")?.context("Missing Apache license")?,
        boost: standard("error-code")?,
    };
    let mut body=format!("Trellis | Third-party licenses and notices\nTarget: {target}\nCargo: {} packages (desktop, Hub, packaging and build dependencies)\n\nSQLite is provided by the operating system.\nNames and marks belong to their respective owners. No endorsement is implied.\n",packages.len());
    for (file, family) in [("Inter", "Inter"), ("NotoSansSC", "Noto Sans SC")] {
        let notice = text(&root().join(format!("crates/desk/fonts/{file}-OFL.txt")))?;
        validate(&notice, "OFL-1.1").with_context(|| format!("Check {family}"))?;
        add(
            &mut body,
            &format!("Embedded font  {family}  OFL-1.1"),
            &notice,
        );
    }
    for ((name, version), (expression, path)) in packages {
        let license = selected(expression);
        let mut section =
            format!("Cargo  {name}  {version}\nDeclared: {expression}\nSelected: {license}");
        if license == "MPL-2.0" {
            section.push_str(&format!(
                "\nUnmodified source: https://crates.io/api/v1/crates/{name}/{version}/download"
            ));
        }
        collect(name, path, &license, &common, &mut section)
            .with_context(|| format!("Check {name} {version}"))?;
        validate(&section, &license).with_context(|| format!("Check {name} {version}"))?;
        body.push_str(&format!("\n{}\n\n{section}\n", "=".repeat(74)));
    }
    Ok(body)
}
