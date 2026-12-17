//! macOS 앱 아이콘(.icns)용 아이콘 세트를 만든다 (packaging/macos/bundle.sh 가 부름).
//!   cargo run --example iconset -- <폴더.iconset>

use std::path::PathBuf;

const SIZES: [(&str, u32); 10] = [
    ("icon_16x16", 16),
    ("icon_16x16@2x", 32),
    ("icon_32x32", 32),
    ("icon_32x32@2x", 64),
    ("icon_128x128", 128),
    ("icon_128x128@2x", 256),
    ("icon_256x256", 256),
    ("icon_256x256@2x", 512),
    ("icon_512x512", 512),
    ("icon_512x512@2x", 1024),
];

fn main() {
    let dir = PathBuf::from(std::env::args().nth(1).expect("출력 폴더를 주세요"));
    std::fs::create_dir_all(&dir).expect("폴더 만들기");
    for (name, size) in SIZES {
        let bgra = texter::core::icon::render(size);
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
        let file = std::fs::File::create(dir.join(format!("{name}.png"))).expect("파일 만들기");
        let mut enc = png::Encoder::new(std::io::BufWriter::new(file), size, size);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().expect("PNG 헤더");
        w.write_image_data(&rgba).expect("PNG 데이터");
    }
}
