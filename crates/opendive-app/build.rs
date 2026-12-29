use std::path::PathBuf;

fn main() {
    // Windows gives the main thread 1 MB. Building the window's first view needs more than that in a
    // debug build, so reserve what Linux and macOS give. Only used pages take memory.
    let target = |name: &str| std::env::var(name).unwrap_or_default();
    if target("CARGO_CFG_TARGET_OS") == "windows" {
        let arg = if target("CARGO_CFG_TARGET_ENV") == "msvc" { "/STACK:8388608" } else { "-Wl,--stack,8388608" };
        println!("cargo:rustc-link-arg-bins={arg}");
    }
    let source = "../../assets/logo.png";
    println!("cargo:rerun-if-changed={source}");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let logo = image::open(source).unwrap().thumbnail(256, 256).into_rgba8();
    std::fs::write(out.join("logo.rgba"), logo.as_raw()).unwrap();
    #[cfg(windows)]
    windows_resources(&logo, &out);
}

#[cfg(windows)]
fn windows_resources(logo: &image::RgbaImage, out: &std::path::Path) {
    let ico = out.join("opendive.ico");
    logo.save(&ico).unwrap();
    winresource::WindowsResource::new()
        .set_icon(ico.to_str().unwrap())
        .set("ProductName", "OpenDive")
        .set("FileDescription", "OpenDive")
        .compile().unwrap();
}
