// On Windows, put the icon and version details into magic-mirror.exe (Explorer, the taskbar,
// Start menu and file associations use them).
fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("ProductName", "Magic Mirror");
        res.set("FileDescription", "Magic Mirror");
        res.set("CompanyName", "Tim Kim");
        res.set("LegalCopyright", "MIT licence");
        if let Err(e) = res.compile() {
            println!("cargo:warning=couldn't embed the Windows icon: {e}");
        }
    }
}
