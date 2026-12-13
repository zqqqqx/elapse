//! Windows: the starter shows the app icon (taskbar pins and shortcuts point to it).
fn main() {
    println!("cargo:rerun-if-changed=../../assets/elapse.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../assets/elapse.ico");
        res.set("ProductName", "Elapse");
        res.set("FileDescription", "Elapse video editor (starter)");
        res.set("LegalCopyright", "MPL-2.0");
        if let Err(e) = res.compile() {
            println!("cargo:warning=icon not embedded: {e}");
        }
    }
}
