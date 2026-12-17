//! Windows 계층.
//!
//! - `surface`   : 레이어드 창에 프레임 그리기                  — 4단계
//! - 캐릭터 창   : 투명한 항상 위 창, 드래그 이동, 위치 저장     — 4단계 (이 파일)
//! - `hook`      : 저수준 키보드 훅 (전용 스레드)               — 5단계
//! - 타이핑 반응 : 타속 → 재생 배율, 0.6초 멈춤                 — 5단계 (이 파일)
//! - `tray`      : 알림 영역 아이콘과 메뉴                      — 6단계
//! - `settings`  : 설정 창 (열 때 생성, 닫으면 해제)            — 6단계
//! - `autostart` : 시작 시 자동 실행 (HKCU Run)                 — 6단계
//!
//! 모든 창 처리는 UI 스레드 하나에서 한다. 창 프로시저는 다시 들어올 수 있으므로
//! (메뉴 · 캡처 해제 등) 앱 상태를 빌린 채로 Windows API 의 모달 루프를 부르지 않는다.

mod hook;
mod surface;

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::time::Instant;

use texter::core::anim::Animator;
use texter::core::config::{self, Config, Position};
use texter::core::image::{self, Animation, Info};
use texter::core::rate::RateEstimator;

use windows_sys::Win32::Foundation::{
    GetLastError, ERROR_ALREADY_EXISTS, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows_sys::Win32::Graphics::Gdi::{MonitorFromRect, MONITOR_DEFAULTTONULL};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::HiDpi::{
    GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, GetCursorPos, GetMessageW, GetWindowRect, KillTimer, LoadCursorW,
    MessageBoxW, PostMessageW, PostQuitMessage, RegisterClassExW, SetForegroundWindow, SetTimer,
    SetWindowPos, ShowWindow, SystemParametersInfoW, TrackPopupMenu, TranslateMessage, HTCLIENT,
    IDC_ARROW, MA_NOACTIVATE, MB_ICONINFORMATION, MB_OK, MF_SEPARATOR, MF_STRING, MSG,
    SPI_GETWORKAREA, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SW_SHOWNOACTIVATE, TPM_NONOTIFY,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_CAPTURECHANGED, WM_DESTROY, WM_DISPLAYCHANGE, WM_DPICHANGED,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_NCHITTEST, WM_NULL,
    WM_RBUTTONUP, WM_TIMER, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};

use surface::Surface;

const APP_TITLE: &str = "texter";
const CLASS_NAME: &str = "texter.character";
const INSTANCE_MUTEX: &str = "Local\\texter.single-instance";
const TIMER_ANIM: usize = 1;
const MENU_RESET_POSITION: usize = 1;
const MENU_EXIT: usize = 2;
/// 화면 가장자리와 캐릭터 사이 여백 (논리 픽셀).
const SCREEN_MARGIN: i32 = 16;
const IMAGE_EXTENSIONS: [&str; 4] = ["gif", "png", "apng", "webp"];

/// 확인 A · B 용 테스트 빌드 안내 (6단계에서 첫 실행 설정 창으로 바뀐다).
const TEST_BUILD_HELP: &str = "테스트 빌드예요.\n\n\
texter.exe 와 같은 폴더(또는 그 안의 test-assets 폴더)에 캐릭터 이미지\n\
(GIF · APNG · 애니메이션 WebP)를 하나 넣고 다시 실행해 주세요.";

struct App {
    hwnd: HWND,
    cfg: Config,
    cfg_dir: PathBuf,
    character: PathBuf,
    info: Info,
    anim: Animation,
    animator: Animator,
    rate: RateEstimator,
    surface: Surface,
    dpi: u32,
    start: Instant,
    /// 드래그 중이면 (커서 - 창 왼쪽 위) 거리.
    drag: Option<POINT>,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// 앱 상태를 잠깐 빌려 쓴다. 이미 빌린 상태에서 다시 들어오면 아무것도 하지 않는다.
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|cell| {
        cell.try_borrow_mut()
            .ok()
            .and_then(|mut guard| guard.as_mut().map(f))
    })
}

pub fn run() {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    // 한 번에 하나만 실행 (6단계에서 "이미 실행 중이면 설정 창을 앞으로"로 바뀐다)
    let mutex_name = wide(INSTANCE_MUTEX);
    let _mutex = unsafe { CreateMutexW(null(), 0, mutex_name.as_ptr()) };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        message("texter가 이미 실행 중이에요.");
        return;
    }

    if let Err(msg) = start() {
        message(&msg);
        return;
    }

    let mut msg: MSG = unsafe { std::mem::zeroed() };
    unsafe {
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

fn start() -> Result<(), String> {
    let cfg_dir = config::config_dir().ok_or("설정 폴더를 찾을 수 없어요.")?;
    let (mut cfg, _) = config::load(&cfg_dir);
    let character = prepare_character(&cfg_dir, &mut cfg)?;
    let bytes = fs::read(&character).map_err(|e| format!("캐릭터 파일을 읽을 수 없어요.\n{e}"))?;
    let info = image::probe(&bytes).map_err(|e| format!("캐릭터 파일을 열 수 없어요.\n{e}"))?;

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
    let (w, h) = image::display_size(info.width, info.height, cfg.scale_percent, dpi_scale(dpi));
    let anim = image::render(&bytes, w, h).map_err(|e| format!("캐릭터를 그릴 수 없어요.\n{e}"))?;
    drop(bytes);
    let surface = Surface::new(w, h).ok_or("화면 표면을 만들 수 없어요.")?;
    let pos = initial_position(&cfg, w as i32, h as i32, dpi);
    surface.present(hwnd, &anim.frames[0].pixels, Some(pos));
    unsafe {
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }

    let animator = Animator::new(anim.delays());
    let app = App {
        hwnd,
        cfg,
        cfg_dir,
        character,
        info,
        anim,
        animator,
        rate: RateEstimator::new(),
        surface,
        dpi,
        start: Instant::now(),
        drag: None,
    };
    APP.with(|cell| *cell.borrow_mut() = Some(app));
    with_app(|app| app.save_position());
    hook::start(hwnd);
    Ok(())
}

/// 설정에 캐릭터가 있으면 그 파일을 쓴다.
///
/// 테스트 빌드 임시 동작 (6단계에서 첫 실행 설정 창으로 바뀐다):
/// texter.exe 옆(또는 test-assets 폴더)에 이미지가 있으면 그것을 캐릭터로 설치한다.
fn prepare_character(dir: &Path, cfg: &mut Config) -> Result<PathBuf, String> {
    let installed = cfg
        .character
        .as_ref()
        .map(|n| dir.join(n))
        .filter(|p| p.is_file());

    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let test_image =
        exe_dir.and_then(|d| find_image(&d.join("test-assets")).or_else(|| find_image(&d)));

    let Some(test_image) = test_image else {
        return installed.ok_or_else(|| TEST_BUILD_HELP.to_string());
    };
    let bytes =
        fs::read(&test_image).map_err(|e| format!("테스트 이미지를 읽을 수 없어요.\n{e}"))?;
    if let Some(p) = &installed {
        if fs::read(p).is_ok_and(|old| old == bytes) {
            return Ok(p.clone());
        }
    }
    let info = image::probe(&bytes).map_err(|e| {
        format!(
            "테스트 이미지를 열 수 없어요.\n{}\n{e}",
            test_image.display()
        )
    })?;
    let name = config::install_character(dir, &bytes, info.format.extension())
        .map_err(|e| format!("캐릭터를 설정 폴더에 저장할 수 없어요.\n{e}"))?;
    cfg.character = Some(name.clone());
    cfg.scale_percent = image::initial_scale_percent(info.width, info.height);
    let _ = config::save(dir, cfg);
    Ok(dir.join(name))
}

fn find_image(dir: &Path) -> Option<PathBuf> {
    let mut images: Vec<PathBuf> = fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| IMAGE_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
        })
        .collect();
    images.sort();
    images.into_iter().next()
}

fn create_window() -> Result<HWND, String> {
    let class = wide(CLASS_NAME);
    let title = wide(APP_TITLE);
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
        RegisterClassExW(&wc);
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
fn initial_position(cfg: &Config, w: i32, h: i32, dpi: u32) -> POINT {
    if let Some(p) = cfg.position {
        if is_on_screen(p.x, p.y, w, h) {
            return POINT { x: p.x, y: p.y };
        }
    }
    default_position(w, h, dpi)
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

fn is_on_screen(x: i32, y: i32, w: i32, h: i32) -> bool {
    let r = RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    };
    !unsafe { MonitorFromRect(&r, MONITOR_DEFAULTTONULL) }.is_null()
}

impl App {
    fn now(&self) -> std::time::Duration {
        self.start.elapsed()
    }

    fn window_rect(&self) -> RECT {
        let mut r: RECT = unsafe { std::mem::zeroed() };
        unsafe {
            GetWindowRect(self.hwnd, &mut r);
        }
        r
    }

    fn present_current(&self, pos: Option<POINT>) {
        if let Some(frame) = self.anim.frames.get(self.animator.frame()) {
            self.surface.present(self.hwnd, &frame.pixels, pos);
        }
    }

    // ---- 타이핑 반응 · 애니메이션 ----

    /// 지금 타속에 맞는 재생 배율.
    fn multiplier(&self, now: std::time::Duration) -> f64 {
        self.cfg.speed().multiplier(self.rate.current(now))
    }

    /// 다른 프로그램을 포함해 어디서든 셀 키가 눌렸다.
    fn on_typed(&mut self) {
        if self.cfg.paused {
            return;
        }
        let now = self.now();
        self.rate.on_key(now);
        let mult = self.multiplier(now);
        if self.animator.on_key(now, mult) {
            self.present_current(None);
        }
        self.schedule();
    }

    fn on_timer(&mut self) {
        unsafe {
            KillTimer(self.hwnd, TIMER_ANIM);
        }
        let now = self.now();
        let mult = self.multiplier(now);
        if self.animator.on_timer(now, mult) {
            self.present_current(None);
        }
        self.schedule();
    }

    /// 다음 프레임 시각에 한 번만 깨어나도록 타이머를 건다. 대기 중이면 타이머 없음.
    fn schedule(&self) {
        match self.animator.next_deadline() {
            Some(at) => {
                let wait = at.saturating_sub(self.now());
                let ms = wait.as_millis().clamp(1, u32::MAX as u128) as u32;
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

    fn begin_drag(&mut self) -> bool {
        if self.cfg.locked {
            return false;
        }
        let mut cursor = POINT { x: 0, y: 0 };
        unsafe {
            GetCursorPos(&mut cursor);
        }
        let r = self.window_rect();
        self.drag = Some(POINT {
            x: cursor.x - r.left,
            y: cursor.y - r.top,
        });
        true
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

    fn end_drag(&mut self) {
        if self.drag.take().is_some() {
            self.save_position();
        }
    }

    // ---- 위치 · 화면 ----

    fn save_position(&mut self) {
        let r = self.window_rect();
        let pos = Some(Position {
            x: r.left,
            y: r.top,
        });
        if self.cfg.position != pos {
            self.cfg.position = pos;
            let _ = config::save(&self.cfg_dir, &self.cfg);
        }
    }

    fn reset_position(&mut self) {
        let (w, h) = self.surface.size();
        let p = default_position(w as i32, h as i32, self.dpi);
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
        self.save_position();
    }

    /// 모니터 구성이 바뀌어 화면 밖으로 나갔으면 기본 위치로.
    fn ensure_visible(&mut self) {
        let r = self.window_rect();
        if !is_on_screen(r.left, r.top, r.right - r.left, r.bottom - r.top) {
            self.reset_position();
        }
    }

    /// 다른 배율의 모니터로 옮겨졌을 때 그 화면에 맞는 크기로 다시 그린다.
    fn on_dpi_changed(&mut self, dpi: u32) {
        let dpi = dpi.max(96);
        if dpi == self.dpi {
            return;
        }
        if let Some(off) = self.drag.as_mut() {
            off.x = off.x * dpi as i32 / self.dpi as i32;
            off.y = off.y * dpi as i32 / self.dpi as i32;
        }
        self.dpi = dpi;
        self.rerender();
    }

    /// 현재 DPI · 배율로 프레임을 다시 만든다. 실패하면 지금 그림을 그대로 둔다.
    fn rerender(&mut self) {
        let (w, h) = image::display_size(
            self.info.width,
            self.info.height,
            self.cfg.scale_percent,
            dpi_scale(self.dpi),
        );
        let Ok(bytes) = fs::read(&self.character) else {
            return;
        };
        let Ok(anim) = image::render(&bytes, w, h) else {
            return;
        };
        let Some(surface) = Surface::new(w, h) else {
            return;
        };
        let r = self.window_rect();
        self.anim = anim;
        self.surface = surface;
        self.present_current(Some(POINT {
            x: r.left,
            y: r.top,
        }));
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        // 클릭해도 타이핑 중인 창의 포커스를 빼앗지 않는다
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as LRESULT,
        // 완전히 투명한 픽셀은 시스템이 알아서 뒤로 통과시키고, 캐릭터 픽셀만 여기로 온다
        WM_NCHITTEST => return HTCLIENT as LRESULT,
        WM_LBUTTONDOWN => {
            if with_app(|a| a.begin_drag()).unwrap_or(false) {
                unsafe {
                    SetCapture(hwnd);
                }
            }
            return 0;
        }
        WM_MOUSEMOVE => {
            with_app(|a| a.drag_move());
            return 0;
        }
        WM_LBUTTONUP => {
            unsafe {
                ReleaseCapture();
            }
            with_app(|a| a.end_drag());
            return 0;
        }
        WM_CAPTURECHANGED => {
            with_app(|a| a.end_drag());
            return 0;
        }
        WM_RBUTTONUP => {
            show_menu(hwnd);
            return 0;
        }
        hook::WM_TYPED => {
            with_app(|a| a.on_typed());
            return 0;
        }
        WM_TIMER if wparam == TIMER_ANIM => {
            with_app(|a| a.on_timer());
            return 0;
        }
        WM_DPICHANGED => {
            let dpi = (wparam & 0xFFFF) as u32;
            with_app(|a| a.on_dpi_changed(dpi));
            return 0;
        }
        WM_DISPLAYCHANGE => {
            with_app(|a| a.ensure_visible());
        }
        WM_DESTROY => {
            unsafe {
                PostQuitMessage(0);
            }
            return 0;
        }
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// 캐릭터 오른쪽 클릭 메뉴 (테스트 빌드: 위치 초기화 · 종료. 6단계에서 디자인대로 채운다).
fn show_menu(hwnd: HWND) {
    let reset = wide("위치 초기화");
    let exit = wide("종료");
    let cmd = unsafe {
        let menu = CreatePopupMenu();
        AppendMenuW(menu, MF_STRING, MENU_RESET_POSITION, reset.as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        AppendMenuW(menu, MF_STRING, MENU_EXIT, exit.as_ptr());
        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        // 메뉴가 바깥 클릭으로 닫히려면 잠깐 앞으로 와야 한다 (Windows 메뉴 규칙)
        SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
            pt.x,
            pt.y,
            0,
            hwnd,
            null(),
        );
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(menu);
        cmd as usize
    };
    match cmd {
        MENU_RESET_POSITION => {
            with_app(|a| a.reset_position());
        }
        MENU_EXIT => {
            // 창이 사라지기 전에 위치를 저장한다
            with_app(|a| a.save_position());
            unsafe {
                DestroyWindow(hwnd);
            }
        }
        _ => {}
    }
}

fn dpi_scale(dpi: u32) -> f64 {
    f64::from(dpi) / 96.0
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn message(text: &str) {
    let text = wide(text);
    let title = wide(APP_TITLE);
    unsafe {
        MessageBoxW(
            null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}
