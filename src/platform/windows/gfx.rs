//! 작은 GDI 도우미: 글꼴, 브러시, 아이콘, 프리멀티플라이드 이미지 그리기.

use std::ptr::null_mut;

use windows_sys::Win32::Foundation::RECT;
use windows_sys::Win32::Graphics::Gdi::{
    CreateBitmap, CreateCompatibleDC, CreateDIBSection, CreateFontW, CreateSolidBrush, DeleteDC,
    DeleteObject, GdiAlphaBlend, SelectObject, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS,
    DEFAULT_CHARSET, DIB_RGB_COLORS, HBRUSH, HDC, HFONT, OUT_DEFAULT_PRECIS,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, HICON, ICONINFO};

use super::wide;

/// 0xRRGGBB → COLORREF (0x00BBGGRR).
pub const fn rgb(c: u32) -> u32 {
    ((c & 0xFF) << 16) | (c & 0xFF00) | ((c >> 16) & 0xFF)
}

pub fn brush(c: u32) -> HBRUSH {
    unsafe { CreateSolidBrush(rgb(c)) }
}

/// "Segoe UI" 글꼴 (한글은 시스템 글꼴 연결로 맑은 고딕). `px` 는 논리 픽셀 높이.
pub fn font(px: i32, weight: i32, dpi: u32) -> HFONT {
    let name = wide("Segoe UI");
    unsafe {
        CreateFontW(
            -(px * dpi as i32 / 96),
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            CLEARTYPE_QUALITY as u32,
            0,
            name.as_ptr(),
        )
    }
}

/// 32비트 DIB 를 만들어 BGRA 픽셀을 복사한다 (위에서 아래 순서).
unsafe fn dib(
    hdc: HDC,
    width: u32,
    height: u32,
    pixels: &[u8],
) -> windows_sys::Win32::Graphics::Gdi::HBITMAP {
    unsafe {
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            biHeight: -(height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..std::mem::zeroed()
        };
        let mut bits: *mut core::ffi::c_void = null_mut();
        let bmp = CreateDIBSection(hdc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if !bmp.is_null() && !bits.is_null() {
            let len = (width * height * 4) as usize;
            std::ptr::copy_nonoverlapping(
                pixels.as_ptr(),
                bits.cast::<u8>(),
                len.min(pixels.len()),
            );
        }
        bmp
    }
}

/// 프리멀티플라이드 BGRA 이미지를 `dst` 에 알파 합성으로 그린다 (크기가 다르면 늘이거나 줄임).
pub fn draw_premultiplied(hdc: HDC, width: u32, height: u32, pixels: &[u8], dst: RECT) {
    if width == 0 || height == 0 {
        return;
    }
    unsafe {
        let mem = CreateCompatibleDC(hdc);
        let bmp = dib(hdc, width, height, pixels);
        if !bmp.is_null() {
            let old = SelectObject(mem, bmp);
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            // AlphaBlend(msimg32.dll) 대신 gdi32.dll 의 같은 함수: 시스템 보호 목록(KnownDLLs)에 없는
            // DLL 을 불러오지 않아서, exe 옆에 같은 이름의 DLL 을 심어 두는 공격(DLL 하이재킹)을 피한다
            GdiAlphaBlend(
                hdc,
                dst.left,
                dst.top,
                dst.right - dst.left,
                dst.bottom - dst.top,
                mem,
                0,
                0,
                width as i32,
                height as i32,
                blend,
            );
            SelectObject(mem, old);
            DeleteObject(bmp);
        }
        DeleteDC(mem);
    }
}

/// 임시 노란 아이콘으로 `HICON` 을 만든다 (결정 #26).
pub fn app_icon(size: u32) -> HICON {
    let mut pixels = texter::core::icon::render(size);
    // 아이콘 비트맵은 프리멀티플라이가 아닌 일반 알파를 쓴다
    for p in pixels.chunks_exact_mut(4) {
        let a = u32::from(p[3]);
        if a > 0 && a < 255 {
            for c in &mut p[..3] {
                *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    unsafe {
        let screen = CreateCompatibleDC(null_mut());
        let color = dib(screen, size, size, &pixels);
        DeleteDC(screen);
        let mask = CreateBitmap(size as i32, size as i32, 1, 1, std::ptr::null());
        let info = ICONINFO {
            fIcon: 1,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: color,
        };
        let icon = CreateIconIndirect(&info);
        DeleteObject(color);
        DeleteObject(mask);
        icon
    }
}
