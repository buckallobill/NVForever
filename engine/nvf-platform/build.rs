//! The manifest this crate's own test programs need on Windows (#10990). `rfd`'s message dialogs
//! (`common-controls-v6`) import `TaskDialogIndirect`, which only version 6 of Common Controls
//! has, and Windows loads that version only for a program whose manifest asks for it; without
//! one the program ends with 0xC0000139 before its first test. The game's executable has its
//! manifest from nvforever's build.rs: these link arguments reach only what Cargo links for
//! this package (its tests), never a program that depends on it.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let target = |name: &str| std::env::var(name).unwrap_or_default();
    if target("CARGO_CFG_TARGET_OS") == "windows" && target("CARGO_CFG_TARGET_ENV") == "msvc" {
        println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg=/MANIFESTDEPENDENCY:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'"
        );
    }
}
