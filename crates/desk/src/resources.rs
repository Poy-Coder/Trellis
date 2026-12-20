#[cfg(windows)]
mod windows_icon;

fn main() {
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        windows_icon::embed_icon(std::path::Path::new("."), "trellis");
    }
}
