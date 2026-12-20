//! Windows: put the program icon (assets/icon.ico) and version details into the .exe.
fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=Cargo.toml");
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("ProductName", "openTracksDSP 4x4");
        res.set("FileDescription", "openTracksDSP 4x4 - open controller for the t.racks DSP 4x4 Mini");
        if let Err(e) = res.compile() {
            // without the resource compiler the program still builds, only without its icon
            println!("cargo:warning=the program icon could not be added: {e}");
        }
    }
}
