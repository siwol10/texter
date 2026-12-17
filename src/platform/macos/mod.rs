//! macOS 계층 (Apple Silicon 전용, macOS 13 이상).
//!
//! 화면 · 입력은 Objective-C(AppKit)로 작성한 얇은 계층(`app.m`)이 맡고,
//! 공통 로직(애니메이션 · 타속 · 설정 · 이미지 · 키 분류)은 [`ffi`] 의 C 인터페이스로 Rust 코어를 부른다.
//!
//! `app.m` 이 맡는 것
//! - 키 입력 감지 (CGEventTap, 듣기 전용) · 입력 모니터링 권한 안내
//! - 캐릭터 창 (테두리 없는 비활성 NSPanel, 모든 데스크톱 · 전체 화면 위)
//! - 메뉴 막대 아이콘과 메뉴, 캐릭터 오른쪽 클릭 메뉴
//! - 설정 창 (열 때 생성, 닫으면 해제), 파일 선택 · 경고 창
//! - 로그인 시 자동 실행 (LaunchAgent)

mod ffi;

extern "C" {
    /// `app.m`: NSApplication 을 만들고 실행한다 (끝날 때까지 돌아오지 않음).
    fn texter_mac_main() -> i32;
}

pub fn run() {
    unsafe {
        texter_mac_main();
    }
}
