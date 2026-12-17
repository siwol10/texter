//! OS마다 다른 부분 (키 감지 · 캐릭터 창 · 트레이/메뉴 막대 · 설정 창 · 자동 실행).
//! 실행 중인 OS에 맞는 모듈 하나만 컴파일된다.
//!
//! 개발용: Linux 에서도 `--features win-check` 로 Windows 코드를, `--features mac-check` 로
//! macOS 의 Rust 부분(C 인터페이스)을 컴파일 · 테스트할 수 있다.

#[cfg(any(target_os = "windows", feature = "win-check"))]
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
mod windows;
#[cfg(target_os = "windows")]
pub use self::windows::run;

#[cfg(any(target_os = "macos", feature = "mac-check"))]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod macos;
#[cfg(target_os = "macos")]
pub use self::macos::run;

/// Windows·macOS가 아닌 OS (개발용 Linux 등): 공통 코어 테스트만 돌리고 앱은 실행하지 않는다.
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub fn run() {
    eprintln!("texter는 Windows와 macOS에서만 실행됩니다.");
}
