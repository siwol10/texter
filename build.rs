//! Windows(MSVC) 빌드: 매니페스트를 exe 에 넣는다 (packaging/windows/texter.exe.manifest).

use std::env;
use std::path::Path;

fn main() {
    println!("cargo:rerun-if-changed=packaging/windows/texter.exe.manifest");
    let os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if os == "windows" && target_env == "msvc" {
        let dir = env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR");
        let manifest = Path::new(&dir).join("packaging/windows/texter.exe.manifest");
        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}",
            manifest.display()
        );
    }
}
