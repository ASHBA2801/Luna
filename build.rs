fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
    {
        visual_styles("luna-browser");
        println!("cargo:rerun-if-env-changed=LUNA_WINDOWS_RESOURCE");
        if let Some(path) = std::env::var_os("LUNA_WINDOWS_RESOURCE") {
            let path = std::path::PathBuf::from(path);
            println!("cargo:rerun-if-changed={}", path.display());
            println!("cargo:rustc-link-arg-bin=luna-browser={}", path.display());
        }
        if std::env::var_os("CARGO_FEATURE_FIXTURE_UI").is_some() {
            visual_styles("luna-ui");
        }
    }
}

fn visual_styles(binary: &str) {
    println!("cargo:rustc-link-arg-bin={binary}=/MANIFEST:EMBED");
    println!(
        "cargo:rustc-link-arg-bin={binary}=/MANIFESTDEPENDENCY:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'"
    );
}
