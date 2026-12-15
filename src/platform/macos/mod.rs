//! macOS 계층 (Apple Silicon 전용, macOS 13 이상).
//!
//! - `event_tap`   : 키 입력 감지 (CGEventTap, 듣기 전용)        — 8단계
//! - `overlay`     : 투명한 항상 위 캐릭터 창 (NSPanel)           — 8단계
//! - `status_item` : 메뉴 막대 아이콘과 메뉴                      — 8단계
//! - `settings`    : 설정 창                                      — 8단계
//! - `permission`  : 입력 모니터링 권한 확인·안내                 — 8단계
//! - `autostart`   : 로그인 시 자동 실행 (LaunchAgent)            — 8단계

/// 앱 진입점. 단계별로 채워 나간다.
pub fn run() {}
