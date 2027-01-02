#[cfg(windows)]
#[path = "../crates/desk/src/windows_icon.rs"]
mod windows_icon;

#[path = "../crates/local/build.rs"]
mod system_sqlite;

fn main() {
    println!("cargo:rerun-if-changed=../crates/local/build.rs");
    system_sqlite::main();
    let desk = std::path::Path::new("../crates/desk");
    println!("cargo:rerun-if-changed=../crates/desk/Cargo.toml");
    let manifest = std::fs::read_to_string(desk.join("Cargo.toml")).unwrap();
    let version = manifest
        .lines()
        .find_map(|line| line.strip_prefix("version = "))
        .unwrap()
        .trim_matches('"');
    assert!(
        version.split('.').count() == 3 && version.split('.').all(|v| v.parse::<u32>().is_ok())
    );
    println!("cargo:rustc-env=TRELLIS_VERSION={version}");
    println!(
        "cargo:rustc-env=TRELLIS_TARGET={}",
        std::env::var("TARGET").unwrap()
    );
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        windows_icon::embed_icon(desk, "trellis-setup");
    }
}
