//! 파일 선택 창과 확인 대화상자.

use std::path::PathBuf;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows_sys::Win32::UI::Controls::{
    TaskDialogIndirect, TASKDIALOGCONFIG, TASKDIALOG_BUTTON, TDF_ALLOW_DIALOG_CANCELLATION,
    TDF_POSITION_RELATIVE_TO_WINDOW, TD_ERROR_ICON, TD_WARNING_ICON,
};

use super::wide;

/// 캐릭터 파일 고르기. 취소하면 `None`.
pub fn pick_image(owner: HWND) -> Option<PathBuf> {
    let filter =
        wide("애니메이션 이미지 (GIF, APNG, WebP)\0*.gif;*.png;*.apng;*.webp\0모든 파일\0*.*\0");
    let title = wide("캐릭터 파일 선택");
    let mut buf = vec![0u16; 4096];
    let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    ofn.hwndOwner = owner;
    ofn.lpstrFilter = filter.as_ptr();
    ofn.lpstrFile = buf.as_mut_ptr();
    ofn.nMaxFile = buf.len() as u32;
    ofn.lpstrTitle = title.as_ptr();
    ofn.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_HIDEREADONLY;
    if unsafe { GetOpenFileNameW(&mut ofn) } == 0 {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(PathBuf::from(String::from_utf16_lossy(&buf[..len])))
}

#[derive(Clone, Copy)]
pub enum Icon {
    Warning,
    Error,
}

/// 버튼을 직접 정한 확인 창. 누른 버튼 id 를 돌려준다 (닫으면 `cancel_id`).
pub fn choose(
    owner: HWND,
    icon: Icon,
    main: &str,
    content: &str,
    buttons: &[(i32, &str)],
    default_id: i32,
    cancel_id: i32,
) -> i32 {
    let title = wide("texter");
    let main = wide(main);
    let content = wide(content);
    let labels: Vec<Vec<u16>> = buttons.iter().map(|(_, t)| wide(t)).collect();
    let items: Vec<TASKDIALOG_BUTTON> = buttons
        .iter()
        .zip(&labels)
        .map(|((id, _), label)| TASKDIALOG_BUTTON {
            nButtonID: *id,
            pszButtonText: label.as_ptr(),
        })
        .collect();
    let mut cfg: TASKDIALOGCONFIG = unsafe { std::mem::zeroed() };
    cfg.cbSize = std::mem::size_of::<TASKDIALOGCONFIG>() as u32;
    cfg.hwndParent = owner;
    cfg.dwFlags = TDF_ALLOW_DIALOG_CANCELLATION | TDF_POSITION_RELATIVE_TO_WINDOW;
    cfg.pszWindowTitle = title.as_ptr();
    cfg.Anonymous1.pszMainIcon = match icon {
        Icon::Warning => TD_WARNING_ICON,
        Icon::Error => TD_ERROR_ICON,
    };
    cfg.pszMainInstruction = main.as_ptr();
    cfg.pszContent = content.as_ptr();
    cfg.cButtons = items.len() as u32;
    cfg.pButtons = items.as_ptr();
    cfg.nDefaultButton = default_id;
    let mut pressed = cancel_id;
    let hr = unsafe { TaskDialogIndirect(&cfg, &mut pressed, null_mut(), null_mut()) };
    if hr < 0 {
        return cancel_id;
    }
    // 창을 닫으면 IDCANCEL(2) 이 온다
    if pressed == 2 && !buttons.iter().any(|(id, _)| *id == 2) {
        cancel_id
    } else {
        pressed
    }
}

/// 링크를 기본 브라우저로 연다.
pub fn open_url(url: &str) {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let op = wide("open");
    let url = wide(url);
    unsafe {
        ShellExecuteW(
            null_mut(),
            op.as_ptr(),
            url.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        );
    }
}
