//! Windows 계층.
//!
//! - `character` : 캐릭터 창 (투명 · 항상 위 · 드래그 · DPI)       — 4단계
//! - `surface`   : 레이어드 창에 프레임 그리기                      — 4단계
//! - `hook`      : 저수준 키보드 훅 (전용 스레드)                   — 5단계
//! - `tray`      : 알림 영역 아이콘                                 — 6단계
//! - `settings`  : 설정 창 (열 때 생성, 닫으면 해제)                — 6단계
//! - `dialogs`   : 파일 선택 · 확인 창                              — 6단계
//! - `autostart` : 시작 시 자동 실행 (HKCU Run)                     — 6단계
//! - 이 파일     : 앱 상태, 숨은 메인 창(트레이 · 키 입력 수신), 메뉴, 파일 불러오기 흐름
//!
//! 모든 창 처리는 UI 스레드 하나에서 한다. 창 프로시저는 다시 들어올 수 있으므로
//! (메뉴 · 대화상자 · 창 파괴 등) 앱 상태를 빌린 채로 모달 동작을 부르지 않는다.
//! 그런 동작은 [`Deferred`] 로 돌려받아 빌림을 푼 뒤에 실행한다.

mod autostart;
mod character;
mod dialogs;
mod gfx;
mod hook;
mod settings;
mod surface;
mod tray;

use std::cell::{Cell, RefCell};
use std::fs;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use texter::core::anim::Phase;
use texter::core::config::{self, Config, LoadNote};
use texter::core::image::{self, Animation, Info};
use texter::core::rate::RateEstimator;

use windows_sys::Win32::Foundation::{
    GetLastError, ERROR_ALREADY_EXISTS, HWND, LPARAM, LRESULT, POINT, WPARAM,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::Controls::{
    InitCommonControlsEx, ICC_BAR_CLASSES, ICC_PROGRESS_CLASS, ICC_STANDARD_CLASSES,
    INITCOMMONCONTROLSEX,
};
use windows_sys::Win32::UI::HiDpi::{
    GetDpiForSystem, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW, FindWindowW, GetCursorPos,
    GetMessageW, GetSystemMetrics, GetWindowThreadProcessId, IsDialogMessageW, MessageBoxW,
    PostMessageW, PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, SetForegroundWindow,
    TrackPopupMenu, TranslateMessage, HICON, MB_ICONINFORMATION, MB_OK, MF_CHECKED, MF_GRAYED,
    MF_SEPARATOR, MF_STRING, MSG, SM_CXICON, SM_CXSMICON, TPM_NONOTIFY, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, WM_APP, WM_DESTROY, WM_DISPLAYCHANGE, WM_ENDSESSION, WM_LBUTTONUP, WM_NULL,
    WM_RBUTTONUP, WNDCLASSEXW,
};

use character::Character;
use settings::Settings;
use tray::Tray;

const APP_TITLE: &str = "texter";
const MAIN_CLASS: &str = "texter.main";
const INSTANCE_MUTEX: &str = "Local\\texter.single-instance";

/// 이미 실행 중일 때 새로 실행하면 보내는 "설정 창을 앞으로" 메시지.
const WM_SHOW_SETTINGS: u32 = WM_APP + 3;
/// 설정 창을 다른 화면 배율로 다시 만든다.
const WM_REOPEN_SETTINGS: u32 = WM_APP + 4;
/// 백그라운드 불러오기 작업이 끝났다는 알림 (내용은 [`LOAD_EVENTS`] 에 있다).
const WM_LOAD_EVENT: u32 = WM_APP + 5;

const MENU_SETTINGS: usize = 10;
const MENU_PAUSE: usize = 11;
const MENU_LOCK: usize = 12;
const MENU_HIDE: usize = 13;
const MENU_EXIT: usize = 14;

const BTN_OTHER: i32 = 100;
const BTN_KEEP: i32 = 101;
const BTN_REDUCE: i32 = 102;
const BTN_CLOSE: i32 = 103;
const BTN_CANCEL: i32 = 104;

struct App {
    main: HWND,
    cfg: Config,
    cfg_dir: PathBuf,
    character: Option<Character>,
    rate: RateEstimator,
    start: Instant,
    tray: Tray,
    settings: Option<Settings>,
    /// 새 캐릭터 파일을 불러오는 중.
    loading: bool,
    icon_big: HICON,
    icon_small: HICON,
}

/// 설정 창 상태 표시용 값.
struct Meter {
    rate: f64,
    mult: Option<f64>,
    phase: Phase,
    label: &'static str,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static MAIN_HWND: Cell<HWND> = const { Cell::new(null_mut()) };
    static TASKBAR_CREATED: Cell<u32> = const { Cell::new(0) };
}

/// 앱 상태를 잠깐 빌려 쓴다. 이미 빌린 상태에서 다시 들어오면 아무것도 하지 않는다.
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|cell| {
        cell.try_borrow_mut()
            .ok()
            .and_then(|mut guard| guard.as_mut().map(f))
    })
}

fn main_hwnd() -> HWND {
    MAIN_HWND.with(Cell::get)
}

/// 앱 상태를 빌리지 않은 채로 해야 하는 일 (메뉴 · 대화상자).
enum Deferred {
    Menu { header: bool },
    PickFile,
    OpenUrl(&'static str),
    Message(String),
}

impl Deferred {
    fn run(self) {
        match self {
            Deferred::Menu { header } => show_menu(header),
            Deferred::PickFile => pick_file(),
            Deferred::OpenUrl(url) => dialogs::open_url(url),
            Deferred::Message(m) => message(&m),
        }
    }
}

pub fn run() {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    // 한 번에 하나만 실행. 이미 실행 중이면 그쪽 설정 창을 앞으로 가져오고 끝낸다.
    let mutex_name = wide(INSTANCE_MUTEX);
    let _mutex = unsafe { CreateMutexW(null(), 0, mutex_name.as_ptr()) };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        let class = wide(MAIN_CLASS);
        unsafe {
            let other = FindWindowW(class.as_ptr(), null());
            if !other.is_null() {
                let mut pid = 0;
                GetWindowThreadProcessId(other, &mut pid);
                AllowSetForegroundWindow(pid);
                PostMessageW(other, WM_SHOW_SETTINGS, 0, 0);
            }
        }
        return;
    }
    unsafe {
        let icc = INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_BAR_CLASSES | ICC_PROGRESS_CLASS | ICC_STANDARD_CLASSES,
        };
        InitCommonControlsEx(&icc);
    }
    if let Err(msg) = start() {
        message(&msg);
        return;
    }
    let mut msg: MSG = unsafe { std::mem::zeroed() };
    unsafe {
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            // 설정 창의 Tab 이동 · Esc 닫기
            let st = settings::HWND_CELL.with(Cell::get);
            if !st.is_null() && IsDialogMessageW(st, &msg) != 0 {
                continue;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

fn start() -> Result<(), String> {
    let cfg_dir = config::config_dir().ok_or("설정 폴더를 찾을 수 없어요.")?;
    let (cfg, note) = config::load(&cfg_dir);
    let main = create_main_window()?;
    MAIN_HWND.with(|c| c.set(main));
    let tb = wide("TaskbarCreated");
    TASKBAR_CREATED.with(|c| c.set(unsafe { RegisterWindowMessageW(tb.as_ptr()) }));

    let tray = Tray::new(main);
    tray.add();
    if cfg.autostart {
        // exe 를 옮겼을 수 있으므로 경로를 다시 쓴다
        let _ = autostart::set(true);
    }
    let (big, small) = unsafe { (GetSystemMetrics(SM_CXICON), GetSystemMetrics(SM_CXSMICON)) };

    // 저장된 캐릭터가 있으면 띄우고, 없거나 열 수 없으면 첫 실행 상태 (§5.11)
    let character = cfg
        .character
        .as_ref()
        .map(|n| cfg_dir.join(n))
        .filter(|p| p.is_file())
        .and_then(|p| {
            let bytes = fs::read(&p).ok()?;
            let info = image::probe(&bytes).ok()?;
            Character::create(p, info, None, &cfg).ok()
        });
    let first_run = character.is_none();
    let paused = cfg.paused;
    let mouse = cfg.mouse_clicks;

    let app = App {
        main,
        cfg,
        cfg_dir,
        character,
        rate: RateEstimator::new(),
        start: Instant::now(),
        tray,
        settings: None,
        loading: false,
        icon_big: gfx::app_icon(big.max(32) as u32),
        icon_small: gfx::app_icon(small.max(16) as u32),
    };
    APP.with(|cell| *cell.borrow_mut() = Some(app));
    hook::start(main, !paused, !paused && mouse);
    with_app(|a| {
        a.update_tray_tip();
        if first_run {
            settings::open(a, true);
        }
        if note == LoadNote::Missing {
            a.tray.notify(
                "texter가 실행 중이에요",
                "처음 실행할 때 한 번만 보여요. 설정은 알림 영역 아이콘에서 열 수 있어요.",
            );
        }
    });
    Ok(())
}

fn create_main_window() -> Result<HWND, String> {
    let class = wide(MAIN_CLASS);
    let title = wide(APP_TITLE);
    unsafe {
        let instance = GetModuleHandleW(null());
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(main_wndproc),
            hInstance: instance,
            lpszClassName: class.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassExW(&wc);
        // 보이지 않는 창: 트레이 아이콘과 키 입력 메시지를 받는다
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            title.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            Err("texter 창을 만들 수 없어요.".into())
        } else {
            Ok(hwnd)
        }
    }
}

impl App {
    fn now(&self) -> Duration {
        self.start.elapsed()
    }

    fn save_config(&self) {
        let _ = config::save(&self.cfg_dir, &self.cfg);
    }

    fn meter(&self) -> Meter {
        let now = self.now();
        let rate = self.rate.current(now);
        let phase = self
            .character
            .as_ref()
            .map_or(Phase::Idle, |c| c.animator.phase());
        let label = if self.cfg.paused {
            "일시정지"
        } else {
            match phase {
                Phase::Idle => "대기",
                Phase::Playing => "재생",
                Phase::Finishing => "마무리",
            }
        };
        let mult = (phase != Phase::Idle).then(|| self.cfg.speed().multiplier(rate));
        Meter {
            rate,
            mult,
            phase,
            label,
        }
    }

    // ---- 타이핑 반응 ----

    /// 다른 프로그램을 포함해 어디서든 셀 키가 눌렸다.
    fn on_typed(&mut self) {
        if self.cfg.paused || self.cfg.hidden {
            return;
        }
        let now = self.now();
        self.rate.on_key(now);
        let mult = self.cfg.speed().multiplier(self.rate.current(now));
        let Some(c) = self.character.as_mut() else {
            return;
        };
        c.on_key(now, mult);
        if let Some(st) = &self.settings {
            st.start_meter();
            st.redraw_preview();
            settings::refresh_meter(self);
        }
    }

    /// 마우스 왼쪽 · 오른쪽 클릭 (화면 좌표). 캐릭터를 클릭한 것이면 세지 않는다 (결정 #36).
    fn on_clicked(&mut self, x: i32, y: i32) {
        if !self.cfg.mouse_clicks {
            return; // 끈 직후 이미 보내진 메시지
        }
        let on_character = !self.cfg.hidden
            && self
                .character
                .as_ref()
                .is_some_and(|c| c.hit(POINT { x, y }));
        if !on_character {
            self.on_typed();
        }
    }

    fn on_anim_timer(&mut self) {
        let now = self.now();
        let mult = self.cfg.speed().multiplier(self.rate.current(now));
        let changed = self
            .character
            .as_mut()
            .is_some_and(|c| c.on_timer(now, mult));
        if changed {
            if let Some(st) = &self.settings {
                st.redraw_preview();
            }
        }
    }

    // ---- 설정 바꾸기 (설정 창 · 메뉴 공통) ----

    fn refresh_ui(&self) {
        settings::refresh_all(self);
    }

    fn save_character_position(&mut self) {
        if let Some(c) = &self.character {
            self.cfg.position = Some(c.position());
            self.save_config();
        }
    }

    fn set_locked(&mut self, on: bool) {
        self.cfg.locked = on;
        self.save_config();
        self.refresh_ui();
    }

    fn reset_position(&mut self) {
        if let Some(c) = &self.character {
            c.reset_position();
        }
        self.save_character_position();
    }

    fn set_autostart(&mut self, on: bool) -> Result<(), String> {
        autostart::set(on)?;
        self.cfg.autostart = on;
        self.save_config();
        self.refresh_ui();
        Ok(())
    }

    fn set_paused(&mut self, on: bool) {
        self.cfg.paused = on;
        hook::set_enabled(!on);
        hook::set_mouse(!on && self.cfg.mouse_clicks);
        if on {
            if let Some(c) = self.character.as_mut() {
                c.stop();
            }
        }
        self.save_config();
        self.update_tray_tip();
        self.refresh_ui();
    }

    fn set_mouse_clicks(&mut self, on: bool) {
        self.cfg.mouse_clicks = on;
        hook::set_mouse(on && !self.cfg.paused);
        self.save_config();
        self.refresh_ui();
    }

    fn set_hidden(&mut self, on: bool) {
        self.cfg.hidden = on;
        if let Some(c) = self.character.as_mut() {
            if on {
                c.stop();
            }
            c.set_visible(!on);
        }
        self.save_config();
    }

    fn set_speed(&mut self, base: f64, min: f64, max: f64) {
        self.cfg.base_rate = base;
        self.cfg.min_mult = min;
        self.cfg.max_mult = max;
        self.save_config();
        self.refresh_ui();
    }

    /// 설정의 크기 배율로 캐릭터를 다시 그린다 (아래쪽 가운데 기준).
    fn apply_scale(&mut self) {
        let scale = self.cfg.scale_percent;
        if let Some(c) = self.character.as_mut() {
            let _ = c.rerender(scale, true);
        }
        self.save_character_position();
        self.save_config();
        self.refresh_ui();
    }

    /// 크기 · 위치 잠금 · 반응 속도 · 마우스 클릭 반응 · 일시정지를 기본값으로
    /// (캐릭터 · 위치 · 자동 실행은 유지).
    fn reset_defaults(&mut self) {
        let d = Config::default();
        if self.cfg.mouse_clicks {
            self.cfg.mouse_clicks = false;
            hook::set_mouse(false);
        }
        self.cfg.base_rate = d.base_rate;
        self.cfg.min_mult = d.min_mult;
        self.cfg.max_mult = d.max_mult;
        self.cfg.locked = false;
        if self.cfg.paused {
            self.set_paused(false);
        }
        self.cfg.scale_percent = self.character.as_ref().map_or(100, |c| {
            image::initial_scale_percent(c.info.width, c.info.height)
        });
        self.apply_scale();
    }

    fn update_tray_tip(&mut self) {
        let tip = if self.cfg.paused {
            "texter · 일시정지됨"
        } else {
            "texter"
        };
        self.tray.set_tip(tip);
    }

    // ---- 새 캐릭터 불러오기 마무리 ----

    /// 백그라운드에서 그린 새 캐릭터를 설치한다. 실패하면 사용자에게 보여줄 문구.
    fn finish_load(&mut self, r: Rendered) -> Option<String> {
        self.loading = false;
        let anim = match r.anim {
            Ok(a) => a,
            Err(e) => {
                self.refresh_ui();
                return Some(format!("캐릭터를 그릴 수 없어요.\n{e}"));
            }
        };
        let name =
            match config::install_character(&self.cfg_dir, &r.bytes, r.info.format.extension()) {
                Ok(n) => n,
                Err(e) => {
                    self.refresh_ui();
                    return Some(format!("캐릭터를 설정 폴더에 저장할 수 없어요.\n{e}"));
                }
            };
        let path = self.cfg_dir.join(&name);
        self.cfg.character = Some(name);
        self.cfg.character_name = r
            .source
            .file_name()
            .map(|n| n.to_string_lossy().into_owned());
        self.cfg.scale_percent = r.scale;
        let result = match self.character.as_mut() {
            Some(c) => c.replace_character(path, r.info, anim),
            None => Character::create(path, r.info, Some(anim), &self.cfg).map(|c| {
                self.character = Some(c);
            }),
        };
        self.save_character_position();
        self.save_config();
        self.refresh_ui();
        result.err()
    }
}

// ---- 메뉴 ----

/// 트레이(`header`) · 캐릭터 오른쪽 클릭 메뉴.
fn show_menu(header: bool) {
    let Some((main, paused, locked, hidden, has)) = with_app(|a| {
        (
            a.main,
            a.cfg.paused,
            a.cfg.locked,
            a.cfg.hidden,
            a.character.is_some(),
        )
    }) else {
        return;
    };
    let title = wide(if paused {
        "texter · 일시정지됨"
    } else {
        "texter · 실행 중"
    });
    let settings_label = wide("설정…");
    let pause = wide("반응 일시정지");
    let lock = wide("위치 잠금");
    let hide = wide(if hidden {
        "캐릭터 보이기"
    } else {
        "캐릭터 숨기기"
    });
    let exit_label = wide("종료");
    let check = |on: bool| if on { MF_CHECKED } else { 0 };
    let cmd = unsafe {
        let menu = CreatePopupMenu();
        if header {
            AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, title.as_ptr());
        }
        AppendMenuW(menu, MF_STRING, MENU_SETTINGS, settings_label.as_ptr());
        AppendMenuW(menu, MF_STRING | check(paused), MENU_PAUSE, pause.as_ptr());
        AppendMenuW(menu, MF_STRING | check(locked), MENU_LOCK, lock.as_ptr());
        let hide_flags = if has {
            MF_STRING
        } else {
            MF_STRING | MF_GRAYED
        };
        AppendMenuW(menu, hide_flags, MENU_HIDE, hide.as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        AppendMenuW(menu, MF_STRING, MENU_EXIT, exit_label.as_ptr());
        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        // 메뉴가 바깥 클릭으로 닫히려면 잠깐 앞으로 와야 한다 (Windows 메뉴 규칙)
        SetForegroundWindow(main);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
            pt.x,
            pt.y,
            0,
            main,
            null(),
        );
        PostMessageW(main, WM_NULL, 0, 0);
        DestroyMenu(menu);
        cmd as usize
    };
    match cmd {
        MENU_SETTINGS => {
            with_app(|a| settings::open(a, false));
        }
        MENU_PAUSE => {
            with_app(|a| a.set_paused(!a.cfg.paused));
        }
        MENU_LOCK => {
            with_app(|a| a.set_locked(!a.cfg.locked));
        }
        MENU_HIDE => {
            with_app(|a| a.set_hidden(!a.cfg.hidden));
        }
        MENU_EXIT => exit(),
        _ => {}
    }
}

fn exit() {
    with_app(|a| a.save_character_position());
    unsafe {
        DestroyWindow(main_hwnd());
    }
}

// ---- 새 캐릭터 파일 불러오기 (PLAN.md §5.4, 디자인 "파일 불러오기 상태 · 경고") ----

struct Probed {
    source: PathBuf,
    result: Result<(Vec<u8>, Info), String>,
}

struct Rendered {
    source: PathBuf,
    bytes: Vec<u8>,
    info: Info,
    scale: u32,
    anim: Result<Animation, String>,
}

enum LoadEvent {
    Probed(Probed),
    Rendered(Rendered),
}

/// 백그라운드 작업 결과를 UI 스레드로 넘기는 곳.
/// 창 메시지에 포인터를 실어 보내지 않는다: 다른 프로그램이 같은 메시지를 보내더라도
/// 메모리를 건드릴 수 없고, 꺼낼 결과가 없으면 아무 일도 일어나지 않는다.
static LOAD_EVENTS: Mutex<Vec<LoadEvent>> = Mutex::new(Vec::new());

fn send_load_event(main: usize, event: LoadEvent) {
    if let Ok(mut q) = LOAD_EVENTS.lock() {
        q.push(event);
    }
    unsafe {
        PostMessageW(main as HWND, WM_LOAD_EVENT, 0, 0);
    }
}

fn take_load_events() -> Vec<LoadEvent> {
    LOAD_EVENTS
        .lock()
        .map(|mut q| std::mem::take(&mut *q))
        .unwrap_or_default()
}

fn dialog_owner() -> HWND {
    let st = settings::HWND_CELL.with(Cell::get);
    if st.is_null() {
        main_hwnd()
    } else {
        st
    }
}

fn pick_file() {
    if with_app(|a| a.loading).unwrap_or(true) {
        return;
    }
    let Some(path) = dialogs::pick_image(dialog_owner()) else {
        return;
    };
    with_app(|a| {
        a.loading = true;
        a.refresh_ui();
    });
    let main = main_hwnd() as usize;
    // 파일 읽기 · 형식 확인은 따로 (큰 파일도 화면이 멈추지 않게)
    std::thread::spawn(move || {
        let result = fs::read(&path)
            .map_err(|e| format!("파일을 읽을 수 없어요.\n{e}"))
            .and_then(|b| match image::probe(&b) {
                Ok(info) => Ok((b, info)),
                Err(e) => Err(e.to_string()),
            });
        send_load_event(
            main,
            LoadEvent::Probed(Probed {
                source: path,
                result,
            }),
        );
    });
}

fn cancel_load() {
    with_app(|a| {
        a.loading = false;
        a.refresh_ui();
    });
}

/// 형식 확인 결과에 따라 경고를 보여주고, 쓰기로 하면 그리기를 시작한다.
fn on_probed(p: Probed) {
    let owner = dialog_owner();
    let (bytes, info) = match p.result {
        Ok(v) => v,
        Err(e) => {
            // ④ 열 수 없는 파일
            cancel_load();
            let pick = dialogs::choose(
                owner,
                dialogs::Icon::Error,
                "이 파일을 열 수 없어요.",
                &format!(
                    "지원하지 않는 형식이거나 손상된 파일이에요. GIF · APNG · 애니메이션 WebP를 골라 주세요. \
                     지금 캐릭터는 그대로 유지돼요.\n\n({e})"
                ),
                &[(BTN_OTHER, "다른 파일 선택…"), (BTN_CLOSE, "닫기")],
                BTN_OTHER,
                BTN_CLOSE,
            );
            if pick == BTN_OTHER {
                pick_file();
            }
            return;
        }
    };

    // ② 움직이지 않는 이미지
    if info.frames == 1 {
        let pick = dialogs::choose(
            owner,
            dialogs::Icon::Warning,
            "프레임이 하나뿐인 이미지예요.",
            "이대로 쓰면 타이핑해도 캐릭터가 움직이지 않아요.",
            &[(BTN_KEEP, "그대로 사용"), (BTN_OTHER, "다른 파일 선택…")],
            BTN_OTHER,
            BTN_CANCEL,
        );
        match pick {
            BTN_KEEP => {}
            BTN_OTHER => {
                cancel_load();
                pick_file();
                return;
            }
            _ => {
                cancel_load();
                return;
            }
        }
    }

    // ③ 메모리를 많이 쓰는 파일
    let mut scale = image::initial_scale_percent(info.width, info.height);
    if info.bytes_at(scale) > image::WARN_BYTES {
        let reduced = (config::SCALE_MIN..=scale)
            .rev()
            .find(|&s| info.bytes_at(s) <= image::WARN_BYTES)
            .unwrap_or(config::SCALE_MIN);
        let mb = |s: u32| (info.bytes_at(s) as f64 / (1024.0 * 1024.0)).round();
        let px = image::display_size(info.width, info.height, reduced, 1.0);
        let long = px.0.max(px.1);
        let reduce_label = format!("{long}px로 줄여서 사용 (권장)");
        let pick = dialogs::choose(
            owner,
            dialogs::Icon::Warning,
            "메모리를 많이 쓰는 파일이에요",
            &format!(
                "{}×{} · {}프레임 · 약 {}MB가 필요해요.\n표시 크기를 {long}px로 줄이면 약 {}MB로 줄어요.",
                info.width,
                info.height,
                info.frames,
                mb(scale),
                mb(reduced)
            ),
            &[(BTN_REDUCE, &reduce_label), (BTN_KEEP, "그대로 사용")],
            BTN_REDUCE,
            BTN_CANCEL,
        );
        match pick {
            BTN_REDUCE => scale = reduced,
            BTN_KEEP => {}
            _ => {
                cancel_load();
                return;
            }
        }
    }

    // 지금 캐릭터 창의 화면 배율(없으면 시스템 배율)로 백그라운드에서 그린다
    let dpi = with_app(|a| a.character.as_ref().map(|c| c.dpi))
        .flatten()
        .unwrap_or_else(|| unsafe { GetDpiForSystem() }.max(96));
    let main = main_hwnd() as usize;
    std::thread::spawn(move || {
        let (w, h) = image::display_size(info.width, info.height, scale, dpi_scale(dpi));
        let anim = image::render(&bytes, w, h).map_err(|e| e.to_string());
        send_load_event(
            main,
            LoadEvent::Rendered(Rendered {
                source: p.source,
                bytes,
                info,
                scale,
                anim,
            }),
        );
    });
}

unsafe extern "system" fn main_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        hook::WM_TYPED => {
            with_app(|a| a.on_typed());
            return 0;
        }
        hook::WM_CLICKED => {
            let (x, y) = hook::unpack_point(lparam);
            with_app(|a| a.on_clicked(x, y));
            return 0;
        }
        tray::WM_TRAY => {
            match lparam as u32 {
                WM_LBUTTONUP => {
                    with_app(|a| settings::open(a, false));
                }
                WM_RBUTTONUP => show_menu(true),
                _ => {}
            }
            return 0;
        }
        WM_SHOW_SETTINGS => {
            with_app(|a| settings::open(a, false));
            return 0;
        }
        WM_REOPEN_SETTINGS => {
            // 다른 배율 모니터: 창을 닫고 (빌림 없이) 같은 상태로 다시 연다
            let st = settings::HWND_CELL.with(Cell::get);
            if !st.is_null() {
                unsafe {
                    DestroyWindow(st);
                }
                let first_run = with_app(|a| a.character.is_none()).unwrap_or(false);
                with_app(|a| settings::open(a, first_run));
            }
            return 0;
        }
        WM_LOAD_EVENT => {
            for event in take_load_events() {
                match event {
                    LoadEvent::Probed(p) => on_probed(p),
                    LoadEvent::Rendered(r) => {
                        if let Some(Some(err)) = with_app(|a| a.finish_load(r)) {
                            message(&err);
                        }
                    }
                }
            }
            return 0;
        }
        WM_DISPLAYCHANGE => {
            with_app(|a| {
                if a.character.as_ref().is_some_and(|c| c.ensure_visible()) {
                    a.save_character_position();
                }
            });
        }
        WM_ENDSESSION => {
            with_app(|a| a.save_character_position());
        }
        WM_DESTROY => {
            // 설정 창 먼저 닫고 (빌림 없이), 앱 상태를 정리한다 (트레이 아이콘 제거 · 캐릭터 창 파괴)
            let st = settings::HWND_CELL.with(Cell::get);
            if !st.is_null() {
                unsafe {
                    DestroyWindow(st);
                }
            }
            let app = APP.with(|cell| cell.borrow_mut().take());
            if let Some(app) = app {
                unsafe {
                    DestroyIcon(app.icon_big);
                    DestroyIcon(app.icon_small);
                }
                drop(app);
            }
            unsafe {
                PostQuitMessage(0);
            }
            return 0;
        }
        _ => {
            if msg != 0 && msg == TASKBAR_CREATED.with(Cell::get) {
                // 탐색기가 다시 시작됨: 트레이 아이콘을 다시 올린다
                with_app(|a| {
                    a.tray.add();
                    a.update_tray_tip();
                });
                return 0;
            }
        }
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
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
            dialog_owner(),
            text.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}
