//! rusqlite links to "sqlite3". Windows exposes that ABI in winsqlite3.dll.
//! Ask Rust's own linker for an import library containing only the symbols
//! used by our bindings. No DLL, C compiler or downloaded SDK is required.
use std::{env, fs, path::PathBuf, process::Command};

pub fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let machine = match env::var("CARGO_CFG_TARGET_ARCH").unwrap().as_str() {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        _ => panic!("unsupported target for Windows system SQLite"),
    };
    let dir = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let mut exports = String::from("LIBRARY winsqlite3.dll\nEXPORTS\n");
    for name in "
        bind_blob64 bind_double bind_int64 bind_null bind_parameter_count
        bind_parameter_index bind_parameter_name bind_text64 bind_zeroblob bind_zeroblob64
        busy_handler busy_timeout changes changes64 malloc64 clear_bindings close column_blob
        column_bytes column_count column_double column_int64 column_name
        column_text column_type db_config db_filename db_handle db_readonly
        db_release_memory errcode errmsg error_offset errstr expanded_sql
        extended_errcode extended_result_codes finalize free get_autocommit
        interrupt last_insert_rowid libversion libversion_number mutex_alloc
        mutex_free next_stmt open_v2 prepare_v2 prepare_v3 reset sql step
        stmt_busy stmt_readonly stmt_status threadsafe total_changes64
        auto_extension cancel_auto_extension db_cacheflush db_name
        is_interrupted keyword_check reset_auto_extension
        str_append str_errcode str_finish str_length str_new table_column_metadata
    "
    .split_whitespace()
    {
        exports.push_str(&format!("sqlite3_{name}\n"));
    }
    fs::write(dir.join("winsqlite3.def"), exports).unwrap();
    let rustc = Command::new(env::var_os("RUSTC").unwrap())
        .args(["--print", "sysroot"])
        .output()
        .unwrap();
    assert!(rustc.status.success(), "missing Rust toolchain");
    let linker = PathBuf::from(String::from_utf8(rustc.stdout).unwrap().trim())
        .join("lib/rustlib")
        .join(env::var_os("HOST").unwrap())
        .join("bin")
        .join(format!("rust-lld{}", env::consts::EXE_SUFFIX));
    let lib = if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        "sqlite3.lib"
    } else {
        "libsqlite3.a"
    };
    let status = Command::new(linker)
        .current_dir(&dir)
        .args(["-flavor", "link", "/lib", "/def:winsqlite3.def"])
        .arg(format!("/machine:{machine}"))
        .arg(format!("/out:{lib}"))
        .status()
        .expect("rust-lld");
    assert!(status.success(), "failed to link Windows SQLite");
    println!("cargo:rustc-link-search=native={}", dir.display());
}
