const ICON: &str = "res/clawdcord.ico";
const WINDOWS: &str = "windows";

fn main() {
    println!("cargo:rerun-if-changed={ICON}");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok(WINDOWS) {
        return;
    }
    let mut resource = winresource::WindowsResource::new();
    resource
        .set_icon(ICON)
        .set("FileDescription", "clawdcord")
        .set("ProductName", "clawdcord")
        .set("LegalCopyright", "MIT License");
    if let Err(error) = resource.compile() {
        panic!("cannot embed the icon: {error}");
    }
}
