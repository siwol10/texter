//! 전역 키 감지 (PLAN.md §5.1, §4.1).
//!
//! 전용 스레드에 저수준 키보드 훅(`WH_KEYBOARD_LL`)을 건다. 훅 콜백이 느리면 Windows 가
//! 훅을 떼어내므로, 콜백은 키 분류만 하고 바로 돌아간다. 타이핑으로 세는 키일 때만
//! UI 스레드에 메시지 하나(`WM_TYPED`)를 보낸다. 어떤 키였는지는 보내지도 저장하지도 않는다.
//!
//! 일시정지 중에는 훅 자체를 떼어 키 감지를 멈춘다.
//!
//! 마우스 클릭 반응(결정 #35~38)을 켜면 같은 스레드에 저수준 마우스 훅(`WH_MOUSE_LL`)을
//! 함께 건다. 이 훅은 마우스 이동마다 불리므로, 콜백은 왼쪽 · 오른쪽 버튼 "누름"이 아니면
//! 바로 넘긴다. 누름이면 화면 좌표만 실어 `WM_CLICKED` 하나를 보내고, 캐릭터 위 클릭인지는
//! UI 스레드가 판단한다 (콜백에서 다른 창에 묻지 않아야 시간 초과가 나지 않는다).
//! 끄면 마우스 훅을 떼어 자원을 전혀 쓰지 않는다.
//!
//! 감시: Windows 7 이후로는 훅 콜백이 시간 초과되면 알림 없이 훅이 떼어질 수 있다.
//! 1분마다 "사용자 입력은 있는데 10분 넘게 그 훅의 이벤트가 하나도 없음"이면 훅을 다시 건다.
//! (한쪽 장치만 쓰는 중에도 이렇게 보일 수 있지만, 다시 거는 비용은 거의 없다.)

use std::cell::RefCell;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use texter::core::keys::{windows_vk_kind, KeyFilter, Modifiers};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::SystemInformation::GetTickCount;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetLastInputInfo, LASTINPUTINFO, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, PostMessageW, PostThreadMessageW, SetTimer, SetWindowsHookExW,
    UnhookWindowsHookEx, HC_ACTION, HHOOK, KBDLLHOOKSTRUCT, MSG, MSLLHOOKSTRUCT, WH_KEYBOARD_LL,
    WH_MOUSE_LL, WM_APP, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_RBUTTONDOWN, WM_SYSKEYDOWN,
    WM_SYSKEYUP, WM_TIMER,
};

/// UI 스레드로 보내는 "타이핑 한 타" 메시지.
pub const WM_TYPED: u32 = WM_APP + 1;
/// UI 스레드로 보내는 "마우스 클릭 한 번" 메시지. lparam = 화면 좌표 (`pack_point`).
pub const WM_CLICKED: u32 = WM_APP + 6;
const WM_HOOK_ENABLE: u32 = WM_APP + 50;
const WM_HOOK_DISABLE: u32 = WM_APP + 51;
const WM_MOUSE_ENABLE: u32 = WM_APP + 52;
const WM_MOUSE_DISABLE: u32 = WM_APP + 53;

/// 메시지를 받을 창 (스레드 사이에 넘기기 위해 정수로 보관).
static TARGET: AtomicUsize = AtomicUsize::new(0);
static THREAD_ID: AtomicU32 = AtomicU32::new(0);
/// 마지막으로 키보드 훅 콜백이 불린 시각 (GetTickCount, ms). 감시용.
static LAST_EVENT: AtomicU32 = AtomicU32::new(0);
/// 마지막으로 마우스 훅 콜백이 불린 시각. 감시용.
static LAST_MOUSE: AtomicU32 = AtomicU32::new(0);

const WATCHDOG_INTERVAL_MS: u32 = 60_000;
const SILENT_LIMIT_MS: u32 = 10 * 60_000;
const RECENT_INPUT_MS: u32 = 60_000;

thread_local! {
    static FILTER: RefCell<KeyFilter> = RefCell::new(KeyFilter::new());
}

/// 훅 스레드를 시작한다. 앱이 끝날 때까지 돈다.
/// `keys`: 키 감지 (일시정지가 아니면 켬), `mouse`: 마우스 클릭 감지.
pub fn start(target: HWND, keys: bool, mouse: bool) {
    TARGET.store(target as usize, Ordering::Release);
    std::thread::Builder::new()
        .name("texter-input-hook".into())
        .spawn(move || unsafe {
            THREAD_ID.store(GetCurrentThreadId(), Ordering::Release);
            let mut hook: HHOOK = if keys { install() } else { null_mut() };
            let mut mhook: HHOOK = if mouse { install_mouse() } else { null_mut() };
            // 감시 타이머 (이 스레드의 메시지 큐로 WM_TIMER 가 온다)
            SetTimer(null_mut(), 0, WATCHDOG_INTERVAL_MS, None);
            // 저수준 훅은 이 스레드의 메시지 루프를 통해 호출된다
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                match msg.message {
                    WM_HOOK_ENABLE if hook.is_null() => hook = install(),
                    WM_HOOK_DISABLE if !hook.is_null() => {
                        UnhookWindowsHookEx(hook);
                        hook = null_mut();
                        FILTER.with(|f| f.borrow_mut().reset());
                    }
                    WM_MOUSE_ENABLE if mhook.is_null() => mhook = install_mouse(),
                    WM_MOUSE_DISABLE if !mhook.is_null() => {
                        UnhookWindowsHookEx(mhook);
                        mhook = null_mut();
                    }
                    WM_TIMER => {
                        if !hook.is_null() && seems_lost(&LAST_EVENT) {
                            UnhookWindowsHookEx(hook);
                            hook = install();
                            FILTER.with(|f| f.borrow_mut().reset());
                        }
                        if !mhook.is_null() && seems_lost(&LAST_MOUSE) {
                            UnhookWindowsHookEx(mhook);
                            mhook = install_mouse();
                        }
                    }
                    _ => {}
                }
            }
        })
        .ok();
}

/// 키 감지를 켜거나 끈다 (일시정지).
pub fn set_enabled(on: bool) {
    post(if on { WM_HOOK_ENABLE } else { WM_HOOK_DISABLE });
}

/// 마우스 클릭 감지를 켜거나 끈다.
pub fn set_mouse(on: bool) {
    post(if on {
        WM_MOUSE_ENABLE
    } else {
        WM_MOUSE_DISABLE
    });
}

fn post(msg: u32) {
    let tid = THREAD_ID.load(Ordering::Acquire);
    if tid != 0 {
        unsafe {
            PostThreadMessageW(tid, msg, 0, 0);
        }
    }
}

unsafe fn install() -> HHOOK {
    LAST_EVENT.store(unsafe { GetTickCount() }, Ordering::Relaxed);
    unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook_proc), null_mut(), 0) }
}

unsafe fn install_mouse() -> HHOOK {
    LAST_MOUSE.store(unsafe { GetTickCount() }, Ordering::Relaxed);
    unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), null_mut(), 0) }
}

/// 최근 1분 안에 사용자 입력이 있었는데 10분 넘게 그 훅의 이벤트가 없으면 훅이 떼어졌다고 본다.
fn seems_lost(last: &AtomicU32) -> bool {
    let now = unsafe { GetTickCount() };
    let mut info = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    if unsafe { GetLastInputInfo(&mut info) } == 0 {
        return false;
    }
    let input_recent = now.wrapping_sub(info.dwTime) < RECENT_INPUT_MS;
    let silent = now.wrapping_sub(last.load(Ordering::Relaxed)) > SILENT_LIMIT_MS;
    input_recent && silent
}

unsafe extern "system" fn hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && lparam != 0 {
        LAST_EVENT.store(unsafe { GetTickCount() }, Ordering::Relaxed);
        let info = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
        let vk = info.vkCode as u16;
        let msg = wparam as u32;
        let typed = FILTER.with(|f| {
            let mut f = f.borrow_mut();
            match msg {
                WM_KEYDOWN | WM_SYSKEYDOWN => {
                    f.key_down(vk, windows_vk_kind(vk), modifiers(), None)
                }
                WM_KEYUP | WM_SYSKEYUP => {
                    f.key_up(vk);
                    false
                }
                _ => false,
            }
        });
        if typed {
            let target = TARGET.load(Ordering::Acquire) as HWND;
            unsafe {
                PostMessageW(target, WM_TYPED, 0, 0);
            }
        }
    }
    unsafe { CallNextHookEx(null_mut(), code, wparam, lparam) }
}

/// 마우스 훅: 이동마다 불리므로 왼쪽 · 오른쪽 버튼 누름이 아니면 아무것도 하지 않는다.
/// 누른 채 드래그해도 누름은 한 번이고, 더블클릭은 누름이 두 번 온다 (결정 #37).
unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && lparam != 0 {
        LAST_MOUSE.store(unsafe { GetTickCount() }, Ordering::Relaxed);
        let msg = wparam as u32;
        if msg == WM_LBUTTONDOWN || msg == WM_RBUTTONDOWN {
            let info = unsafe { &*(lparam as *const MSLLHOOKSTRUCT) };
            let target = TARGET.load(Ordering::Acquire) as HWND;
            unsafe {
                PostMessageW(target, WM_CLICKED, 0, pack_point(info.pt.x, info.pt.y));
            }
        }
    }
    unsafe { CallNextHookEx(null_mut(), code, wparam, lparam) }
}

// 좌표 두 개(각 32비트)를 담으려면 64비트 LPARAM 이 필요하다 (x64 전용, 결정 #19).
const _: () = assert!(std::mem::size_of::<LPARAM>() == 8);

/// 화면 좌표 두 개를 메시지 인자 하나에 담는다 (음수 좌표 포함, 각 32비트).
pub fn pack_point(x: i32, y: i32) -> LPARAM {
    (((x as u32 as u64) << 32) | (y as u32 as u64)) as LPARAM
}

pub fn unpack_point(l: LPARAM) -> (i32, i32) {
    let v = l as u64;
    ((v >> 32) as u32 as i32, v as u32 as i32)
}

/// 지금 눌려 있는 단축키용 수정 키 (Ctrl · Alt · Win).
fn modifiers() -> Modifiers {
    let down = |vk: u16| unsafe { GetAsyncKeyState(i32::from(vk)) } as u16 & 0x8000 != 0;
    Modifiers {
        ctrl: down(VK_CONTROL),
        alt: down(VK_MENU),
        meta: down(VK_LWIN) || down(VK_RWIN),
    }
}
