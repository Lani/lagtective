//! Puts the icon and version details into the Windows program file.

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=assets/icon/lagtective.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut resource = winresource::WindowsResource::new();
    resource
        .set_icon("assets/icon/lagtective.ico")
        .set("ProductName", "Lagtective")
        .set("FileDescription", "Lagtective")
        .set("OriginalFilename", "lagtective.exe")
        .set("CompanyName", "Niklas Lagergren")
        .set(
            "LegalCopyright",
            "Copyright © 2026 Niklas Lagergren. GNU AGPL 3.0.",
        );
    if let Err(e) = resource.compile() {
        panic!("could not add the version details: {e}");
    }
}
