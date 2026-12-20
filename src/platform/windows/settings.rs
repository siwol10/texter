//! 설정 창 (PLAN.md §5.7, 디자인 "Windows · 설정 창").
//!
//! - 열 때 만들고 닫으면 메모리에서 해제한다. 저장 버튼 없이 바꾸는 즉시 적용 · 저장.
//! - 두 칸 구성: 왼쪽 캐릭터 · 표시 / 오른쪽 반응 속도 · 일반.
//! - 카드 배경과 제목은 직접 그리고, 입력은 Windows 기본 컨트롤(트랙바 · 에디트 · 버튼)을 쓴다.
//!   켬/끔 스위치, 미리보기, 상태 칩은 직접 그린다.
//! - 화면 배율이 다른 모니터로 옮기면 그 배율로 창을 다시 만든다.

use std::cell::Cell;
use std::ptr::{null, null_mut};

use texter::core::anim::Phase;
use texter::core::config::{Position, MAX_MULT_RANGE, MIN_MULT_RANGE, SCALE_MAX, SCALE_MIN};
use texter::core::image;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreatePen, DeleteObject, DrawTextW, Ellipse, EndPaint, FillRect, GetStockObject,
    InvalidateRect, LineTo, MonitorFromPoint, MoveToEx, Polyline, RoundRect, SelectObject,
    SetBkColor, SetBkMode, SetTextColor, DT_CENTER, DT_LEFT, DT_SINGLELINE, DT_VCENTER,
    DT_WORDBREAK, HBRUSH, HDC, HFONT, MONITOR_DEFAULTTOPRIMARY, NULL_BRUSH, PAINTSTRUCT, PS_DASH,
    PS_SOLID, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::{
    DRAWITEMSTRUCT, ODS_FOCUS, PBM_SETPOS, PBM_SETRANGE32, TBM_SETLINESIZE, TBM_SETPAGESIZE,
    TBM_SETPOS, TBM_SETRANGEMAX, TBM_SETRANGEMIN, TB_ENDTRACK,
};
use windows_sys::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, GetDpiForMonitor, MDT_EFFECTIVE_DPI,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, GetFocus, SetFocus};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetDlgCtrlID, GetDlgItem, GetWindowRect,
    GetWindowTextW, KillTimer, LoadCursorW, PostMessageW, RegisterClassExW, SendMessageW,
    SetCursor, SetForegroundWindow, SetTimer, SetWindowPos, SetWindowTextW, ShowWindow,
    SystemParametersInfoW, IDC_ARROW, IDC_HAND, SPI_GETWORKAREA, SWP_NOACTIVATE, SWP_NOZORDER,
    SW_HIDE, SW_RESTORE, SW_SHOW, SW_SHOWNORMAL, WM_CLOSE, WM_COMMAND, WM_CTLCOLORBTN,
    WM_CTLCOLORSTATIC, WM_DPICHANGED, WM_DRAWITEM, WM_ERASEBKGND, WM_HSCROLL, WM_NCDESTROY,
    WM_PAINT, WM_SETCURSOR, WM_SETFONT, WM_TIMER, WNDCLASSEXW, WS_CAPTION, WS_CHILD,
    WS_CLIPCHILDREN, WS_EX_CLIENTEDGE, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU, WS_TABSTOP,
    WS_VISIBLE,
};

use super::gfx::{self, rgb};
use super::{wide, with_app, App, Deferred, WM_REOPEN_SETTINGS};

const CLASS_NAME: &str = "texter.settings";
const GITHUB_URL: &str = "https://github.com/siwol10/texter";

// ---- 색 (디자인의 Windows 팔레트) ----
const C_WINDOW: u32 = 0xF3F3F3;
const C_CARD: u32 = 0xFFFFFF;
const C_PANEL: u32 = 0xF7F7F7;
const C_FOOTER: u32 = 0xEEEEEE;
const C_BANNER: u32 = 0xE8F1FB;
const C_BORDER: u32 = 0xE5E5E5;
const C_TEXT: u32 = 0x1A1A1A;
const C_MUTED: u32 = 0x5C5C5C;
const C_ACCENT: u32 = 0x005FB8;
const C_BANNER_TEXT: u32 = 0x0B3A6E;

// ---- 컨트롤 스타일 (Windows SDK 값) ----
const SS_RIGHT: u32 = 0x2;
const SS_OWNERDRAW: u32 = 0xD;
const SS_NOTIFY: u32 = 0x100;
const SS_LEFTNOWORDWRAP: u32 = 0xC;
const SS_ENDELLIPSIS: u32 = 0x4000;
const BS_OWNERDRAW: u32 = 0xB;
const ES_AUTOHSCROLL: u32 = 0x80;
const TBS_NOTICKS: u32 = 0x10;
const TBM_GETPOS: u32 = 0x400;
const BN_CLICKED: u32 = 0;
const EN_KILLFOCUS: u32 = 0x200;
const EN_CHANGE: u32 = 0x300;
const IDOK: i32 = 1;
const IDCANCEL: i32 = 2;

// ---- 컨트롤 id ----
const ID_BANNER: i32 = 90;
const ID_PREVIEW: i32 = 100;
const ID_NAME: i32 = 101;
const ID_INFO: i32 = 102;
const ID_PREVIEW_BTN: i32 = 103;
const ID_FILE: i32 = 104;
const ID_HINT: i32 = 105;
const ID_SCALE_LABEL: i32 = 110;
const ID_SCALE_VALUE: i32 = 111;
const ID_SCALE: i32 = 112;
const ID_LOCK_LABEL: i32 = 113;
const ID_LOCK_DESC: i32 = 114;
const ID_LOCK_WORD: i32 = 115;
const ID_LOCK: i32 = 116;
const ID_RESET_DESC: i32 = 117;
const ID_RESET_POS: i32 = 118;
const ID_BASE_LABEL: i32 = 120;
const ID_BASE_VALUE: i32 = 121;
const ID_BASE: i32 = 122;
const ID_BASE_DESC: i32 = 123;
const ID_TEST_LABEL: i32 = 124;
const ID_TEST: i32 = 125;
const ID_CHIP: i32 = 126;
const ID_RATE: i32 = 127;
const ID_MULT: i32 = 128;
const ID_BAR: i32 = 129;
const ID_MIN_LABEL: i32 = 130;
const ID_MAX_LABEL: i32 = 131;
const ID_NOTE: i32 = 132;
const ID_ADV: i32 = 133;
const ID_MIN_CAP: i32 = 134;
const ID_MIN: i32 = 135;
const ID_MAX_CAP: i32 = 136;
const ID_MAX: i32 = 137;
const ID_AUTO_LABEL: i32 = 140;
const ID_AUTO_WORD: i32 = 141;
const ID_AUTO: i32 = 142;
const ID_PAUSE_LABEL: i32 = 143;
const ID_PAUSE_DESC: i32 = 144;
const ID_PAUSE_WORD: i32 = 145;
const ID_PAUSE: i32 = 146;
const ID_MOUSE_LABEL: i32 = 147;
const ID_MOUSE_DESC: i32 = 148;
const ID_MOUSE_WORD: i32 = 149;
const ID_MOUSE: i32 = 160;
const ID_FOOTER: i32 = 150;
const ID_GITHUB: i32 = 151;
const ID_DEFAULTS: i32 = 152;

const TIMER_METER: usize = 1;
const TIMER_PREVIEW: usize = 2;
const TIMER_SCALE: usize = 3;

/// 창 안쪽 크기 (논리 픽셀). 첫 실행 안내가 있으면 위로 `BANNER_H` 만큼 커진다.
const CLIENT_W: i32 = 760;
const CLIENT_H: i32 = 710;
const BANNER_H: i32 = 64;

thread_local! {
    /// 메인 루프의 IsDialogMessage(Tab · Esc 처리)용. 상태를 빌리지 않고 읽는다.
    pub static HWND_CELL: Cell<HWND> = const { Cell::new(null_mut()) };
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Region {
    Card,
    Panel,
    Footer,
    Banner,
}

fn region(id: i32) -> Region {
    match id {
        ID_BANNER => Region::Banner,
        ID_TEST_LABEL | ID_CHIP | ID_RATE | ID_MULT | ID_MIN_LABEL | ID_MAX_LABEL | ID_NOTE => {
            Region::Panel
        }
        ID_FOOTER | ID_GITHUB | ID_DEFAULTS => Region::Footer,
        _ => Region::Card,
    }
}

fn text_color(id: i32) -> u32 {
    match id {
        ID_BANNER => C_BANNER_TEXT,
        ID_GITHUB => C_ACCENT,
        ID_INFO | ID_HINT | ID_SCALE_VALUE | ID_LOCK_DESC | ID_LOCK_WORD | ID_RESET_DESC
        | ID_BASE_VALUE | ID_BASE_DESC | ID_RATE | ID_MIN_LABEL | ID_MAX_LABEL | ID_NOTE
        | ID_MIN_CAP | ID_MAX_CAP | ID_AUTO_WORD | ID_PAUSE_DESC | ID_PAUSE_WORD
        | ID_MOUSE_DESC | ID_MOUSE_WORD | ID_FOOTER => C_MUTED,
        _ => C_TEXT,
    }
}

struct Fonts {
    normal: HFONT,
    small: HFONT,
    tiny: HFONT,
    bold: HFONT,
    heading: HFONT,
}

pub struct Settings {
    pub hwnd: HWND,
    dpi: u32,
    /// 위쪽 여백 (첫 실행 안내가 있으면 BANNER_H).
    oy: i32,
    fonts: Fonts,
    brushes: [HBRUSH; 5],
    adv_open: bool,
    preview_playing: bool,
    preview_frame: usize,
}

impl Drop for Settings {
    fn drop(&mut self) {
        unsafe {
            for f in [
                self.fonts.normal,
                self.fonts.small,
                self.fonts.tiny,
                self.fonts.bold,
                self.fonts.heading,
            ] {
                DeleteObject(f);
            }
            for b in self.brushes {
                DeleteObject(b);
            }
        }
        HWND_CELL.with(|c| c.set(null_mut()));
    }
}

/// 설정 창을 연다. 이미 열려 있으면 앞으로 가져온다.
pub fn open(app: &mut App, first_run: bool) {
    if let Some(s) = &app.settings {
        unsafe {
            ShowWindow(s.hwnd, SW_RESTORE);
            SetForegroundWindow(s.hwnd);
        }
        return;
    }
    match create(app, first_run) {
        Ok(s) => {
            HWND_CELL.with(|c| c.set(s.hwnd));
            app.settings = Some(s);
            refresh_all(app);
            if let Some(s) = &app.settings {
                unsafe {
                    ShowWindow(s.hwnd, SW_SHOWNORMAL);
                    SetForegroundWindow(s.hwnd);
                }
            }
        }
        Err(e) => super::message(&e),
    }
}

fn create(app: &App, first_run: bool) -> Result<Settings, String> {
    let oy = if first_run { BANNER_H } else { 0 };
    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;

    // 위치: 기억한 곳(화면 안이면), 아니면 주 모니터 가운데
    let anchor = app
        .cfg
        .settings_position
        .filter(|p| super::character::is_on_screen(p.x, p.y, 200, 100));
    let probe = anchor.map_or(POINT { x: 0, y: 0 }, |p| POINT { x: p.x, y: p.y });
    let dpi = monitor_dpi(probe);
    let s = |v: i32| v * dpi as i32 / 96;
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: s(CLIENT_W),
        bottom: s(CLIENT_H + oy),
    };
    unsafe {
        AdjustWindowRectExForDpi(&mut rect, style, 0, 0, dpi);
    }
    let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
    let pos = anchor.map_or_else(
        || {
            let mut work: RECT = unsafe { std::mem::zeroed() };
            unsafe {
                SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut work as *mut RECT).cast(), 0);
            }
            POINT {
                x: work.left + (work.right - work.left - w) / 2,
                y: work.top + ((work.bottom - work.top - h) / 2).max(0),
            }
        },
        |p| POINT { x: p.x, y: p.y },
    );

    let class = wide(CLASS_NAME);
    let title = wide("texter 설정");
    let hwnd = unsafe {
        let instance = GetModuleHandleW(null());
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hIcon: app.icon_big,
            hIconSm: app.icon_small,
            lpszClassName: class.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassExW(&wc);
        CreateWindowExW(
            0,
            class.as_ptr(),
            title.as_ptr(),
            style,
            pos.x,
            pos.y,
            w,
            h,
            null_mut(),
            null_mut(),
            instance,
            null(),
        )
    };
    if hwnd.is_null() {
        return Err("설정 창을 만들 수 없어요.".into());
    }
    let fonts = Fonts {
        normal: gfx::font(13, 400, dpi),
        small: gfx::font(12, 400, dpi),
        tiny: gfx::font(11, 400, dpi),
        bold: gfx::font(13, 600, dpi),
        heading: gfx::font(14, 600, dpi),
    };
    let st = Settings {
        hwnd,
        dpi,
        oy,
        fonts,
        brushes: [
            gfx::brush(C_WINDOW),
            gfx::brush(C_CARD),
            gfx::brush(C_PANEL),
            gfx::brush(C_FOOTER),
            gfx::brush(C_BANNER),
        ],
        adv_open: false,
        preview_playing: false,
        preview_frame: 0,
    };
    st.build(first_run);
    Ok(st)
}

fn monitor_dpi(p: POINT) -> u32 {
    let mut x = 96;
    let mut y = 96;
    unsafe {
        let mon = MonitorFromPoint(p, MONITOR_DEFAULTTOPRIMARY);
        GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut x, &mut y);
    }
    x.max(96)
}

enum Font {
    Normal,
    Small,
    Tiny,
    Bold,
}

impl Settings {
    fn s(&self, v: i32) -> i32 {
        v * self.dpi as i32 / 96
    }

    fn brush(&self, r: Region) -> HBRUSH {
        match r {
            Region::Card => self.brushes[1],
            Region::Panel => self.brushes[2],
            Region::Footer => self.brushes[3],
            Region::Banner => self.brushes[4],
        }
    }

    fn item(&self, id: i32) -> HWND {
        unsafe { GetDlgItem(self.hwnd, id) }
    }

    #[allow(clippy::too_many_arguments)]
    fn add(
        &self,
        class: &str,
        text: &str,
        style: u32,
        ex: u32,
        r: (i32, i32, i32, i32),
        id: i32,
        font: Font,
    ) -> HWND {
        let class = wide(class);
        let text = wide(text);
        let y = r.1 + self.oy;
        let f = match font {
            Font::Normal => self.fonts.normal,
            Font::Small => self.fonts.small,
            Font::Tiny => self.fonts.tiny,
            Font::Bold => self.fonts.bold,
        };
        unsafe {
            let h = CreateWindowExW(
                ex,
                class.as_ptr(),
                text.as_ptr(),
                WS_CHILD | WS_VISIBLE | style,
                self.s(r.0),
                self.s(y),
                self.s(r.2),
                self.s(r.3),
                self.hwnd,
                id as usize as _,
                GetModuleHandleW(null()),
                null(),
            );
            SendMessageW(h, WM_SETFONT, f as usize, 1);
            h
        }
    }

    fn label(&self, id: i32, text: &str, r: (i32, i32, i32, i32), font: Font) {
        self.add("STATIC", text, 0, 0, r, id, font);
    }

    fn right_label(&self, id: i32, text: &str, r: (i32, i32, i32, i32), font: Font) {
        self.add("STATIC", text, SS_RIGHT, 0, r, id, font);
    }

    fn button(&self, id: i32, text: &str, r: (i32, i32, i32, i32)) {
        self.add("BUTTON", text, WS_TABSTOP, 0, r, id, Font::Normal);
    }

    fn toggle(&self, id: i32, r: (i32, i32, i32, i32)) {
        self.add(
            "BUTTON",
            "",
            WS_TABSTOP | BS_OWNERDRAW,
            0,
            r,
            id,
            Font::Normal,
        );
    }

    fn trackbar(&self, id: i32, r: (i32, i32, i32, i32), min: i32, max: i32) {
        let h = self.add(
            "msctls_trackbar32",
            "",
            WS_TABSTOP | TBS_NOTICKS,
            0,
            r,
            id,
            Font::Normal,
        );
        unsafe {
            SendMessageW(h, TBM_SETRANGEMIN, 0, min as isize);
            SendMessageW(h, TBM_SETRANGEMAX, 1, max as isize);
            SendMessageW(h, TBM_SETLINESIZE, 0, 1);
            SendMessageW(h, TBM_SETPAGESIZE, 0, 2);
        }
    }

    /// 디자인 좌표 그대로 컨트롤을 만든다 (논리 픽셀, 첫 실행 안내만큼 아래로).
    fn build(&self, first_run: bool) {
        if first_run {
            // 안내 문구는 안내 영역(20,12)~(740,60) 안에 그린다 (y 는 oy 를 빼서 맞춤)
            self.label(
                ID_BANNER,
                "texter에 오신 걸 환영해요. 처음 실행하면 이 창이 자동으로 열려요. 캐릭터를 고르기 전까지는 화면에 아무것도 뜨지 않아요.",
                (52, 20 - self.oy, 676, 36),
                Font::Small,
            );
        }
        // 왼쪽: 캐릭터
        self.add(
            "STATIC",
            "",
            SS_OWNERDRAW,
            0,
            (36, 54, 268, 176),
            ID_PREVIEW,
            Font::Normal,
        );
        self.add(
            "STATIC",
            "",
            SS_LEFTNOWORDWRAP | SS_ENDELLIPSIS,
            0,
            (36, 242, 180, 18),
            ID_NAME,
            Font::Bold,
        );
        self.label(ID_INFO, "", (36, 261, 180, 16), Font::Small);
        self.button(ID_PREVIEW_BTN, "미리보기", (224, 244, 80, 30));
        self.button(ID_FILE, "파일 변경…", (36, 284, 268, 32));
        self.label(
            ID_HINT,
            "GIF · APNG · 애니메이션 WebP. 첫 프레임이 멈춰 있을 때의 모습이 돼요.",
            (36, 324, 268, 36),
            Font::Small,
        );
        // 왼쪽: 표시
        self.label(ID_SCALE_LABEL, "크기", (36, 434, 120, 18), Font::Normal);
        self.right_label(ID_SCALE_VALUE, "", (156, 434, 148, 18), Font::Small);
        self.trackbar(
            ID_SCALE,
            (30, 454, 280, 30),
            (SCALE_MIN / 5) as i32,
            (SCALE_MAX / 5) as i32,
        );
        self.label(ID_LOCK_LABEL, "위치 잠금", (36, 494, 170, 18), Font::Normal);
        self.label(
            ID_LOCK_DESC,
            "켜면 드래그해도 옮겨지지 않아요",
            (36, 512, 180, 16),
            Font::Small,
        );
        self.right_label(ID_LOCK_WORD, "", (220, 500, 36, 18), Font::Normal);
        self.toggle(ID_LOCK, (264, 499, 40, 20));
        self.label(
            ID_RESET_DESC,
            "캐릭터를 화면 오른쪽 아래로 옮겨요",
            (36, 542, 160, 34),
            Font::Small,
        );
        self.button(ID_RESET_POS, "위치 초기화", (200, 544, 104, 30));

        // 오른쪽: 반응 속도 (맨 위: 마우스 클릭 반응, 결정 #38)
        self.label(
            ID_MOUSE_LABEL,
            "마우스 클릭에도 반응",
            (352, 54, 250, 18),
            Font::Normal,
        );
        self.label(
            ID_MOUSE_DESC,
            "왼쪽 · 오른쪽 클릭도 타이핑처럼 세요",
            (352, 72, 280, 16),
            Font::Small,
        );
        self.right_label(ID_MOUSE_WORD, "", (640, 60, 36, 18), Font::Normal);
        self.toggle(ID_MOUSE, (684, 59, 40, 20));
        self.label(
            ID_BASE_LABEL,
            "기준 속도",
            (352, 112, 120, 18),
            Font::Normal,
        );
        self.right_label(ID_BASE_VALUE, "", (472, 112, 252, 18), Font::Small);
        self.trackbar(ID_BASE, (346, 132, 384, 30), 4, 20);
        self.label(
            ID_BASE_DESC,
            "이 속도로 칠 때 원래 속도로 움직여요. 낮출수록 천천히 쳐도 빨리 움직여요.",
            (352, 164, 372, 34),
            Font::Small,
        );
        self.label(
            ID_TEST_LABEL,
            "여기에 타이핑해서 확인해 보세요",
            (364, 216, 348, 18),
            Font::Bold,
        );
        self.add(
            "EDIT",
            "",
            WS_TABSTOP | ES_AUTOHSCROLL,
            WS_EX_CLIENTEDGE,
            (364, 238, 348, 28),
            ID_TEST,
            Font::Normal,
        );
        self.add(
            "STATIC",
            "",
            SS_OWNERDRAW,
            0,
            (364, 274, 64, 20),
            ID_CHIP,
            Font::Small,
        );
        self.label(ID_RATE, "", (436, 276, 160, 16), Font::Small);
        self.right_label(ID_MULT, "", (596, 276, 116, 16), Font::Bold);
        let bar = self.add(
            "msctls_progress32",
            "",
            0,
            0,
            (364, 300, 348, 6),
            ID_BAR,
            Font::Normal,
        );
        unsafe {
            SendMessageW(bar, PBM_SETRANGE32, 0, 1000);
        }
        self.label(ID_MIN_LABEL, "", (364, 310, 100, 14), Font::Tiny);
        self.right_label(ID_MAX_LABEL, "", (612, 310, 100, 14), Font::Tiny);
        self.label(
            ID_NOTE,
            "입력이 0.6초 멈추면, 한 바퀴를 마저 돌고 첫 프레임에서 멈춰요.",
            (364, 328, 348, 28),
            Font::Small,
        );
        self.button(ID_ADV, "고급 설정 ▾", (352, 370, 120, 26));
        self.label(
            ID_MIN_CAP,
            "가장 느릴 때 (0.1~3배)",
            (352, 404, 176, 16),
            Font::Small,
        );
        self.add(
            "EDIT",
            "",
            WS_TABSTOP | ES_AUTOHSCROLL,
            WS_EX_CLIENTEDGE,
            (352, 422, 176, 28),
            ID_MIN,
            Font::Normal,
        );
        self.label(
            ID_MAX_CAP,
            "가장 빠를 때 (1~10배)",
            (548, 404, 176, 16),
            Font::Small,
        );
        self.add(
            "EDIT",
            "",
            WS_TABSTOP | ES_AUTOHSCROLL,
            WS_EX_CLIENTEDGE,
            (548, 422, 176, 28),
            ID_MAX,
            Font::Normal,
        );

        // 오른쪽: 일반
        self.label(
            ID_AUTO_LABEL,
            "Windows 시작 시 자동 실행",
            (352, 524, 250, 18),
            Font::Normal,
        );
        self.right_label(ID_AUTO_WORD, "", (640, 524, 36, 18), Font::Normal);
        self.toggle(ID_AUTO, (684, 523, 40, 20));
        self.label(
            ID_PAUSE_LABEL,
            "반응 일시정지",
            (352, 570, 250, 18),
            Font::Normal,
        );
        self.label(
            ID_PAUSE_DESC,
            "켜면 입력해도 캐릭터가 움직이지 않아요",
            (352, 588, 280, 16),
            Font::Small,
        );
        self.right_label(ID_PAUSE_WORD, "", (640, 576, 36, 18), Font::Normal);
        self.toggle(ID_PAUSE, (684, 575, 40, 20));

        // 아래: 바닥글
        let footer = format!(
            "변경 사항은 바로 저장돼요 · texter {} ·",
            env!("CARGO_PKG_VERSION")
        );
        self.add(
            "STATIC",
            &footer,
            SS_LEFTNOWORDWRAP,
            0,
            (20, 678, 300, 18),
            ID_FOOTER,
            Font::Small,
        );
        self.add(
            "STATIC",
            "GitHub",
            SS_NOTIFY,
            0,
            (322, 678, 60, 18),
            ID_GITHUB,
            Font::Small,
        );
        self.button(ID_DEFAULTS, "기본값으로 되돌리기", (568, 671, 172, 30));
        self.set_adv(false);
    }

    fn set_text(&self, id: i32, text: &str) {
        let t = wide(text);
        unsafe {
            SetWindowTextW(self.item(id), t.as_ptr());
        }
    }

    fn show(&self, id: i32, visible: bool) {
        unsafe {
            ShowWindow(self.item(id), if visible { SW_SHOW } else { SW_HIDE });
        }
    }

    fn redraw(&self, id: i32) {
        unsafe {
            InvalidateRect(self.item(id), null(), 0);
        }
    }

    fn set_adv(&self, open: bool) {
        for id in [ID_MIN_CAP, ID_MIN, ID_MAX_CAP, ID_MAX] {
            self.show(id, open);
        }
        self.set_text(
            ID_ADV,
            if open {
                "고급 설정 ▴"
            } else {
                "고급 설정 ▾"
            },
        );
    }

    pub fn redraw_preview(&self) {
        self.redraw(ID_PREVIEW);
    }

    /// 타이핑이 이어지는 동안 상태 표시를 자주 갱신한다.
    pub fn start_meter(&self) {
        unsafe {
            SetTimer(self.hwnd, TIMER_METER, 100, None);
        }
    }

    // ---- 그리기 ----

    fn paint(&self, hdc: HDC) {
        let s = |v: i32| self.s(v);
        let oy = self.oy;
        unsafe {
            let mut client: RECT = std::mem::zeroed();
            windows_sys::Win32::UI::WindowsAndMessaging::GetClientRect(self.hwnd, &mut client);
            FillRect(hdc, &client, self.brushes[0]);
            SetBkMode(hdc, TRANSPARENT as i32);

            if oy > 0 {
                self.round_box(hdc, (20, 12, 740, 60), C_BANNER, 0xC3DAF3, 6);
            }
            // 카드
            for (x0, y0, x1, y1) in [
                (20, 38, 320, 378),
                (20, 418, 320, 588),
                (336, 38, 740, 468),
                (336, 508, 740, 636),
            ] {
                self.round_box(hdc, (x0, y0 + oy, x1, y1 + oy), C_CARD, C_BORDER, 8);
            }
            // 테스트 영역
            self.round_box(hdc, (352, 204 + oy, 724, 360 + oy), C_PANEL, C_BORDER, 6);
            // 구분선: 마우스 클릭 반응 아래, 일반 카드 가운데
            let pen = CreatePen(PS_SOLID, 1, rgb(0xEDEDED));
            let old = SelectObject(hdc, pen);
            MoveToEx(hdc, s(352), s(100 + oy), null_mut());
            LineTo(hdc, s(724), s(100 + oy));
            MoveToEx(hdc, s(352), s(558 + oy), null_mut());
            LineTo(hdc, s(724), s(558 + oy));
            SelectObject(hdc, old);
            DeleteObject(pen);
            // 바닥글 띠
            let band = RECT {
                left: 0,
                top: s(662 + oy),
                right: client.right,
                bottom: client.bottom,
            };
            FillRect(hdc, &band, self.brushes[3]);
            let pen = CreatePen(PS_SOLID, 1, rgb(C_BORDER));
            let old = SelectObject(hdc, pen);
            MoveToEx(hdc, 0, band.top, null_mut());
            LineTo(hdc, client.right, band.top);
            SelectObject(hdc, old);
            DeleteObject(pen);
            // 제목
            SelectObject(hdc, self.fonts.heading);
            SetTextColor(hdc, rgb(C_TEXT));
            for (text, x, y) in [
                ("캐릭터", 20, 12),
                ("표시", 20, 392),
                ("반응 속도", 336, 12),
                ("일반", 336, 482),
            ] {
                let t = wide(text);
                let mut r = RECT {
                    left: s(x),
                    top: s(y + oy),
                    right: s(x + 300),
                    bottom: s(y + oy + 22),
                };
                DrawTextW(
                    hdc,
                    t.as_ptr(),
                    -1,
                    &mut r,
                    DT_LEFT | DT_SINGLELINE | DT_VCENTER,
                );
            }
        }
    }

    fn round_box(&self, hdc: HDC, r: (i32, i32, i32, i32), fill: u32, border: u32, radius: i32) {
        let s = |v: i32| self.s(v);
        unsafe {
            let b = gfx::brush(fill);
            let p = CreatePen(PS_SOLID, 1, rgb(border));
            let ob = SelectObject(hdc, b);
            let op = SelectObject(hdc, p);
            RoundRect(
                hdc,
                s(r.0),
                s(r.1),
                s(r.2),
                s(r.3),
                s(radius * 2),
                s(radius * 2),
            );
            SelectObject(hdc, ob);
            SelectObject(hdc, op);
            DeleteObject(b);
            DeleteObject(p);
        }
    }

    fn draw_text(&self, hdc: HDC, text: &str, mut r: RECT, font: HFONT, color: u32, flags: u32) {
        let t = wide(text);
        unsafe {
            SelectObject(hdc, font);
            SetTextColor(hdc, rgb(color));
            SetBkMode(hdc, TRANSPARENT as i32);
            DrawTextW(hdc, t.as_ptr(), -1, &mut r, flags);
        }
    }

    fn draw_toggle(&self, hdc: HDC, rc: RECT, on: bool, focused: bool) {
        let (fill, border, knob) = if on {
            (C_ACCENT, C_ACCENT, 0xFFFFFF)
        } else {
            (0xFFFFFF, 0x8A8A8A, 0x5C5C5C)
        };
        unsafe {
            FillRect(hdc, &rc, self.brushes[1]);
            let (w, h) = (rc.right - rc.left, rc.bottom - rc.top);
            let b = gfx::brush(fill);
            let p = CreatePen(PS_SOLID, 1, rgb(border));
            let ob = SelectObject(hdc, b);
            let op = SelectObject(hdc, p);
            RoundRect(hdc, rc.left, rc.top, rc.right, rc.bottom, h, h);
            SelectObject(hdc, ob);
            SelectObject(hdc, op);
            DeleteObject(b);
            DeleteObject(p);
            let d = h * 12 / 20;
            let pad = (h - d) / 2;
            let x = if on {
                rc.left + w - pad - d
            } else {
                rc.left + pad
            };
            let kb = gfx::brush(knob);
            let kp = CreatePen(PS_SOLID, 1, rgb(knob));
            let ob = SelectObject(hdc, kb);
            let op = SelectObject(hdc, kp);
            Ellipse(hdc, x, rc.top + pad, x + d, rc.top + pad + d);
            SelectObject(hdc, ob);
            SelectObject(hdc, op);
            DeleteObject(kb);
            DeleteObject(kp);
            if focused {
                let fp = CreatePen(PS_DASH, 1, rgb(C_TEXT));
                let op = SelectObject(hdc, fp);
                let ob = SelectObject(hdc, GetStockObject(NULL_BRUSH));
                RoundRect(hdc, rc.left, rc.top, rc.right, rc.bottom, h, h);
                SelectObject(hdc, op);
                SelectObject(hdc, ob);
                DeleteObject(fp);
            }
        }
    }

    fn draw_chip(&self, hdc: HDC, rc: RECT, label: &str) {
        let (bg, fg) = match label {
            "재생" => (0xD6E8FA, 0x003E92),
            "마무리" => (0xFDEBD3, 0x7A4100),
            _ => (0xEBEBEB, 0x3B3B3B),
        };
        unsafe {
            FillRect(hdc, &rc, self.brushes[2]);
            let b = gfx::brush(bg);
            let p = CreatePen(PS_SOLID, 1, rgb(bg));
            let ob = SelectObject(hdc, b);
            let op = SelectObject(hdc, p);
            let h = rc.bottom - rc.top;
            RoundRect(hdc, rc.left, rc.top, rc.right, rc.bottom, h, h);
            SelectObject(hdc, ob);
            SelectObject(hdc, op);
            DeleteObject(b);
            DeleteObject(p);
        }
        self.draw_text(
            hdc,
            label,
            rc,
            self.fonts.small,
            fg,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
    }

    fn draw_preview(&self, hdc: HDC, rc: RECT, app: &App) {
        unsafe {
            FillRect(hdc, &rc, self.brushes[1]);
        }
        let Some(c) = app.character.as_ref().filter(|_| !app.loading) else {
            self.draw_empty(hdc, rc, app.loading);
            return;
        };
        // 체크무늬 배경 (투명 영역 표시)
        let cell = self.s(8).max(4);
        let light = gfx::brush(0xEDEDED);
        let mut y = rc.top;
        let mut row = 0;
        while y < rc.bottom {
            let mut x = rc.left + if row % 2 == 0 { 0 } else { cell };
            while x < rc.right {
                let r = RECT {
                    left: x,
                    top: y,
                    right: (x + cell).min(rc.right),
                    bottom: (y + cell).min(rc.bottom),
                };
                unsafe {
                    FillRect(hdc, &r, light);
                }
                x += cell * 2;
            }
            y += cell;
            row += 1;
        }
        unsafe {
            DeleteObject(light);
        }
        // 캐릭터: 넘치면 비율 유지해 줄이고, 작으면 원래 크기로 가운데
        let (fw, fh) = (c.anim.width as i32, c.anim.height as i32);
        let (bw, bh) = (
            rc.right - rc.left - self.s(16),
            rc.bottom - rc.top - self.s(16),
        );
        let k = (bw as f64 / fw as f64).min(bh as f64 / fh as f64).min(1.0);
        let (dw, dh) = ((fw as f64 * k) as i32, (fh as f64 * k) as i32);
        let dst = RECT {
            left: rc.left + (rc.right - rc.left - dw) / 2,
            top: rc.top + (rc.bottom - rc.top - dh) / 2,
            right: rc.left + (rc.right - rc.left - dw) / 2 + dw,
            bottom: rc.top + (rc.bottom - rc.top - dh) / 2 + dh,
        };
        let pixels = if self.preview_playing {
            &c.anim.frames[self.preview_frame % c.anim.frames.len()].pixels
        } else {
            c.current_frame()
        };
        gfx::draw_premultiplied(hdc, c.anim.width, c.anim.height, pixels, dst);
    }

    fn draw_empty(&self, hdc: HDC, rc: RECT, loading: bool) {
        unsafe {
            let fill = gfx::brush(0xFAFAFA);
            let pen = CreatePen(PS_DASH, 1, rgb(0xB9BEC4));
            let ob = SelectObject(hdc, fill);
            let op = SelectObject(hdc, pen);
            RoundRect(
                hdc,
                rc.left,
                rc.top,
                rc.right,
                rc.bottom,
                self.s(12),
                self.s(12),
            );
            SelectObject(hdc, ob);
            SelectObject(hdc, op);
            DeleteObject(fill);
            DeleteObject(pen);
        }
        let cx = (rc.left + rc.right) / 2;
        if loading {
            self.draw_text(
                hdc,
                "불러오는 중…",
                rc,
                self.fonts.normal,
                C_MUTED,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
            return;
        }
        // 그림 아이콘
        let s = |v: i32| self.s(v);
        let top = rc.top + s(30);
        unsafe {
            let pen = CreatePen(PS_SOLID, s(2).max(1), rgb(C_MUTED));
            let op = SelectObject(hdc, pen);
            let ob = SelectObject(hdc, GetStockObject(NULL_BRUSH));
            RoundRect(hdc, cx - s(18), top, cx + s(18), top + s(30), s(6), s(6));
            let pts = [
                POINT {
                    x: cx - s(18),
                    y: top + s(24),
                },
                POINT {
                    x: cx - s(6),
                    y: top + s(13),
                },
                POINT {
                    x: cx + s(3),
                    y: top + s(21),
                },
                POINT {
                    x: cx + s(9),
                    y: top + s(16),
                },
                POINT {
                    x: cx + s(18),
                    y: top + s(25),
                },
            ];
            Polyline(hdc, pts.as_ptr(), pts.len() as i32);
            SelectObject(hdc, op);
            SelectObject(hdc, ob);
            DeleteObject(pen);
        }
        let title = RECT {
            left: rc.left,
            top: top + s(40),
            right: rc.right,
            bottom: top + s(60),
        };
        self.draw_text(
            hdc,
            "아직 캐릭터가 없어요",
            title,
            self.fonts.bold,
            C_TEXT,
            DT_CENTER | DT_SINGLELINE,
        );
        let body = RECT {
            left: rc.left + s(16),
            top: top + s(62),
            right: rc.right - s(16),
            bottom: rc.bottom - s(6),
        };
        self.draw_text(
            hdc,
            "움직이는 이미지 파일을 하나 골라 주세요. 고르면 바로 화면에 나타나요.",
            body,
            self.fonts.small,
            C_MUTED,
            DT_CENTER | DT_WORDBREAK,
        );
    }
}

// ---- 상태 → 화면 ----

fn fmt_num(v: f64) -> String {
    let s = format!("{v:.1}");
    s.strip_suffix(".0").map(str::to_string).unwrap_or(s)
}

/// 모든 컨트롤을 지금 설정 · 캐릭터 상태에 맞춘다.
pub fn refresh_all(app: &App) {
    let Some(st) = &app.settings else { return };
    let cfg = &app.cfg;
    let has = app.character.is_some();

    // 캐릭터 카드
    st.show(ID_NAME, has);
    st.show(ID_INFO, has);
    st.show(ID_PREVIEW_BTN, has);
    st.set_text(
        ID_FILE,
        if has {
            "파일 변경…"
        } else {
            "파일 선택…"
        },
    );
    unsafe {
        EnableWindow(st.item(ID_FILE), (!app.loading) as i32);
    }
    if let Some(c) = &app.character {
        let name = cfg
            .character_name
            .clone()
            .unwrap_or_else(|| "캐릭터".into());
        st.set_text(ID_NAME, &name);
        let mb = c.anim.byte_size() as f64 / (1024.0 * 1024.0);
        st.set_text(
            ID_INFO,
            &format!(
                "{}×{} · {}프레임 · 약 {}MB",
                c.info.width,
                c.info.height,
                c.info.frames,
                fmt_num(mb)
            ),
        );
    }
    st.set_text(
        ID_PREVIEW_BTN,
        if st.preview_playing {
            "정지"
        } else {
            "미리보기"
        },
    );
    st.redraw_preview();

    // 표시
    let px = app
        .character
        .as_ref()
        .map(|c| image::display_size(c.info.width, c.info.height, cfg.scale_percent, 1.0).0);
    st.set_text(
        ID_SCALE_VALUE,
        &match px {
            Some(px) => format!("{}% · {}px", cfg.scale_percent, px),
            None => format!("{}%", cfg.scale_percent),
        },
    );
    unsafe {
        SendMessageW(
            st.item(ID_SCALE),
            TBM_SETPOS,
            1,
            (cfg.scale_percent / 5) as isize,
        );
        EnableWindow(st.item(ID_SCALE), has as i32);
        EnableWindow(st.item(ID_RESET_POS), has as i32);
    }
    st.set_text(ID_LOCK_WORD, if cfg.locked { "켬" } else { "끔" });
    st.redraw(ID_LOCK);

    // 반응 속도
    st.set_text(ID_MOUSE_WORD, if cfg.mouse_clicks { "켬" } else { "끔" });
    st.redraw(ID_MOUSE);
    st.set_text(
        ID_TEST_LABEL,
        if cfg.mouse_clicks {
            "여기에 타이핑하거나 클릭해서 확인해 보세요"
        } else {
            "여기에 타이핑해서 확인해 보세요"
        },
    );
    st.set_text(
        ID_BASE_VALUE,
        &format!(
            "{}타/초 · 분당 약 {}타",
            fmt_num(cfg.base_rate),
            (cfg.base_rate * 60.0).round()
        ),
    );
    unsafe {
        SendMessageW(
            st.item(ID_BASE),
            TBM_SETPOS,
            1,
            (cfg.base_rate * 2.0).round() as isize,
        );
    }
    st.set_text(ID_MIN_LABEL, &format!("{}배", fmt_num(cfg.min_mult)));
    st.set_text(ID_MAX_LABEL, &format!("{}배", fmt_num(cfg.max_mult)));
    // 입력 중인 칸은 건드리지 않는다 (치는 도중에 글자가 바뀌지 않게)
    let focus = unsafe { GetFocus() };
    if focus != st.item(ID_MIN) && focus != st.item(ID_MAX) {
        refresh_mult_edits(app);
    }

    // 일반
    st.set_text(ID_AUTO_WORD, if cfg.autostart { "켬" } else { "끔" });
    st.set_text(ID_PAUSE_WORD, if cfg.paused { "켬" } else { "끔" });
    st.redraw(ID_AUTO);
    st.redraw(ID_PAUSE);
    refresh_meter(app);
}

/// 상태 칩 · 현재 타속 · 재생 배율 · 막대.
pub fn refresh_meter(app: &App) {
    let Some(st) = &app.settings else { return };
    let m = app.meter();
    st.set_text(ID_RATE, &format!("현재 {:.1}타/초", m.rate));
    st.set_text(
        ID_MULT,
        &match m.mult {
            Some(x) => format!("재생 {x:.2}배"),
            None => "재생 –배".into(),
        },
    );
    let pos = m.mult.map_or(0.0, |x| {
        (x - app.cfg.min_mult) / (app.cfg.max_mult - app.cfg.min_mult) * 1000.0
    });
    unsafe {
        SendMessageW(
            st.item(ID_BAR),
            PBM_SETPOS,
            pos.clamp(0.0, 1000.0) as usize,
            0,
        );
    }
    st.redraw(ID_CHIP);
    if m.phase == Phase::Idle {
        unsafe {
            KillTimer(st.hwnd, TIMER_METER);
        }
    }
}

// ---- 사용자 조작 ----

fn on_command(app: &mut App, id: i32, code: u32) -> Option<Deferred> {
    match (id, code) {
        (ID_FILE, BN_CLICKED) => return Some(Deferred::PickFile),
        (ID_PREVIEW_BTN, BN_CLICKED) => {
            let st = app.settings.as_mut()?;
            st.preview_playing = !st.preview_playing;
            st.preview_frame = 0;
            let hwnd = st.hwnd;
            if st.preview_playing {
                unsafe {
                    SetTimer(hwnd, TIMER_PREVIEW, 1, None);
                }
            } else {
                unsafe {
                    KillTimer(hwnd, TIMER_PREVIEW);
                }
            }
            refresh_all(app);
        }
        (ID_LOCK, BN_CLICKED) => app.set_locked(!app.cfg.locked),
        (ID_RESET_POS, BN_CLICKED) => app.reset_position(),
        (ID_ADV, BN_CLICKED) => {
            let st = app.settings.as_mut()?;
            st.adv_open = !st.adv_open;
            st.set_adv(st.adv_open);
        }
        (ID_AUTO, BN_CLICKED) => {
            if let Err(e) = app.set_autostart(!app.cfg.autostart) {
                return Some(Deferred::Message(e));
            }
        }
        (ID_PAUSE, BN_CLICKED) => app.set_paused(!app.cfg.paused),
        (ID_MOUSE, BN_CLICKED) => app.set_mouse_clicks(!app.cfg.mouse_clicks),
        (ID_DEFAULTS, BN_CLICKED) => app.reset_defaults(),
        (ID_GITHUB, _) => return Some(Deferred::OpenUrl(GITHUB_URL)),
        // 치는 즉시 적용, 칸을 벗어나거나 Enter 를 누르면 잘못된 값은 되돌린다
        (ID_MIN | ID_MAX, EN_CHANGE) => apply_mult_edits(app, false),
        (ID_MIN | ID_MAX, EN_KILLFOCUS) => apply_mult_edits(app, true),
        (IDOK, _) => {
            apply_mult_edits(app, true);
            if let Some(st) = &app.settings {
                unsafe {
                    SetFocus(st.item(ID_TEST));
                }
            }
        }
        _ => {}
    }
    None
}

fn read_number(st: &Settings, id: i32) -> Option<f64> {
    let mut buf = [0u16; 32];
    let n = unsafe { GetWindowTextW(st.item(id), buf.as_mut_ptr(), buf.len() as i32) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
        .trim()
        .replace(',', ".")
        .parse()
        .ok()
}

fn refresh_mult_edits(app: &App) {
    if let Some(st) = &app.settings {
        st.set_text(ID_MIN, &fmt_num(app.cfg.min_mult));
        st.set_text(ID_MAX, &fmt_num(app.cfg.max_mult));
    }
}

/// 고급 설정의 최소 · 최대 배율. 두 칸이 모두 범위 안이고 최소 < 최대일 때만 적용한다.
/// `finished` 이면 (칸을 벗어남 · Enter) 적용되지 않은 칸을 지금 값으로 되돌린다.
fn apply_mult_edits(app: &mut App, finished: bool) {
    let Some(st) = &app.settings else { return };
    let min = read_number(st, ID_MIN).filter(|v| MIN_MULT_RANGE.contains(v));
    let max = read_number(st, ID_MAX).filter(|v| MAX_MULT_RANGE.contains(v));
    if let (Some(min), Some(max)) = (min, max) {
        let changed =
            (min - app.cfg.min_mult).abs() > 1e-9 || (max - app.cfg.max_mult).abs() > 1e-9;
        if min < max && changed {
            app.set_speed(app.cfg.base_rate, min, max);
        }
    }
    if finished {
        refresh_mult_edits(app);
    }
}

fn on_hscroll(app: &mut App, id: i32, code: u32) {
    let Some(st) = &app.settings else { return };
    let pos = unsafe { SendMessageW(st.item(id), TBM_GETPOS, 0, 0) } as i32;
    let done = code == TB_ENDTRACK;
    match id {
        ID_SCALE => {
            let pct = (pos * 5) as u32;
            let hwnd = st.hwnd;
            app.cfg.scale_percent = pct.clamp(SCALE_MIN, SCALE_MAX);
            // 다시 그리기는 잠깐 멈췄을 때 한 번만 (200ms)
            unsafe {
                SetTimer(hwnd, TIMER_SCALE, 200, None);
            }
            refresh_all(app);
            if done {
                app.save_config();
            }
        }
        ID_BASE => {
            let base = f64::from(pos) / 2.0;
            if (base - app.cfg.base_rate).abs() > f64::EPSILON {
                app.cfg.base_rate = base;
                refresh_all(app);
            }
            if done {
                app.save_config();
            }
        }
        _ => {}
    }
}

fn on_timer(app: &mut App, id: usize) {
    match id {
        TIMER_METER => refresh_meter(app),
        TIMER_SCALE => {
            if let Some(st) = &app.settings {
                unsafe {
                    KillTimer(st.hwnd, TIMER_SCALE);
                }
            }
            app.apply_scale();
        }
        TIMER_PREVIEW => {
            let delay = app.character.as_ref().map(|c| {
                let n = c.anim.frames.len();
                (n, c.anim.frames.iter().map(|f| f.delay).collect::<Vec<_>>())
            });
            let Some(st) = app.settings.as_mut() else {
                return;
            };
            let Some((n, delays)) = delay else {
                unsafe {
                    KillTimer(st.hwnd, TIMER_PREVIEW);
                }
                return;
            };
            st.preview_frame = (st.preview_frame + 1) % n.max(1);
            let d = texter::core::anim::normalize_delay(delays[st.preview_frame]);
            unsafe {
                SetTimer(st.hwnd, TIMER_PREVIEW, d.as_millis().max(16) as u32, None);
            }
            st.redraw_preview();
        }
        _ => {}
    }
}

fn on_ctlcolor(app: &App, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
    let st = app.settings.as_ref()?;
    let id = unsafe { GetDlgCtrlID(lparam as HWND) };
    let r = region(id);
    let hdc = wparam as HDC;
    let bg = match r {
        Region::Card => C_CARD,
        Region::Panel => C_PANEL,
        Region::Footer => C_FOOTER,
        Region::Banner => C_BANNER,
    };
    unsafe {
        SetTextColor(hdc, rgb(text_color(id)));
        SetBkColor(hdc, rgb(bg));
    }
    Some(st.brush(r) as LRESULT)
}

fn on_draw_item(app: &App, dis: &DRAWITEMSTRUCT) {
    let Some(st) = &app.settings else { return };
    let focused = dis.itemState & ODS_FOCUS != 0;
    match dis.CtlID as i32 {
        ID_PREVIEW => st.draw_preview(dis.hDC, dis.rcItem, app),
        ID_CHIP => st.draw_chip(dis.hDC, dis.rcItem, app.meter().label),
        ID_LOCK => st.draw_toggle(dis.hDC, dis.rcItem, app.cfg.locked, focused),
        ID_AUTO => st.draw_toggle(dis.hDC, dis.rcItem, app.cfg.autostart, focused),
        ID_PAUSE => st.draw_toggle(dis.hDC, dis.rcItem, app.cfg.paused, focused),
        ID_MOUSE => st.draw_toggle(dis.hDC, dis.rcItem, app.cfg.mouse_clicks, focused),
        _ => {}
    }
}

/// 창이 사라질 때: 위치를 기억하고 상태를 비운다.
fn on_destroyed(app: &mut App) {
    if let Some(st) = app.settings.take() {
        let mut r: RECT = unsafe { std::mem::zeroed() };
        unsafe {
            GetWindowRect(st.hwnd, &mut r);
        }
        if r.right > r.left {
            app.cfg.settings_position = Some(Position {
                x: r.left,
                y: r.top,
            });
            app.save_config();
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = unsafe { std::mem::zeroed() };
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            with_app(|a| {
                if let Some(st) = &a.settings {
                    st.paint(hdc);
                }
            });
            unsafe {
                EndPaint(hwnd, &ps);
            }
            return 0;
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
            if let Some(Some(r)) = with_app(|a| on_ctlcolor(a, wparam, lparam)) {
                return r;
            }
        }
        WM_DRAWITEM => {
            let dis = unsafe { &*(lparam as *const DRAWITEMSTRUCT) };
            with_app(|a| on_draw_item(a, dis));
            return 1;
        }
        WM_COMMAND => {
            let id = (wparam & 0xFFFF) as i32;
            let code = ((wparam >> 16) & 0xFFFF) as u32;
            if id == IDCANCEL {
                // Esc
                unsafe {
                    DestroyWindow(hwnd);
                }
                return 0;
            }
            if let Some(Some(d)) = with_app(|a| on_command(a, id, code)) {
                d.run();
            }
            return 0;
        }
        WM_HSCROLL => {
            let id = unsafe { GetDlgCtrlID(lparam as HWND) };
            let code = (wparam & 0xFFFF) as u32;
            with_app(|a| on_hscroll(a, id, code));
            return 0;
        }
        WM_TIMER => {
            with_app(|a| on_timer(a, wparam));
            return 0;
        }
        WM_SETCURSOR => {
            if unsafe { GetDlgCtrlID(wparam as HWND) } == ID_GITHUB {
                unsafe {
                    SetCursor(LoadCursorW(null_mut(), IDC_HAND));
                }
                return 1;
            }
        }
        WM_DPICHANGED => {
            // 다른 배율 모니터로 옮겨짐: 제안된 위치를 기억하고 그 배율로 다시 만든다
            let r = unsafe { &*(lparam as *const RECT) };
            let pos = Position {
                x: r.left,
                y: r.top,
            };
            with_app(|a| a.cfg.settings_position = Some(pos));
            unsafe {
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                PostMessageW(super::main_hwnd(), WM_REOPEN_SETTINGS, 0, 0);
            }
            return 0;
        }
        WM_CLOSE => {
            unsafe {
                DestroyWindow(hwnd);
            }
            return 0;
        }
        WM_NCDESTROY => {
            with_app(on_destroyed);
        }
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}
