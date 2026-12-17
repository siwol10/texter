//! 알림 영역(트레이) 아이콘.
//!
//! - 왼쪽 클릭: 설정 창 열기
//! - 오른쪽 클릭: 메뉴 (설정 · 일시정지 · 위치 잠금 · 숨기기 · 종료)
//! - 탐색기가 다시 시작되면(`TaskbarCreated`) 아이콘을 다시 올린다.

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIIF_NOSOUND, NIM_ADD,
    NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, GetSystemMetrics, HICON, SM_CXSMICON, WM_APP,
};

use super::gfx;

/// 트레이 아이콘 이벤트가 오는 메시지.
pub const WM_TRAY: u32 = WM_APP + 2;

pub struct Tray {
    hwnd: HWND,
    icon: HICON,
    tip: String,
}

impl Tray {
    pub fn new(hwnd: HWND) -> Self {
        let size = unsafe { GetSystemMetrics(SM_CXSMICON) }.max(16) as u32;
        Self {
            hwnd,
            icon: gfx::app_icon(size),
            tip: "texter".into(),
        }
    }

    fn data(&self) -> NOTIFYICONDATAW {
        let mut d: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        d.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        d.hWnd = self.hwnd;
        d.uID = 1;
        d.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        d.uCallbackMessage = WM_TRAY;
        d.hIcon = self.icon;
        copy(&mut d.szTip, &self.tip);
        d
    }

    /// 아이콘을 올린다 (탐색기 재시작 후에도 다시 부른다).
    pub fn add(&self) {
        let d = self.data();
        unsafe {
            Shell_NotifyIconW(NIM_ADD, &d);
        }
    }

    pub fn set_tip(&mut self, tip: &str) {
        self.tip = tip.into();
        let d = self.data();
        unsafe {
            Shell_NotifyIconW(NIM_MODIFY, &d);
        }
    }

    /// 처음 실행할 때 한 번 보여주는 알림.
    pub fn notify(&self, title: &str, text: &str) {
        let mut d = self.data();
        d.uFlags |= NIF_INFO;
        d.dwInfoFlags = NIIF_INFO | NIIF_NOSOUND;
        copy(&mut d.szInfoTitle, title);
        copy(&mut d.szInfo, text);
        unsafe {
            Shell_NotifyIconW(NIM_MODIFY, &d);
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        let d = self.data();
        unsafe {
            Shell_NotifyIconW(NIM_DELETE, &d);
            DestroyIcon(self.icon);
        }
    }
}

fn copy(dst: &mut [u16], s: &str) {
    let max = dst.len() - 1;
    for (i, c) in s.encode_utf16().take(max).enumerate() {
        dst[i] = c;
    }
}
