//! 전역 키 감지 (PLAN.md §5.1, §4.1).
//!
//! 전용 스레드에 저수준 키보드 훅(`WH_KEYBOARD_LL`)을 건다. 훅 콜백이 느리면 Windows 가
//! 훅을 떼어내므로, 콜백은 키 분류만 하고 바로 돌아간다. 타이핑으로 세는 키일 때만
//! UI 스레드에 메시지 하나(`WM_TYPED`)를 보낸다. 어떤 키였는지는 보내지도 저장하지도 않는다.
//!
//! 일시정지 중에는 훅 자체를 떼어 키 감지를 멈춘다.
//!
//! 감시: Windows 7 이후로는 훅 콜백이 시간 초과되면 알림 없이 훅이 떼어질 수 있다.
//! 1분마다 "사용자 입력은 있는데 10분 넘게 키 이벤트가 하나도 없음"이면 훅을 다시 건다.
//! (마우스만 쓰는 중에도 이렇게 보일 수 있지만, 다시 거는 비용은 거의 없다.)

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
    UnhookWindowsHookEx, HC_ACTION, HHOOK, KBDLLHOOKSTRUCT, MSG, WH_KEYBOARD_LL, WM_APP,
    WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP, WM_TIMER,
};

/// UI 스레드로 보내는 "타이핑 한 타" 메시지.
pub const WM_TYPED: u32 = WM_APP + 1;
const WM_HOOK_ENABLE: u32 = WM_APP + 50;
const WM_HOOK_DISABLE: u32 = WM_APP + 51;

/// 메시지를 받을 창 (스레드 사이에 넘기기 위해 정수로 보관).
static TARGET: AtomicUsize = AtomicUsize::new(0);
static THREAD_ID: AtomicU32 = AtomicU32::new(0);
/// 마지막으로 훅 콜백이 불린 시각 (GetTickCount, ms). 감시용.
static LAST_EVENT: AtomicU32 = AtomicU32::new(0);

const WATCHDOG_INTERVAL_MS: u32 = 60_000;
const SILENT_LIMIT_MS: u32 = 10 * 60_000;
const RECENT_INPUT_MS: u32 = 60_000;

thread_local! {
    static FILTER: RefCell<KeyFilter> = RefCell::new(KeyFilter::new());
}

/// 훅 스레드를 시작한다. 앱이 끝날 때까지 돈다.
pub fn start(target: HWND, enabled: bool) {
    TARGET.store(target as usize, Ordering::Release);
    std::thread::Builder::new()
        .name("texter-keyboard-hook".into())
        .spawn(move || unsafe {
            THREAD_ID.store(GetCurrentThreadId(), Ordering::Release);
            let mut hook: HHOOK = if enabled { install() } else { null_mut() };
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
                    WM_TIMER if !hook.is_null() && hook_seems_lost() => {
                        UnhookWindowsHookEx(hook);
                        hook = install();
                        FILTER.with(|f| f.borrow_mut().reset());
                    }
                    _ => {}
                }
            }
        })
        .ok();
}

/// 키 감지를 켜거나 끈다 (일시정지).
pub fn set_enabled(on: bool) {
    let tid = THREAD_ID.load(Ordering::Acquire);
    if tid != 0 {
        let msg = if on { WM_HOOK_ENABLE } else { WM_HOOK_DISABLE };
        unsafe {
            PostThreadMessageW(tid, msg, 0, 0);
        }
    }
}

unsafe fn install() -> HHOOK {
    LAST_EVENT.store(unsafe { GetTickCount() }, Ordering::Relaxed);
    unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook_proc), null_mut(), 0) }
}

/// 최근 1분 안에 사용자 입력이 있었는데 10분 넘게 키 이벤트가 없으면 훅이 떼어졌다고 본다.
fn hook_seems_lost() -> bool {
    let now = unsafe { GetTickCount() };
    let mut info = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    if unsafe { GetLastInputInfo(&mut info) } == 0 {
        return false;
    }
    let input_recent = now.wrapping_sub(info.dwTime) < RECENT_INPUT_MS;
    let keys_silent = now.wrapping_sub(LAST_EVENT.load(Ordering::Relaxed)) > SILENT_LIMIT_MS;
    input_recent && keys_silent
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

/// 지금 눌려 있는 단축키용 수정 키 (Ctrl · Alt · Win).
fn modifiers() -> Modifiers {
    let down = |vk: u16| unsafe { GetAsyncKeyState(i32::from(vk)) } as u16 & 0x8000 != 0;
    Modifiers {
        ctrl: down(VK_CONTROL),
        alt: down(VK_MENU),
        meta: down(VK_LWIN) || down(VK_RWIN),
    }
}
