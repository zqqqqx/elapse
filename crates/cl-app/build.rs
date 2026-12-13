//! Windows: embed the app icon and version info in elapse.exe.
fn main() {
    println!("cargo:rerun-if-changed=../../assets/elapse.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../assets/elapse.ico");
        res.set("ProductName", "Elapse");
        res.set("FileDescription", "Elapse video editor");
        res.set("LegalCopyright", "MPL-2.0");
        if let Err(e) = res.compile() {
            // Without a resource compiler, still build, just without the icon
            println!("cargo:warning=icon not embedded: {e}");
        }
    }
}
