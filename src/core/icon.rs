//! 임시 앱 아이콘 (노란 키캡 얼굴, 결정 #26) 을 코드로 그린다.
//!
//! assets/icon.svg 와 같은 모양이다. 트레이 · 메뉴 막대 · 창 아이콘에 쓰며,
//! 사용자가 최종 아이콘을 주면 이 파일 대신 이미지 파일을 읽도록 바꾼다.

const FILL: [f32; 3] = [255.0, 201.0, 77.0]; // #FFC94D
const INK: [f32; 3] = [26.0, 26.0, 26.0]; // #1A1A1A
const SUPERSAMPLE: u32 = 4;

/// `size`×`size` 아이콘을 프리멀티플라이드 BGRA 로 그린다.
pub fn render(size: u32) -> Vec<u8> {
    let size = size.max(1);
    let unit = size as f32 / 16.0; // SVG 좌표 1 = unit 픽셀
    let stroke = (0.6 * unit).max(1.0) / unit; // 작은 크기에서도 테두리가 1px 은 되게
    let mut out = vec![0u8; (size * size * 4) as usize];
    let n = SUPERSAMPLE * SUPERSAMPLE;

    for py in 0..size {
        for px in 0..size {
            let (mut r, mut g, mut b, mut a) = (0.0f32, 0.0, 0.0, 0.0);
            for sy in 0..SUPERSAMPLE {
                for sx in 0..SUPERSAMPLE {
                    let x = (px as f32 + (sx as f32 + 0.5) / SUPERSAMPLE as f32) / unit;
                    let y = (py as f32 + (sy as f32 + 0.5) / SUPERSAMPLE as f32) / unit;
                    if let Some(c) = sample(x, y, stroke) {
                        r += c[0];
                        g += c[1];
                        b += c[2];
                        a += 1.0;
                    }
                }
            }
            let i = ((py * size + px) * 4) as usize;
            let k = 1.0 / n as f32;
            out[i] = (b * k).round() as u8;
            out[i + 1] = (g * k).round() as u8;
            out[i + 2] = (r * k).round() as u8;
            out[i + 3] = (a * k * 255.0).round() as u8;
        }
    }
    out
}

/// macOS 메뉴 막대용 템플릿 아이콘: 테두리와 눈만 검은색으로 (시스템이 밝기에 맞춰 색을 바꾼다).
/// 결과는 프리멀티플라이드 BGRA.
pub fn render_template(size: u32) -> Vec<u8> {
    let size = size.max(1);
    let unit = size as f32 / 16.0;
    let stroke = (1.3 * unit).max(1.0) / unit;
    let mut out = vec![0u8; (size * size * 4) as usize];
    let n = (SUPERSAMPLE * SUPERSAMPLE) as f32;
    for py in 0..size {
        for px in 0..size {
            let mut hits = 0.0f32;
            for sy in 0..SUPERSAMPLE {
                for sx in 0..SUPERSAMPLE {
                    let x = (px as f32 + (sx as f32 + 0.5) / SUPERSAMPLE as f32) / unit;
                    let y = (py as f32 + (sy as f32 + 0.5) / SUPERSAMPLE as f32) / unit;
                    if sample(x, y, stroke) == Some(INK) {
                        hits += 1.0;
                    }
                }
            }
            let i = ((py * size + px) * 4) as usize;
            out[i + 3] = (hits / n * 255.0).round() as u8; // 색은 검정(0) → 프리멀티플라이도 0
        }
    }
    out
}

/// SVG 좌표 (0..16) 한 점의 색. 바깥이면 `None`.
fn sample(x: f32, y: f32, stroke: f32) -> Option<[f32; 3]> {
    // 눈: (6,8), (10,8) 반지름 1
    for cx in [6.0, 10.0] {
        if (x - cx).powi(2) + (y - 8.0).powi(2) <= 1.0 {
            return Some(INK);
        }
    }
    // 둥근 사각형: x 1.5~14.5, y 2.5~14.5, 모서리 3.5
    let d = rounded_rect_distance(x, y, (8.0, 8.5), (6.5, 6.0), 3.5);
    if d <= -stroke / 2.0 {
        Some(FILL)
    } else if d <= stroke / 2.0 {
        Some(INK)
    } else {
        None
    }
}

/// 둥근 사각형까지의 부호 있는 거리 (안쪽이 음수).
fn rounded_rect_distance(x: f32, y: f32, center: (f32, f32), half: (f32, f32), r: f32) -> f32 {
    let qx = (x - center.0).abs() - (half.0 - r);
    let qy = (y - center.1).abs() - (half.1 - r);
    let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    outside + qx.max(qy).min(0.0) - r
}

#[cfg(test)]
mod tests {
    use super::*;

    fn px(img: &[u8], size: u32, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * size + x) * 4) as usize;
        img[i..i + 4].try_into().unwrap()
    }

    #[test]
    fn draws_face_on_transparent_background() {
        let s = 32;
        let img = render(s);
        assert_eq!(img.len(), (s * s * 4) as usize);
        assert_eq!(px(&img, s, 0, 0)[3], 0); // 모서리 바깥은 투명
        assert_eq!(px(&img, s, 16, 24), [77, 201, 255, 255]); // 노란 몸 (BGRA)
        assert_eq!(px(&img, s, 12, 16), [26, 26, 26, 255]); // 왼쪽 눈
    }

    #[test]
    fn template_has_outline_and_eyes_only() {
        let s = 32;
        let img = render_template(s);
        assert_eq!(px(&img, s, 16, 24)[3], 0); // 몸 안쪽은 비어 있음
        assert_eq!(px(&img, s, 12, 16), [0, 0, 0, 255]); // 눈
        assert!(img.chunks_exact(4).any(|p| p[3] > 0 && p[3] < 255)); // 부드러운 가장자리
    }

    #[test]
    fn premultiplied_and_any_size() {
        for s in [16, 20, 24, 48, 256] {
            for p in render(s).chunks_exact(4) {
                assert!(p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3]);
            }
        }
    }
}
