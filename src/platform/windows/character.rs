//! 캐릭터 창: 투명한 항상 위 창, 드래그 이동, 위치 저장, 모니터별 DPI (PLAN.md §5.5).
//!
//! - 픽셀 단위 알파 레이어드 창이라 완전히 투명한 픽셀은 클릭이 뒤 창으로 통과한다 (결정 #17).
//! - 클릭해도 활성화되지 않아서 타이핑 중인 창의 포커스를 빼앗지 않는다.
//! - 드래그는 직접 구현한다 (시스템 이동 루프는 활성화와 재진입을 일으킴).

use std::fs;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::time::Duration;

use texter::core::anim::Animator;
use texter::core::config::{Config, Position};
use texter::core::image::{self, Animation, Info};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{MonitorFromRect, MONITOR_DEFAULTTONULL};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetCursorPos, GetWindowRect, KillTimer,
    LoadCursorW, PostMessageW, RegisterClassExW, SetTimer, SetWindowPos, ShowWindow,
    SystemParametersInfoW, HTCLIENT, IDC_ARROW, MA_NOACTIVATE, SPI_GETWORKAREA, SWP_NOACTIVATE,
    SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, SW_SHOWNOACTIVATE, WM_APP, WM_CAPTURECHANGED, WM_DPICHANGED,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_NCHITTEST, WM_RBUTTONUP,
    WM_TIMER, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_POPUP,
};

use super::surface::Surface;
use super::{dpi_scale, wide, with_app, Deferred};

const CLASS_NAME: &str = "texter.character";
const TIMER_ANIM: usize = 1;
/// 드래그 중 다른 배율 모니터로 넘어갔을 때, 상태를 빌린 중이면 나중에 처리하려고 다시 보내는 메시지.
const WM_DPI_LATER: u32 = WM_APP + 20;
/// 화면 가장자리와 캐릭터 사이 여백 (논리 픽셀).
const SCREEN_MARGIN: i32 = 16;

pub struct Character {
    pub hwnd: HWND,
    pub path: PathBuf,
    pub info: Info,
    pub anim: Animation,
    pub animator: Animator,
    surface: Surface,
    pub dpi: u32,
    /// 드래그 중이면 (커서 - 창 왼쪽 위) 거리.
    drag: Option<POINT>,
}

impl Character {
    /// 캐릭터 창을 만들어 보여준다. `pre_rendered` 가 지금 DPI 크기와 맞으면 다시 그리지 않는다.
    pub fn create(
        path: PathBuf,
        info: Info,
        pre_rendered: Option<Animation>,
        cfg: &Config,
    ) -> Result<Self, String> {
        let hwnd = create_window()?;
        // 저장된 위치(없으면 기본 위치)에 먼저 놓아야 그 모니터의 DPI 를 알 수 있다
        let guess = cfg
            .position
            .map_or(POINT { x: 0, y: 0 }, |p| POINT { x: p.x, y: p.y });
        unsafe {
            SetWindowPos(
                hwnd,
                null_mut(),
                guess.x,
                guess.y,
                1,
                1,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
        let (w, h) =
            image::display_size(info.width, info.height, cfg.scale_percent, dpi_scale(dpi));
        let anim = match pre_rendered {
            Some(a) if (a.width, a.height) == (w, h) => a,
            _ => {
                let bytes =
                    fs::read(&path).map_err(|e| format!("캐릭터 파일을 읽을 수 없어요.\n{e}"))?;
                image::render(&bytes, w, h).map_err(|e| format!("캐릭터를 그릴 수 없어요.\n{e}"))?
            }
        };
        let surface = Surface::new(w, h).ok_or("화면 표면을 만들 수 없어요.")?;
        let pos = initial_position(cfg.position, w as i32, h as i32, dpi);
        surface.present(hwnd, &anim.frames[0].pixels, Some(pos));
        if !cfg.hidden {
            unsafe {
                ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            }
        }
        Ok(Self {
            hwnd,
            path,
            info,
            animator: Animator::new(anim.delays()),
            anim,
            surface,
            dpi,
            drag: None,
        })
    }

    pub fn size(&self) -> (u32, u32) {
        self.surface.size()
    }

    fn window_rect(&self) -> RECT {
        let mut r: RECT = unsafe { std::mem::zeroed() };
        unsafe {
            GetWindowRect(self.hwnd, &mut r);
        }
        r
    }

    pub fn position(&self) -> Position {
        let r = self.window_rect();
        Position {
            x: r.left,
            y: r.top,
        }
    }

    /// 화면 좌표 `pt` 가 캐릭터의 보이는 픽셀 위인지 (투명한 곳은 클릭이 뒤 창으로 가므로 아님).
    pub fn hit(&self, pt: POINT) -> bool {
        let r = self.window_rect();
        if pt.x < r.left || pt.y < r.top || pt.x >= r.right || pt.y >= r.bottom {
            return false;
        }
        let frame = self.animator.frame().min(self.anim.frames.len() - 1);
        self.anim
            .alpha_at(frame, (pt.x - r.left) as u32, (pt.y - r.top) as u32)
            > 0
    }

    /// 지금 프레임의 픽셀 (설정 창 미리보기용).
    pub fn current_frame(&self) -> &[u8] {
        &self.anim.frames[self.animator.frame().min(self.anim.frames.len() - 1)].pixels
    }

    pub fn present_current(&self) {
        self.surface.present(self.hwnd, self.current_frame(), None);
    }

    pub fn set_visible(&self, visible: bool) {
        unsafe {
            ShowWindow(self.hwnd, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
        }
    }

    // ---- 애니메이션 ----

    pub fn on_key(&mut self, now: Duration, mult: f64) {
        if self.animator.on_key(now, mult) {
            self.present_current();
        }
        self.schedule(now);
    }

    /// 프레임이 바뀌었으면 `true`.
    pub fn on_timer(&mut self, now: Duration, mult: f64) -> bool {
        unsafe {
            KillTimer(self.hwnd, TIMER_ANIM);
        }
        let changed = self.animator.on_timer(now, mult);
        if changed {
            self.present_current();
        }
        self.schedule(now);
        changed
    }

    /// 첫 프레임으로 멈춘다 (일시정지 · 숨기기).
    pub fn stop(&mut self) {
        if self.animator.stop() {
            self.present_current();
        }
        unsafe {
            KillTimer(self.hwnd, TIMER_ANIM);
        }
    }

    /// 다음 프레임 시각에 한 번만 깨어나도록 타이머를 건다. 대기 중이면 타이머 없음.
    fn schedule(&self, now: Duration) {
        match self.animator.next_deadline() {
            Some(at) => {
                let ms = at
                    .saturating_sub(now)
                    .as_millis()
                    .clamp(1, u32::MAX as u128) as u32;
                unsafe {
                    SetTimer(self.hwnd, TIMER_ANIM, ms, None);
                }
            }
            None => unsafe {
                KillTimer(self.hwnd, TIMER_ANIM);
            },
        }
    }

    // ---- 드래그 이동 ----

    fn begin_drag(&mut self) {
        let mut cursor = POINT { x: 0, y: 0 };
        unsafe {
            GetCursorPos(&mut cursor);
        }
        let r = self.window_rect();
        self.drag = Some(POINT {
            x: cursor.x - r.left,
            y: cursor.y - r.top,
        });
    }

    fn drag_move(&mut self) {
        let Some(offset) = self.drag else { return };
        let mut cursor = POINT { x: 0, y: 0 };
        unsafe {
            GetCursorPos(&mut cursor);
            SetWindowPos(
                self.hwnd,
                null_mut(),
                cursor.x - offset.x,
                cursor.y - offset.y,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }

    /// 드래그가 끝났으면 `true` (위치 저장 필요).
    fn end_drag(&mut self) -> bool {
        self.drag.take().is_some()
    }

    // ---- 위치 · 크기 ----

    pub fn move_to(&self, p: POINT) {
        unsafe {
            SetWindowPos(
                self.hwnd,
                null_mut(),
                p.x,
                p.y,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }

    pub fn reset_position(&self) {
        let (w, h) = self.size();
        self.move_to(default_position(w as i32, h as i32, self.dpi));
    }

    /// 모니터 구성이 바뀌어 화면 밖으로 나갔으면 기본 위치로. 옮겼으면 `true`.
    pub fn ensure_visible(&self) -> bool {
        let r = self.window_rect();
        if is_on_screen(r.left, r.top, r.right - r.left, r.bottom - r.top) {
            false
        } else {
            self.reset_position();
            true
        }
    }

    fn on_dpi_changed(&mut self, dpi: u32, scale_percent: u32) {
        let dpi = dpi.max(96);
        if dpi == self.dpi {
            return;
        }
        if let Some(off) = self.drag.as_mut() {
            off.x = off.x * dpi as i32 / self.dpi as i32;
            off.y = off.y * dpi as i32 / self.dpi as i32;
        }
        self.dpi = dpi;
        let _ = self.rerender(scale_percent, self.drag.is_none());
    }

    /// 지금 DPI · 배율로 프레임을 다시 만든다. `anchor_bottom` 이면 아래쪽 가운데를 기준으로
    /// 크기가 바뀐다 (서 있는 캐릭터가 바닥에서 커지고 작아지게). 실패하면 지금 그림을 유지한다.
    pub fn rerender(&mut self, scale_percent: u32, anchor_bottom: bool) -> Result<(), String> {
        let (w, h) = image::display_size(
            self.info.width,
            self.info.height,
            scale_percent,
            dpi_scale(self.dpi),
        );
        if (w, h) == self.size() {
            return Ok(());
        }
        let bytes = fs::read(&self.path).map_err(|e| e.to_string())?;
        let anim = image::render(&bytes, w, h).map_err(|e| e.to_string())?;
        self.replace_frames(anim, anchor_bottom)
    }

    /// 새로 렌더링한 프레임으로 바꾼다 (같은 캐릭터의 크기 변경 또는 새 캐릭터).
    pub fn replace_frames(&mut self, anim: Animation, anchor_bottom: bool) -> Result<(), String> {
        let surface = Surface::new(anim.width, anim.height).ok_or("화면 표면을 만들 수 없어요.")?;
        let r = self.window_rect();
        let pos = if anchor_bottom {
            let old_w = r.right - r.left;
            POINT {
                x: r.left + (old_w - anim.width as i32) / 2,
                y: r.bottom - anim.height as i32,
            }
        } else {
            POINT {
                x: r.left,
                y: r.top,
            }
        };
        if self.animator.frame() >= anim.frames.len() || anim.frames.len() != self.anim.frames.len()
        {
            self.animator = Animator::new(anim.delays());
        }
        self.anim = anim;
        self.surface = surface;
        self.surface
            .present(self.hwnd, self.current_frame(), Some(pos));
        Ok(())
    }

    /// 다른 캐릭터 파일로 바꾼다.
    pub fn replace_character(
        &mut self,
        path: PathBuf,
        info: Info,
        anim: Animation,
    ) -> Result<(), String> {
        self.path = path;
        self.info = info;
        self.animator = Animator::new(anim.delays());
        self.replace_frames(anim, true)
    }
}

impl Drop for Character {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.hwnd);
        }
    }
}

fn create_window() -> Result<HWND, String> {
    let class = wide(CLASS_NAME);
    let title = wide("texter");
    unsafe {
        let instance = GetModuleHandleW(null());
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: class.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassExW(&wc); // 두 번째부터는 이미 등록돼 있어 실패해도 무방
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
            class.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
            0,
            0,
            1,
            1,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            Err("캐릭터 창을 만들 수 없어요.".into())
        } else {
            Ok(hwnd)
        }
    }
}

/// 저장된 위치가 화면 안이면 그 위치, 아니면 주 모니터 작업 영역 오른쪽 아래 (결정 #29).
fn initial_position(saved: Option<Position>, w: i32, h: i32, dpi: u32) -> POINT {
    match saved {
        Some(p) if is_on_screen(p.x, p.y, w, h) => POINT { x: p.x, y: p.y },
        _ => default_position(w, h, dpi),
    }
}

fn default_position(w: i32, h: i32, dpi: u32) -> POINT {
    let mut work: RECT = unsafe { std::mem::zeroed() };
    unsafe {
        SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut work as *mut RECT).cast(), 0);
    }
    let margin = SCREEN_MARGIN * dpi as i32 / 96;
    POINT {
        x: work.right - w - margin,
        y: work.bottom - h - margin,
    }
}

pub fn is_on_screen(x: i32, y: i32, w: i32, h: i32) -> bool {
    let r = RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    };
    !unsafe { MonitorFromRect(&r, MONITOR_DEFAULTTONULL) }.is_null()
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        // 클릭해도 타이핑 중인 창의 포커스를 빼앗지 않는다
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as LRESULT,
        // 완전히 투명한 픽셀은 시스템이 알아서 뒤로 통과시키고, 캐릭터 픽셀만 여기로 온다
        WM_NCHITTEST => return HTCLIENT as LRESULT,
        WM_LBUTTONDOWN => {
            let started = with_app(|a| {
                let locked = a.cfg.locked;
                a.character.as_mut().is_some_and(|c| {
                    if !locked {
                        c.begin_drag();
                    }
                    !locked
                })
            });
            if started == Some(true) {
                unsafe {
                    SetCapture(hwnd);
                }
            }
            return 0;
        }
        WM_MOUSEMOVE => {
            with_app(|a| {
                if let Some(c) = a.character.as_mut() {
                    c.drag_move();
                }
            });
            return 0;
        }
        WM_LBUTTONUP | WM_CAPTURECHANGED => {
            if msg == WM_LBUTTONUP {
                unsafe {
                    ReleaseCapture();
                }
            }
            with_app(|a| {
                if a.character.as_mut().is_some_and(|c| c.end_drag()) {
                    a.save_character_position();
                }
            });
            return 0;
        }
        WM_RBUTTONUP => {
            Deferred::Menu { header: false }.run();
            return 0;
        }
        WM_TIMER if wparam == TIMER_ANIM => {
            with_app(|a| a.on_anim_timer());
            return 0;
        }
        WM_DPICHANGED | WM_DPI_LATER => {
            let dpi = (wparam & 0xFFFF) as u32;
            let done = with_app(|a| {
                let scale = a.cfg.scale_percent;
                if let Some(c) = a.character.as_mut() {
                    c.on_dpi_changed(dpi, scale);
                }
            });
            if done.is_none() {
                // 드래그 중 SetWindowPos 안에서 왔다: 상태를 빌린 중이므로 나중에 처리
                unsafe {
                    PostMessageW(hwnd, WM_DPI_LATER, wparam, 0);
                }
            }
            return 0;
        }
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}
