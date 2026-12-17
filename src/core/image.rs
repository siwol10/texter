//! 애니메이션 이미지 불러오기 (PLAN.md §5.4).
//!
//! - 지원 형식: GIF · APNG · 애니메이션 WebP (정지 PNG/WebP/GIF 도 열리지만 프레임 1개)
//! - 프레임을 하나씩 디코딩하면서 바로 표시 크기로 줄인다. 원본 크기의 프레임 전체를
//!   메모리에 쌓지 않으므로 큰 파일도 최대 원본 프레임 1장 분량만 더 쓴다.
//! - 결과는 프리멀티플라이드 BGRA (Windows `UpdateLayeredWindow`, macOS `CGImage` 둘 다 그대로 사용).
//! - 크기를 바꿀 때는 파일을 다시 디코딩한다 (원본 프레임을 들고 있지 않기 위해).

use std::io::Cursor;
use std::time::Duration;

use image::codecs::gif::GifDecoder;
use image::codecs::png::PngDecoder;
use image::codecs::webp::WebPDecoder;
use image::imageops::{self, FilterType};
use image::{AnimationDecoder, DynamicImage, ImageFormat, RgbaImage};

/// 처음 고른 캐릭터가 이보다 크면 이 크기에 맞춰 시작한다 (결정 #28).
pub const INITIAL_MAX_SIDE: u32 = 256;
/// 표시 크기 상한 (논리 픽셀, 긴 변 기준).
pub const MAX_DISPLAY_SIDE: u32 = 1024;
/// 프레임 데이터가 이보다 크면 설정 창에서 경고한다.
pub const WARN_BYTES: u64 = 64 * 1024 * 1024;
/// 프레임 데이터 절대 상한. 넘으면 그리지 않고 오류로 돌려준다 (메모리가 바닥나 앱이 꺼지는 것 방지).
pub const MAX_BYTES: u64 = 1024 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Gif,
    Png,
    WebP,
}

impl Format {
    /// 복사해 둘 파일의 확장자.
    pub fn extension(self) -> &'static str {
        match self {
            Format::Gif => "gif",
            Format::Png => "png",
            Format::WebP => "webp",
        }
    }
}

/// 파일을 렌더링하기 전에 알아보는 정보.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Info {
    pub width: u32,
    pub height: u32,
    pub frames: usize,
    pub format: Format,
}

impl Info {
    /// 크기 `scale_percent` 로 렌더링했을 때 프레임 데이터 크기 (바이트).
    pub fn bytes_at(&self, scale_percent: u32) -> u64 {
        let (w, h) = display_size(self.width, self.height, scale_percent, 1.0);
        frame_bytes(w, h, self.frames)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    /// 프리멀티플라이드 BGRA, 위에서 아래 순서, 한 줄 = `width * 4` 바이트.
    pub pixels: Vec<u8>,
    pub delay: Duration,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Animation {
    pub width: u32,
    pub height: u32,
    pub frames: Vec<Frame>,
}

impl Animation {
    pub fn delays(&self) -> Vec<Duration> {
        self.frames.iter().map(|f| f.delay).collect()
    }

    pub fn byte_size(&self) -> u64 {
        frame_bytes(self.width, self.height, self.frames.len())
    }

    /// (x, y) 픽셀의 알파값. macOS 에서 투명 영역 클릭 통과 판정에 쓴다.
    pub fn alpha_at(&self, frame: usize, x: u32, y: u32) -> u8 {
        if x >= self.width || y >= self.height {
            return 0;
        }
        self.frames
            .get(frame)
            .map_or(0, |f| f.pixels[((y * self.width + x) * 4 + 3) as usize])
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadError {
    /// 지원하지 않는 형식 (JPEG 등) 이거나 이미지가 아님.
    Unsupported,
    /// 지원 형식이지만 읽다가 실패 (손상된 파일).
    Corrupt(String),
    /// 프레임이 하나도 없음.
    Empty,
    /// 프레임 데이터가 [`MAX_BYTES`] 를 넘음.
    TooLarge,
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LoadError::Unsupported => write!(f, "지원하지 않는 형식"),
            LoadError::Corrupt(e) => write!(f, "손상된 파일: {e}"),
            LoadError::Empty => write!(f, "프레임이 없음"),
            LoadError::TooLarge => write!(f, "너무 큼 (프레임 데이터가 1GB를 넘음)"),
        }
    }
}

impl std::error::Error for LoadError {}

/// 파일 형식 판별.
pub fn detect(bytes: &[u8]) -> Result<Format, LoadError> {
    match image::guess_format(bytes) {
        Ok(ImageFormat::Gif) => Ok(Format::Gif),
        Ok(ImageFormat::Png) => Ok(Format::Png),
        Ok(ImageFormat::WebP) => Ok(Format::WebP),
        _ => Err(LoadError::Unsupported),
    }
}

/// 크기와 프레임 수를 알아본다 (프레임을 디코딩하되 저장하지 않음).
pub fn probe(bytes: &[u8]) -> Result<Info, LoadError> {
    let format = detect(bytes)?;
    let mut width = 0;
    let mut height = 0;
    let mut frames = 0;
    for_each_frame(bytes, format, &mut |img, _| {
        width = width.max(img.width());
        height = height.max(img.height());
        frames += 1;
        Ok(())
    })?;
    if frames == 0 {
        return Err(LoadError::Empty);
    }
    Ok(Info {
        width,
        height,
        frames,
        format,
    })
}

/// 모든 프레임을 `width` × `height` 로 렌더링한다.
pub fn render(bytes: &[u8], width: u32, height: u32) -> Result<Animation, LoadError> {
    let format = detect(bytes)?;
    let (width, height) = (width.max(1), height.max(1));
    let mut frames = Vec::new();
    let per_frame = frame_bytes(width, height, 1);
    for_each_frame(bytes, format, &mut |img, delay| {
        if per_frame * (frames.len() as u64 + 1) > MAX_BYTES {
            return Err(LoadError::TooLarge);
        }
        frames.push(Frame {
            pixels: to_display_pixels(img, width, height),
            delay,
        });
        Ok(())
    })?;
    if frames.is_empty() {
        return Err(LoadError::Empty);
    }
    Ok(Animation {
        width,
        height,
        frames,
    })
}

/// 원본 크기와 배율(%), 화면 배율(DPI/96)로 실제 픽셀 크기를 구한다.
/// 긴 변은 [`MAX_DISPLAY_SIDE`] × 화면 배율을 넘지 않는다.
pub fn display_size(width: u32, height: u32, scale_percent: u32, dpi_scale: f64) -> (u32, u32) {
    let s = f64::from(scale_percent) / 100.0;
    let (mut w, mut h) = (f64::from(width) * s, f64::from(height) * s);
    let long = w.max(h);
    let cap = f64::from(MAX_DISPLAY_SIDE);
    if long > cap {
        w *= cap / long;
        h *= cap / long;
    }
    let px = |v: f64| ((v * dpi_scale).round() as u32).max(1);
    (px(w), px(h))
}

/// 처음 고른 캐릭터의 시작 배율 (%): 긴 변이 256px 를 넘으면 256px 에 맞춘다.
pub fn initial_scale_percent(width: u32, height: u32) -> u32 {
    let long = width.max(height).max(1);
    if long <= INITIAL_MAX_SIDE {
        100
    } else {
        (INITIAL_MAX_SIDE * 100 / long).max(super::config::SCALE_MIN)
    }
}

pub fn frame_bytes(width: u32, height: u32, frames: usize) -> u64 {
    u64::from(width) * u64::from(height) * 4 * frames as u64
}

type FrameFn<'f> = dyn FnMut(RgbaImage, Duration) -> Result<(), LoadError> + 'f;

/// 프레임을 하나씩 디코딩해 `f` 에 넘긴다 (합성 완료된 캔버스 크기 프레임).
fn for_each_frame(bytes: &[u8], format: Format, f: &mut FrameFn<'_>) -> Result<(), LoadError> {
    let corrupt = |e: image::ImageError| LoadError::Corrupt(e.to_string());
    let cursor = || Cursor::new(bytes);
    let still = |img: DynamicImage, f: &mut FrameFn<'_>| f(img.into_rgba8(), Duration::ZERO);

    let frames: image::Frames<'_> = match format {
        Format::Gif => GifDecoder::new(cursor()).map_err(corrupt)?.into_frames(),
        Format::Png => {
            let dec = PngDecoder::new(cursor()).map_err(corrupt)?;
            if dec.is_apng().map_err(corrupt)? {
                dec.apng().map_err(corrupt)?.into_frames()
            } else {
                return still(DynamicImage::from_decoder(dec).map_err(corrupt)?, f);
            }
        }
        Format::WebP => {
            let dec = WebPDecoder::new(cursor()).map_err(corrupt)?;
            if dec.has_animation() {
                dec.into_frames()
            } else {
                return still(DynamicImage::from_decoder(dec).map_err(corrupt)?, f);
            }
        }
    };
    for frame in frames {
        let frame = frame.map_err(corrupt)?;
        let (num, den) = frame.delay().numer_denom_ms();
        let delay = Duration::from_micros(u64::from(num) * 1000 / u64::from(den.max(1)));
        f(frame.into_buffer(), delay)?;
    }
    Ok(())
}

/// RGBA(스트레이트 알파) → 크기 조정 → 프리멀티플라이드 BGRA.
fn to_display_pixels(mut img: RgbaImage, width: u32, height: u32) -> Vec<u8> {
    // 투명한 픽셀의 색이 가장자리로 번지지 않도록 프리멀티플라이 후 리사이즈한다.
    for p in img.pixels_mut() {
        let a = u16::from(p[3]);
        for c in &mut p.0[..3] {
            *c = ((u16::from(*c) * a + 127) / 255) as u8;
        }
    }
    let img = if (img.width(), img.height()) == (width, height) {
        img
    } else {
        let up = width > img.width() || height > img.height();
        let filter = if up {
            FilterType::CatmullRom
        } else {
            FilterType::Lanczos3
        };
        imageops::resize(&img, width, height, filter)
    };
    let mut out = img.into_raw();
    for px in out.chunks_exact_mut(4) {
        let a = px[3];
        // 리사이즈 필터의 오버슈트로 색이 알파를 넘지 않게
        let (r, g, b) = (px[0].min(a), px[1].min(a), px[2].min(a));
        px[0] = b;
        px[1] = g;
        px[2] = r;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    const RED: Rgba<u8> = Rgba([255, 0, 0, 255]);
    const GREEN: Rgba<u8> = Rgba([0, 255, 0, 255]);
    const HALF_RED: Rgba<u8> = Rgba([255, 0, 0, 128]);
    const CLEAR: Rgba<u8> = Rgba([0, 0, 0, 0]);

    fn solid(w: u32, h: u32, c: Rgba<u8>) -> RgbaImage {
        RgbaImage::from_pixel(w, h, c)
    }

    /// 프레임마다 (0,0) 은 투명, 나머지는 주어진 색인 GIF.
    fn gif(colors: &[Rgba<u8>], delays_ms: &[u32]) -> Vec<u8> {
        use image::codecs::gif::{GifEncoder, Repeat};
        let mut out = Vec::new();
        {
            let mut enc = GifEncoder::new(&mut out);
            enc.set_repeat(Repeat::Infinite).unwrap();
            for (c, d) in colors.iter().zip(delays_ms) {
                let mut img = solid(4, 4, *c);
                img.put_pixel(0, 0, CLEAR);
                let delay = image::Delay::from_numer_denom_ms(*d, 1);
                enc.encode_frame(image::Frame::from_parts(img, 0, 0, delay))
                    .unwrap();
            }
        }
        out
    }

    fn apng(frames: &[RgbaImage], delay_ms: u16) -> Vec<u8> {
        let (w, h) = frames[0].dimensions();
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, w, h);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            enc.set_animated(frames.len() as u32, 0).unwrap();
            enc.set_frame_delay(delay_ms, 1000).unwrap();
            let mut writer = enc.write_header().unwrap();
            for f in frames {
                writer.write_image_data(f.as_raw()).unwrap();
            }
            writer.finish().unwrap();
        }
        out
    }

    fn still_png(img: &RgbaImage) -> Vec<u8> {
        let mut out = Vec::new();
        DynamicImage::ImageRgba8(img.clone())
            .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
            .unwrap();
        out
    }

    /// 무손실 정지 WebP 를 ANMF 청크로 감싸 애니메이션 WebP 를 만든다.
    fn animated_webp(frames: &[RgbaImage], delay_ms: u32) -> Vec<u8> {
        fn chunk(id: &[u8; 4], data: &[u8]) -> Vec<u8> {
            let mut c = id.to_vec();
            c.extend_from_slice(&(data.len() as u32).to_le_bytes());
            c.extend_from_slice(data);
            if data.len() % 2 == 1 {
                c.push(0);
            }
            c
        }
        fn u24(v: u32) -> [u8; 3] {
            let b = v.to_le_bytes();
            [b[0], b[1], b[2]]
        }
        let (w, h) = frames[0].dimensions();
        let mut vp8x = vec![0x10 | 0x02, 0, 0, 0]; // 알파 + 애니메이션
        vp8x.extend_from_slice(&u24(w - 1));
        vp8x.extend_from_slice(&u24(h - 1));
        let mut body = b"WEBP".to_vec();
        body.extend(chunk(b"VP8X", &vp8x));
        body.extend(chunk(b"ANIM", &[0, 0, 0, 0, 0, 0]));
        for f in frames {
            let mut still = Vec::new();
            image_webp::WebPEncoder::new(&mut still)
                .encode(f.as_raw(), w, h, image_webp::ColorType::Rgba8)
                .unwrap();
            // RIFF(12) 뒤의 첫 청크가 VP8L 이미지 데이터
            assert_eq!(&still[12..16], b"VP8L");
            let mut anmf = Vec::new();
            anmf.extend_from_slice(&u24(0));
            anmf.extend_from_slice(&u24(0));
            anmf.extend_from_slice(&u24(w - 1));
            anmf.extend_from_slice(&u24(h - 1));
            anmf.extend_from_slice(&u24(delay_ms));
            anmf.push(0b10); // 블렌딩 없음, 지우지 않음
            anmf.extend_from_slice(&still[12..]);
            body.extend(chunk(b"ANMF", &anmf));
        }
        chunk(b"RIFF", &body)
    }

    fn bgra(anim: &Animation, frame: usize, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * anim.width + x) * 4) as usize;
        anim.frames[frame].pixels[i..i + 4].try_into().unwrap()
    }

    #[test]
    fn gif_frames_delays_and_transparency() {
        let bytes = gif(&[RED, GREEN, RED], &[50, 100, 150]);
        let info = probe(&bytes).unwrap();
        assert_eq!(
            info,
            Info {
                width: 4,
                height: 4,
                frames: 3,
                format: Format::Gif
            }
        );
        let a = render(&bytes, 4, 4).unwrap();
        assert_eq!(
            a.delays(),
            vec![
                Duration::from_millis(50),
                Duration::from_millis(100),
                Duration::from_millis(150)
            ]
        );
        assert_eq!(bgra(&a, 0, 1, 1), [0, 0, 255, 255]); // 빨강 → BGRA
        assert_eq!(bgra(&a, 1, 1, 1), [0, 255, 0, 255]);
        assert_eq!(bgra(&a, 0, 0, 0), [0, 0, 0, 0]); // 투명
        assert_eq!(a.alpha_at(0, 0, 0), 0);
        assert_eq!(a.alpha_at(0, 2, 2), 255);
    }

    #[test]
    fn apng_with_semi_transparency_is_premultiplied() {
        let bytes = apng(&[solid(3, 2, HALF_RED), solid(3, 2, GREEN)], 80);
        let info = probe(&bytes).unwrap();
        assert_eq!((info.frames, info.format), (2, Format::Png));
        let a = render(&bytes, 3, 2).unwrap();
        assert_eq!(bgra(&a, 0, 0, 0), [0, 0, 128, 128]);
        assert_eq!(a.frames[0].delay, Duration::from_millis(80));
    }

    #[test]
    fn animated_webp_frames() {
        let bytes = animated_webp(&[solid(4, 4, RED), solid(4, 4, HALF_RED)], 120);
        let info = probe(&bytes).unwrap();
        assert_eq!((info.width, info.frames, info.format), (4, 2, Format::WebP));
        let a = render(&bytes, 4, 4).unwrap();
        assert_eq!(a.frames[1].delay, Duration::from_millis(120));
        assert_eq!(bgra(&a, 0, 2, 2), [0, 0, 255, 255]);
        assert_eq!(bgra(&a, 1, 2, 2), [0, 0, 128, 128]);
    }

    #[test]
    fn still_png_is_one_frame() {
        let bytes = still_png(&solid(5, 5, RED));
        let info = probe(&bytes).unwrap();
        assert_eq!(info.frames, 1);
    }

    #[test]
    fn resizing_keeps_frames_and_clear_edges() {
        let mut img = solid(8, 8, CLEAR);
        for y in 2..6 {
            for x in 2..6 {
                img.put_pixel(x, y, RED);
            }
        }
        let bytes = apng(&[img.clone(), img], 100);
        let a = render(&bytes, 4, 4).unwrap();
        assert_eq!((a.width, a.height, a.frames.len()), (4, 4, 2));
        assert_eq!(a.frames[0].pixels.len(), 4 * 4 * 4);
        for px in a.frames[0].pixels.chunks_exact(4) {
            // 프리멀티플라이: 어떤 색도 알파를 넘지 않는다 (가장자리 번짐 없음)
            assert!(px[0] <= px[3] && px[1] <= px[3] && px[2] <= px[3]);
            assert_eq!(px[1], 0); // 초록 성분 없음
        }
        let up = render(&bytes, 16, 16).unwrap();
        assert_eq!(up.frames[0].pixels.len(), 16 * 16 * 4);
    }

    #[test]
    fn unsupported_and_corrupt_files() {
        assert_eq!(
            probe(b"hello, not an image").unwrap_err(),
            LoadError::Unsupported
        );
        let jpeg_magic = [0xFF, 0xD8, 0xFF, 0xE0, 0, 0x10, b'J', b'F', b'I', b'F', 0];
        assert_eq!(probe(&jpeg_magic).unwrap_err(), LoadError::Unsupported);
        let mut bytes = gif(&[RED, GREEN], &[50, 50]);
        bytes.truncate(bytes.len() / 2);
        assert!(matches!(probe(&bytes), Err(LoadError::Corrupt(_))));
    }

    #[test]
    fn refuses_to_render_beyond_memory_limit() {
        // 프레임 하나가 1GB 를 넘는 크기: 첫 프레임에서 바로 거절 (그리지 않음)
        assert!(frame_bytes(16385, 16384, 1) > MAX_BYTES);
        let bytes = gif(&[RED, GREEN], &[50, 50]);
        assert_eq!(
            render(&bytes, 16385, 16384).unwrap_err(),
            LoadError::TooLarge
        );
        assert!(render(&bytes, 64, 64).is_ok()); // 작게는 괜찮음
    }

    #[test]
    fn display_size_and_initial_scale() {
        assert_eq!(display_size(240, 120, 100, 1.0), (240, 120));
        assert_eq!(display_size(240, 120, 50, 1.5), (180, 90));
        assert_eq!(display_size(2000, 1000, 100, 1.0), (1024, 512)); // 상한
        assert_eq!(display_size(2000, 1000, 100, 2.0), (2048, 1024)); // 고해상도 화면
        assert_eq!(initial_scale_percent(200, 240), 100);
        assert_eq!(initial_scale_percent(800, 600), 32);
        assert_eq!(initial_scale_percent(4000, 10), 25); // 최소 배율
        let info = Info {
            width: 800,
            height: 800,
            frames: 120,
            format: Format::Gif,
        };
        assert!(info.bytes_at(100) > WARN_BYTES);
        assert!(info.bytes_at(37) < WARN_BYTES);
    }
}
