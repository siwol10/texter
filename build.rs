//! macOS 빌드: Objective-C 계층(src/platform/macos/app.m)을 컴파일해 링크한다.
//!
//! Windows 빌드에서 exe 에 넣는 것:
//! - 매니페스트 (packaging/windows/texter.exe.manifest): 공용 컨트롤 6, 모니터별 DPI
//! - 아이콘: 앱이 트레이에 쓰는 것과 같은 임시 노란 아이콘 (src/core/icon.rs 로 그림, 결정 #26)
//! - 버전 정보: 작업 관리자 · 파일 속성에 "texter" 로 보이게

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

#[allow(dead_code)]
#[path = "src/core/icon.rs"]
mod icon;

/// .ico 에 넣을 크기들 (Windows 탐색기 · 작업 표시줄 · 속성 창).
const ICON_SIZES: [u32; 8] = [16, 20, 24, 32, 40, 48, 64, 256];

fn main() {
    println!("cargo:rerun-if-changed=packaging/windows/texter.exe.manifest");
    println!("cargo:rerun-if-changed=src/core/icon.rs");
    println!("cargo:rerun-if-changed=src/platform/macos/app.m");
    println!("cargo:rerun-if-changed=src/platform/macos/texter_core.h");
    let os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if os == "macos" {
        build_macos();
        return;
    }
    if os != "windows" || target_env != "msvc" {
        return;
    }

    let dir = env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR");
    let manifest = Path::new(&dir).join("packaging/windows/texter.exe.manifest");
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!(
        "cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}",
        manifest.display()
    );

    let ico = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR")).join("texter.ico");
    fs::write(&ico, build_ico()).expect("아이콘 파일 쓰기");
    let mut res = winresource::WindowsResource::new();
    res.set_icon(ico.to_str().expect("아이콘 경로"))
        .set("FileDescription", "texter")
        .set("ProductName", "texter")
        .set("CompanyName", "siwol10")
        .set("LegalCopyright", "siwol10")
        .set_language(0x0412); // 한국어
    res.compile().expect("Windows 리소스 컴파일");
}

fn build_macos() {
    cc::Build::new()
        .file("src/platform/macos/app.m")
        .flag("-fobjc-arc")
        .flag("-fmodules")
        .flag("-Wno-deprecated-declarations") // activateIgnoringOtherApps: (macOS 14 에서 바뀜, 13 지원 위해 유지)
        .compile("texter_mac");
    for fw in [
        "AppKit",
        "Foundation",
        "QuartzCore",
        "CoreGraphics",
        "ApplicationServices",
        "UniformTypeIdentifiers",
    ] {
        println!("cargo:rustc-link-lib=framework={fw}");
    }
}

/// 크기별 PNG 를 담은 .ico 파일.
fn build_ico() -> Vec<u8> {
    let images: Vec<(u32, Vec<u8>)> = ICON_SIZES.iter().map(|&s| (s, png_of(s))).collect();
    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_le_bytes()); // 예약
    out.extend_from_slice(&1u16.to_le_bytes()); // 1 = 아이콘
    out.extend_from_slice(&(images.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * images.len() as u32;
    for (size, png) in &images {
        let side = if *size >= 256 { 0 } else { *size as u8 };
        out.extend_from_slice(&[side, side, 0, 0]);
        out.extend_from_slice(&1u16.to_le_bytes()); // 색 평면
        out.extend_from_slice(&32u16.to_le_bytes()); // 비트 수
        out.extend_from_slice(&(png.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += png.len() as u32;
    }
    for (_, png) in images {
        out.extend_from_slice(&png);
    }
    out
}

/// 프리멀티플라이드 BGRA → 일반 알파 RGBA PNG.
fn png_of(size: u32) -> Vec<u8> {
    let bgra = icon::render(size);
    let mut rgba = Vec::with_capacity(bgra.len());
    for p in bgra.chunks_exact(4) {
        let a = u32::from(p[3]);
        let un = |c: u8| {
            (u32::from(c) * 255 + a / 2)
                .checked_div(a)
                .map_or(0, |v| v.min(255) as u8)
        };
        rgba.extend_from_slice(&[un(p[2]), un(p[1]), un(p[0]), p[3]]);
    }
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, size, size);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().expect("PNG 헤더");
        w.write_image_data(&rgba).expect("PNG 데이터");
    }
    out
}
