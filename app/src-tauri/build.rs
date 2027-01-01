fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rerun-if-changed=src/safari.m");
        cc::Build::new()
            .file("src/safari.m")
            .flag("-fobjc-arc")
            .flag("-fblocks")
            .compile("prism_safari");
        println!("cargo:rustc-link-lib=framework=SafariServices");
        println!("cargo:rustc-link-lib=framework=Foundation");
    }
    tauri_build::build()
}
