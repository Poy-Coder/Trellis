//! Build the standard Windows .res records directly. Both LINK and LLVM's
//! Windows linker accept these, including on machines without the Windows SDK.
fn main() {
    println!("cargo:rerun-if-changed=icon.png");
    println!("cargo:rerun-if-changed=icon-small.png");
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_icon();
    }
}

#[cfg(windows)]
fn embed_icon() {
    use image::{imageops::FilterType, ImageFormat};
    use std::{env, fs, io::Cursor, path::PathBuf};

    // A numeric resource identifier is represented by 0xffff and a WORD.
    fn resource(out: &mut Vec<u8>, kind: u16, id: u16, data: &[u8]) {
        out.extend((data.len() as u32).to_le_bytes());
        out.extend(32u32.to_le_bytes());
        for field in [0xffff, kind, 0xffff, id] {
            out.extend(field.to_le_bytes());
        }
        out.extend(0u32.to_le_bytes());
        out.extend(if kind == 0 { 0u16 } else { 0x1030u16 }.to_le_bytes());
        out.extend([0; 10]); // neutral language, version and characteristics
        out.extend(data);
        out.resize(out.len().next_multiple_of(4), 0);
    }

    const SIZES: [u32; 9] = [16, 20, 24, 32, 40, 48, 64, 128, 256];
    let original = image::open("icon.png")
        .expect("read desktop icon")
        .into_rgba8();
    let small = image::open("icon-small.png")
        .expect("read small desktop icon")
        .into_rgba8();
    let mut res = Vec::new();
    resource(&mut res, 0, 0, &[]); // .res signature
    let mut group = vec![0, 0, 1, 0];
    group.extend((SIZES.len() as u16).to_le_bytes());
    for (i, size) in SIZES.into_iter().enumerate() {
        let id = (i + 1) as u16;
        let source = if size <= 32 { &small } else { &original };
        let icon = image::imageops::resize(source, size, size, FilterType::Lanczos3);
        let mut png = Cursor::new(Vec::new());
        icon.write_to(&mut png, ImageFormat::Png)
            .expect("encode desktop icon");
        let data = png.into_inner();
        resource(&mut res, 3, id, &data); // RT_ICON
        group.extend([size as u8, size as u8, 0, 0]); // 0 encodes 256
        group.extend(1u16.to_le_bytes());
        group.extend(32u16.to_le_bytes());
        group.extend((data.len() as u32).to_le_bytes());
        group.extend(id.to_le_bytes());
    }
    resource(&mut res, 14, 1, &group); // RT_GROUP_ICON
    let dir = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let file = dir.join("trellis.res");
    fs::write(&file, res).expect("write desktop icon");
    let input = if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu")
        && env::var("CARGO_CFG_TARGET_ABI").as_deref() != Ok("llvm")
    {
        let obj = dir.join("trellis-icon.o");
        let status = std::process::Command::new("windres")
            .args(["-J", "res", "-O", "coff"])
            .arg(&file)
            .arg(&obj)
            .status()
            .expect("run MinGW windres");
        assert!(status.success(), "convert desktop icon");
        obj
    } else {
        file
    };
    println!("cargo:rustc-link-arg-bin=trellis={}", input.display());
}
