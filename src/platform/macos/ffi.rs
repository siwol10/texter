//! macOS 계층(Objective-C, `app.m`)이 부르는 Rust 공통 코어의 C 인터페이스.
//!
//! 함수 선언은 `texter_core.h` 와 짝을 이룬다. 모두 메인 스레드에서 부르며
//! (이미지 디코딩 `tx_image_probe` · `tx_image_render` 만 백그라운드에서 불러도 된다),
//! 포인터 인자는 호출하는 쪽이 유효함을 보장한다.

#![allow(clippy::missing_safety_doc)]

use std::ffi::{c_char, CStr};
use std::path::Path;
use std::time::Duration;

use texter::core::anim::{Animator, Phase, SpeedParams};
use texter::core::config::{
    self, Config, LoadNote, Position, MAX_MULT_RANGE, MIN_MULT_RANGE, SCALE_MAX, SCALE_MIN,
};
use texter::core::image::{self, Animation, Format, Info, LoadError};
use texter::core::keys::{self, KeyFilter, Modifiers};
use texter::core::rate::RateEstimator;

fn secs(s: f64) -> Duration {
    Duration::from_secs_f64(if s.is_finite() { s.max(0.0) } else { 0.0 })
}

unsafe fn slice<'a, T>(ptr: *const T, len: usize) -> &'a [T] {
    if ptr.is_null() || len == 0 {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(ptr, len) }
    }
}

unsafe fn path<'a>(p: *const c_char) -> Option<&'a Path> {
    if p.is_null() {
        return None;
    }
    unsafe { CStr::from_ptr(p) }.to_str().ok().map(Path::new)
}

/// UTF-8 문자열을 고정 크기 C 버퍼에 복사 (글자 경계에서 자르고 NUL 로 끝냄).
fn write_cstr(dst: &mut [c_char], s: &str) {
    if dst.is_empty() {
        return;
    }
    let mut end = s.len().min(dst.len() - 1);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    for (d, b) in dst.iter_mut().zip(&s.as_bytes()[..end]) {
        *d = *b as c_char;
    }
    dst[end] = 0;
}

fn read_cstr(src: &[c_char]) -> Option<String> {
    let bytes: Vec<u8> = src
        .iter()
        .take_while(|&&c| c != 0)
        .map(|&c| c as u8)
        .collect();
    let s = String::from_utf8(bytes).ok()?;
    (!s.is_empty()).then_some(s)
}

// ---- 애니메이션 엔진 (타속 + 상태 머신 + 배율) ----

pub struct TxEngine {
    animator: Animator,
    rate: RateEstimator,
    speed: SpeedParams,
}

#[no_mangle]
pub extern "C" fn tx_engine_new() -> *mut TxEngine {
    Box::into_raw(Box::new(TxEngine {
        animator: Animator::new(Vec::new()),
        rate: RateEstimator::new(),
        speed: SpeedParams::default(),
    }))
}

#[no_mangle]
pub unsafe extern "C" fn tx_engine_free(e: *mut TxEngine) {
    if !e.is_null() {
        drop(unsafe { Box::from_raw(e) });
    }
}

/// 새 캐릭터의 프레임 지연(ms)으로 상태 머신을 새로 만든다 (첫 프레임 · 대기).
#[no_mangle]
pub unsafe extern "C" fn tx_engine_set_delays(e: *mut TxEngine, delays_ms: *const u32, n: usize) {
    let e = unsafe { &mut *e };
    let delays = unsafe { slice(delays_ms, n) }
        .iter()
        .map(|&ms| Duration::from_millis(u64::from(ms)))
        .collect();
    e.animator = Animator::new(delays);
}

#[no_mangle]
pub unsafe extern "C" fn tx_engine_set_speed(e: *mut TxEngine, base: f64, min: f64, max: f64) {
    unsafe { &mut *e }.speed = SpeedParams {
        base_rate: base,
        min_mult: min,
        max_mult: max,
    };
}

/// 셀 키 한 타. 표시 프레임이 바뀌면 `true`.
#[no_mangle]
pub unsafe extern "C" fn tx_engine_key(e: *mut TxEngine, now: f64) -> bool {
    let e = unsafe { &mut *e };
    let now = secs(now);
    e.rate.on_key(now);
    let mult = e.speed.multiplier(e.rate.current(now));
    e.animator.on_key(now, mult)
}

/// 타이머. 표시 프레임이 바뀌면 `true`.
#[no_mangle]
pub unsafe extern "C" fn tx_engine_timer(e: *mut TxEngine, now: f64) -> bool {
    let e = unsafe { &mut *e };
    let now = secs(now);
    let mult = e.speed.multiplier(e.rate.current(now));
    e.animator.on_timer(now, mult)
}

#[no_mangle]
pub unsafe extern "C" fn tx_engine_frame(e: *const TxEngine) -> usize {
    unsafe { &*e }.animator.frame()
}

/// 다음에 깨워야 할 시각(초). 없으면 음수 (대기 중: 타이머 걸지 않음).
#[no_mangle]
pub unsafe extern "C" fn tx_engine_next_deadline(e: *const TxEngine) -> f64 {
    unsafe { &*e }
        .animator
        .next_deadline()
        .map_or(-1.0, |d| d.as_secs_f64())
}

/// 0 대기 · 1 재생 · 2 마무리.
#[no_mangle]
pub unsafe extern "C" fn tx_engine_phase(e: *const TxEngine) -> i32 {
    match unsafe { &*e }.animator.phase() {
        Phase::Idle => 0,
        Phase::Playing => 1,
        Phase::Finishing => 2,
    }
}

/// 첫 프레임으로 멈춘다. 프레임이 바뀌면 `true`.
#[no_mangle]
pub unsafe extern "C" fn tx_engine_stop(e: *mut TxEngine) -> bool {
    unsafe { &mut *e }.animator.stop()
}

#[no_mangle]
pub unsafe extern "C" fn tx_engine_rate(e: *const TxEngine, now: f64) -> f64 {
    unsafe { &*e }.rate.current(secs(now))
}

#[no_mangle]
pub unsafe extern "C" fn tx_engine_mult(e: *const TxEngine, now: f64) -> f64 {
    let e = unsafe { &*e };
    e.speed.multiplier(e.rate.current(secs(now)))
}

// ---- 키 분류 ----

/// macOS 키 누름을 타이핑으로 세는지 (자동 반복 · Cmd/Ctrl/Option 조합 · 수정 키 단독 · 그 밖의 키 제외).
#[no_mangle]
pub extern "C" fn tx_key_counted(
    keycode: u16,
    cmd: bool,
    ctrl: bool,
    option: bool,
    autorepeat: bool,
) -> bool {
    KeyFilter::new().key_down(
        keycode,
        keys::macos_keycode_kind(keycode),
        Modifiers {
            ctrl,
            alt: option,
            meta: cmd,
        },
        Some(autorepeat),
    )
}

// ---- 설정 ----

#[repr(C)]
pub struct TxConfig {
    pub character: [c_char; 256],
    pub character_name: [c_char; 512],
    pub scale_percent: u32,
    pub has_position: bool,
    pub pos_x: i32,
    pub pos_y: i32,
    pub base_rate: f64,
    pub min_mult: f64,
    pub max_mult: f64,
    pub autostart: bool,
    pub paused: bool,
    pub locked: bool,
    pub hidden: bool,
    pub has_settings_position: bool,
    pub settings_x: i32,
    pub settings_y: i32,
    /// 마우스 왼쪽 · 오른쪽 클릭에도 반응 (v1.1, 구조체 끝에 추가).
    pub mouse_clicks: bool,
}

fn to_c(c: &Config, out: &mut TxConfig) {
    out.character = [0; 256];
    out.character_name = [0; 512];
    write_cstr(&mut out.character, c.character.as_deref().unwrap_or(""));
    write_cstr(
        &mut out.character_name,
        c.character_name.as_deref().unwrap_or(""),
    );
    out.scale_percent = c.scale_percent;
    out.has_position = c.position.is_some();
    let p = c.position.unwrap_or(Position { x: 0, y: 0 });
    out.pos_x = p.x;
    out.pos_y = p.y;
    out.base_rate = c.base_rate;
    out.min_mult = c.min_mult;
    out.max_mult = c.max_mult;
    out.autostart = c.autostart;
    out.paused = c.paused;
    out.locked = c.locked;
    out.hidden = c.hidden;
    out.has_settings_position = c.settings_position.is_some();
    let s = c.settings_position.unwrap_or(Position { x: 0, y: 0 });
    out.settings_x = s.x;
    out.settings_y = s.y;
    out.mouse_clicks = c.mouse_clicks;
}

fn from_c(c: &TxConfig) -> Config {
    Config {
        character: read_cstr(&c.character),
        character_name: read_cstr(&c.character_name),
        scale_percent: c.scale_percent,
        position: c.has_position.then_some(Position {
            x: c.pos_x,
            y: c.pos_y,
        }),
        base_rate: c.base_rate,
        min_mult: c.min_mult,
        max_mult: c.max_mult,
        autostart: c.autostart,
        paused: c.paused,
        locked: c.locked,
        hidden: c.hidden,
        mouse_clicks: c.mouse_clicks,
        settings_position: c.has_settings_position.then_some(Position {
            x: c.settings_x,
            y: c.settings_y,
        }),
        ..Config::default()
    }
    .sanitized()
}

/// 설정 폴더 (~/Library/Application Support/texter) 를 `out` 에 쓴다.
#[no_mangle]
pub unsafe extern "C" fn tx_config_dir(out: *mut c_char, cap: usize) -> bool {
    let Some(dir) = config::config_dir() else {
        return false;
    };
    let buf = unsafe { std::slice::from_raw_parts_mut(out, cap) };
    write_cstr(buf, &dir.to_string_lossy());
    true
}

#[no_mangle]
pub unsafe extern "C" fn tx_config_default(out: *mut TxConfig) {
    to_c(&Config::default(), unsafe { &mut *out });
}

/// 0 불러옴 · 1 파일 없음(처음 실행) · 2 손상돼서 기본값.
#[no_mangle]
pub unsafe extern "C" fn tx_config_load(dir: *const c_char, out: *mut TxConfig) -> i32 {
    let out = unsafe { &mut *out };
    let Some(dir) = (unsafe { path(dir) }) else {
        to_c(&Config::default(), out);
        return 2;
    };
    let (cfg, note) = config::load(dir);
    to_c(&cfg, out);
    match note {
        LoadNote::Loaded => 0,
        LoadNote::Missing => 1,
        LoadNote::Corrupt { .. } => 2,
    }
}

/// 범위를 고친 뒤 저장한다. 고친 값을 `cfg` 에 다시 쓴다.
#[no_mangle]
pub unsafe extern "C" fn tx_config_save(dir: *const c_char, cfg: *mut TxConfig) -> bool {
    let Some(dir) = (unsafe { path(dir) }) else {
        return false;
    };
    let cfg = unsafe { &mut *cfg };
    let c = from_c(cfg);
    to_c(&c, cfg);
    config::save(dir, &c).is_ok()
}

/// 캐릭터 파일을 설정 폴더에 복사하고 설정에 넣을 파일 이름을 `name_out` 에 쓴다.
#[no_mangle]
pub unsafe extern "C" fn tx_install_character(
    dir: *const c_char,
    bytes: *const u8,
    len: usize,
    format: i32,
    name_out: *mut c_char,
    cap: usize,
) -> bool {
    let Some(dir) = (unsafe { path(dir) }) else {
        return false;
    };
    let Ok(name) = config::install_character(
        dir,
        unsafe { slice(bytes, len) },
        format_of(format).extension(),
    ) else {
        return false;
    };
    write_cstr(
        unsafe { std::slice::from_raw_parts_mut(name_out, cap) },
        &name,
    );
    true
}

/// 고급 설정 범위: [최소 배율 하한, 상한, 최대 배율 하한, 상한, 크기 % 하한, 상한].
#[no_mangle]
pub unsafe extern "C" fn tx_limits(out: *mut f64) {
    let v = [
        *MIN_MULT_RANGE.start(),
        *MIN_MULT_RANGE.end(),
        *MAX_MULT_RANGE.start(),
        *MAX_MULT_RANGE.end(),
        f64::from(SCALE_MIN),
        f64::from(SCALE_MAX),
    ];
    unsafe { std::ptr::copy_nonoverlapping(v.as_ptr(), out, v.len()) };
}

// ---- 이미지 ----

#[repr(C)]
pub struct TxInfo {
    pub width: u32,
    pub height: u32,
    pub frames: usize,
    /// 0 GIF · 1 PNG(APNG) · 2 WebP
    pub format: i32,
}

fn format_of(f: i32) -> Format {
    match f {
        1 => Format::Png,
        2 => Format::WebP,
        _ => Format::Gif,
    }
}

fn info_of(i: &TxInfo) -> Info {
    Info {
        width: i.width,
        height: i.height,
        frames: i.frames,
        format: format_of(i.format),
    }
}

/// 0 성공 · 1 지원하지 않는 형식 · 2 손상된 파일 (`err` 에 이유) · 3 프레임 없음.
#[no_mangle]
pub unsafe extern "C" fn tx_image_probe(
    bytes: *const u8,
    len: usize,
    out: *mut TxInfo,
    err: *mut c_char,
    cap: usize,
) -> i32 {
    match image::probe(unsafe { slice(bytes, len) }) {
        Ok(i) => {
            unsafe {
                *out = TxInfo {
                    width: i.width,
                    height: i.height,
                    frames: i.frames,
                    format: match i.format {
                        Format::Gif => 0,
                        Format::Png => 1,
                        Format::WebP => 2,
                    },
                };
            }
            0
        }
        Err(e) => {
            if !err.is_null() && cap > 0 {
                write_cstr(
                    unsafe { std::slice::from_raw_parts_mut(err, cap) },
                    &e.to_string(),
                );
            }
            match e {
                LoadError::Unsupported => 1,
                LoadError::Corrupt(_) => 2,
                LoadError::Empty | LoadError::TooLarge => 3,
            }
        }
    }
}

pub struct TxAnim(Animation);

/// 모든 프레임을 `w`×`h` 프리멀티플라이드 BGRA 로 그린다. 실패하면 NULL.
#[no_mangle]
pub unsafe extern "C" fn tx_image_render(
    bytes: *const u8,
    len: usize,
    w: u32,
    h: u32,
) -> *mut TxAnim {
    match image::render(unsafe { slice(bytes, len) }, w, h) {
        Ok(a) => Box::into_raw(Box::new(TxAnim(a))),
        Err(_) => std::ptr::null_mut(),
    }
}

#[no_mangle]
pub unsafe extern "C" fn tx_anim_free(a: *mut TxAnim) {
    if !a.is_null() {
        drop(unsafe { Box::from_raw(a) });
    }
}

#[no_mangle]
pub unsafe extern "C" fn tx_anim_width(a: *const TxAnim) -> u32 {
    unsafe { &*a }.0.width
}

#[no_mangle]
pub unsafe extern "C" fn tx_anim_height(a: *const TxAnim) -> u32 {
    unsafe { &*a }.0.height
}

#[no_mangle]
pub unsafe extern "C" fn tx_anim_count(a: *const TxAnim) -> usize {
    unsafe { &*a }.0.frames.len()
}

#[no_mangle]
pub unsafe extern "C" fn tx_anim_pixels(a: *const TxAnim, i: usize) -> *const u8 {
    unsafe { &*a }
        .0
        .frames
        .get(i)
        .map_or(std::ptr::null(), |f| f.pixels.as_ptr())
}

#[no_mangle]
pub unsafe extern "C" fn tx_anim_delay_ms(a: *const TxAnim, i: usize) -> u32 {
    unsafe { &*a }
        .0
        .frames
        .get(i)
        .map_or(0, |f| f.delay.as_millis().min(u128::from(u32::MAX)) as u32)
}

#[no_mangle]
pub unsafe extern "C" fn tx_anim_bytes(a: *const TxAnim) -> u64 {
    unsafe { &*a }.0.byte_size()
}

/// (x, y) 픽셀의 알파 (투명 영역 클릭 통과 판정).
#[no_mangle]
pub unsafe extern "C" fn tx_anim_alpha(a: *const TxAnim, frame: usize, x: u32, y: u32) -> u8 {
    unsafe { &*a }.0.alpha_at(frame, x, y)
}

#[no_mangle]
pub unsafe extern "C" fn tx_display_size(
    w: u32,
    h: u32,
    scale: u32,
    backing: f64,
    ow: *mut u32,
    oh: *mut u32,
) {
    let (a, b) = image::display_size(w, h, scale, backing);
    unsafe {
        *ow = a;
        *oh = b;
    }
}

#[no_mangle]
pub extern "C" fn tx_initial_scale(w: u32, h: u32) -> u32 {
    image::initial_scale_percent(w, h)
}

#[no_mangle]
pub unsafe extern "C" fn tx_info_bytes_at(info: *const TxInfo, scale: u32) -> u64 {
    info_of(unsafe { &*info }).bytes_at(scale)
}

#[no_mangle]
pub extern "C" fn tx_warn_bytes() -> u64 {
    image::WARN_BYTES
}

// ---- 아이콘 ----

/// `size`×`size` 아이콘을 프리멀티플라이드 RGBA 로 `out` (size*size*4 바이트) 에 쓴다.
/// `template` 이면 메뉴 막대용 (테두리 · 눈만).
#[no_mangle]
pub unsafe extern "C" fn tx_icon_rgba(size: u32, template: bool, out: *mut u8) {
    let bgra = if template {
        texter::core::icon::render_template(size)
    } else {
        texter::core::icon::render(size)
    };
    let dst = unsafe { std::slice::from_raw_parts_mut(out, bgra.len()) };
    for (d, s) in dst.chunks_exact_mut(4).zip(bgra.chunks_exact(4)) {
        d.copy_from_slice(&[s[2], s[1], s[0], s[3]]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CString;

    #[test]
    fn engine_plays_and_stops() {
        unsafe {
            let e = tx_engine_new();
            let d = [100u32; 8];
            tx_engine_set_delays(e, d.as_ptr(), d.len());
            assert_eq!(tx_engine_phase(e), 0);
            assert!(tx_engine_next_deadline(e) < 0.0);
            assert!(tx_engine_key(e, 1.0)); // 바로 다음 프레임
            assert_eq!(tx_engine_phase(e), 1);
            let mut t = tx_engine_next_deadline(e);
            while t >= 0.0 {
                tx_engine_timer(e, t);
                t = tx_engine_next_deadline(e);
            }
            assert_eq!((tx_engine_phase(e), tx_engine_frame(e)), (0, 0));
            tx_engine_free(e);
        }
    }

    #[test]
    fn keys_follow_core_rules() {
        assert!(tx_key_counted(0x00, false, false, false, false)); // A
        assert!(!tx_key_counted(0x00, false, false, false, true)); // 자동 반복
        assert!(!tx_key_counted(0x09, true, false, false, false)); // Cmd+V
        assert!(!tx_key_counted(0x35, false, false, false, false)); // Esc
    }

    #[test]
    fn config_round_trip_through_c_struct() {
        let dir = std::env::temp_dir().join(format!("texter-ffi-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cdir = CString::new(dir.to_string_lossy().as_bytes()).unwrap();
        unsafe {
            let mut c: TxConfig = std::mem::zeroed();
            assert_eq!(tx_config_load(cdir.as_ptr(), &mut c), 1);
            assert_eq!(c.base_rate, 2.5);
            assert!(!c.mouse_clicks);
            c.mouse_clicks = true;
            write_cstr(&mut c.character_name, "고양이 타자.gif");
            c.has_position = true;
            c.pos_x = -300;
            c.scale_percent = 9999; // 범위 밖 → 저장하면서 고쳐짐
            assert!(tx_config_save(cdir.as_ptr(), &mut c));
            assert_eq!(c.scale_percent, SCALE_MAX);
            let mut back: TxConfig = std::mem::zeroed();
            assert_eq!(tx_config_load(cdir.as_ptr(), &mut back), 0);
            assert_eq!(
                read_cstr(&back.character_name).as_deref(),
                Some("고양이 타자.gif")
            );
            assert_eq!((back.has_position, back.pos_x), (true, -300));
            assert!(back.mouse_clicks);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn cstr_truncates_on_char_boundary() {
        let mut buf = [1 as c_char; 5];
        write_cstr(&mut buf, "가나다"); // 3바이트 글자: 4바이트 칸에는 하나만
        assert_eq!(read_cstr(&buf).as_deref(), Some("가"));
    }

    #[test]
    fn icon_rgba_order() {
        let mut out = vec![0u8; 32 * 32 * 4];
        unsafe { tx_icon_rgba(32, false, out.as_mut_ptr()) };
        let i = ((24 * 32 + 16) * 4) as usize;
        assert_eq!(&out[i..i + 4], &[255, 201, 77, 255]); // RGBA 노랑
    }
}
