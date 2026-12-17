//! Windows 시작 시 자동 실행 (HKCU\Software\Microsoft\Windows\CurrentVersion\Run).
//!
//! zip 으로 배포해서 exe 를 옮길 수 있으므로, 켜져 있으면 실행할 때마다 경로를 다시 쓴다.

use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{
    RegDeleteKeyValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ,
};

use super::wide;

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const VALUE: &str = "texter";

pub fn set(enabled: bool) -> Result<(), String> {
    let key = wide(RUN_KEY);
    let name = wide(VALUE);
    let status = if enabled {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let data = wide(&format!("\"{}\"", exe.display()));
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                REG_SZ,
                data.as_ptr().cast(),
                (data.len() * 2) as u32,
            )
        }
    } else {
        match unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) } {
            ERROR_FILE_NOT_FOUND => ERROR_SUCCESS,
            s => s,
        }
    };
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(format!("자동 실행 설정을 바꿀 수 없어요. (오류 {status})"))
    }
}
