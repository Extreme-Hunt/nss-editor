//! The exe's icon and the details Explorer shows.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        windows_resources();
    }
}

#[cfg(windows)]
fn windows_resources() {
    winresource::WindowsResource::new()
        .set_icon("assets/icon.ico")
        .set("ProductName", "NSS Editor")
        .set("FileDescription", "NSS Editor")
        .set("CompanyName", "NSS Editor contributors")
        .set(
            "LegalCopyright",
            "Copyright (c) 2026 Extreme-Hunt and NSS Editor contributors",
        )
        .set("OriginalFilename", "nss-editor.exe")
        .compile()
        .expect("windres and ar, from MinGW-w64, are on PATH and compile the resources");
}
