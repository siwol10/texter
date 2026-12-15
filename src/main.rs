// 릴리스 빌드의 Windows에서는 콘솔 창을 띄우지 않는다.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod core;
mod platform;

fn main() {
    platform::run();
}
