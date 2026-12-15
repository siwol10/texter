//! 키 분류: 어떤 키 입력을 "타이핑"으로 셀지 정한다.
//!
//! 규칙 (PLAN.md §5.1)
//! - 키 누름만 센다. 어떤 키인지는 이 판정에만 쓰고 저장하지 않는다.
//! - 글자 · 숫자 · 문장부호 · 스페이스 · 엔터 · 백스페이스만 센다.
//! - Ctrl · Alt · Cmd(Win) 가 눌린 상태의 입력(단축키)은 세지 않는다. Shift 는 허용.
//! - 키를 꾹 눌러 생기는 자동 반복은 세지 않는다.

/// OS 키 코드를 분류한 결과.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyKind {
    /// 타이핑으로 세는 키.
    Counted,
    /// Shift (단독으로는 세지 않지만 조합은 허용).
    Shift,
    /// Ctrl · Alt · Cmd · Win: 이 키가 눌려 있으면 단축키로 본다.
    ShortcutModifier,
    /// 그 밖의 키 (방향키, F키, Esc, 한/영 등).
    Other,
}

/// 입력 순간 눌려 있던 수정 키. OS가 알려주는 값을 그대로 넘긴다.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub ctrl: bool,
    pub alt: bool,
    /// macOS Cmd, Windows Win 키.
    pub meta: bool,
}

impl Modifiers {
    fn any_shortcut(self) -> bool {
        self.ctrl || self.alt || self.meta
    }
}

/// 키 누름 · 뗌을 받아 "센다/안 센다"를 판정한다.
///
/// OS가 자동 반복 여부를 알려주지 않을 때(Windows 저수준 훅)는
/// 눌린 키 목록을 직접 기억해서, 이미 눌린 키의 누름을 반복으로 본다.
#[derive(Debug, Default)]
pub struct KeyFilter {
    pressed: [u64; 4],
}

impl KeyFilter {
    pub fn new() -> Self {
        Self::default()
    }

    /// 키 누름. 타이핑으로 세야 하면 `true`.
    ///
    /// - `code`: OS 키 코드 (0~255 밖이면 반복 판정 없이 처리)
    /// - `os_repeat`: OS가 자동 반복 여부를 알려주면 `Some`, 모르면 `None`
    pub fn key_down(
        &mut self,
        code: u16,
        kind: KeyKind,
        mods: Modifiers,
        os_repeat: Option<bool>,
    ) -> bool {
        let repeat = match os_repeat {
            Some(r) => r,
            None => {
                let was = self.is_pressed(code);
                self.set_pressed(code, true);
                was
            }
        };
        kind == KeyKind::Counted && !repeat && !mods.any_shortcut()
    }

    /// 키 뗌.
    pub fn key_up(&mut self, code: u16) {
        self.set_pressed(code, false);
    }

    /// 눌린 키 기억을 모두 지운다 (잠금 화면에서 돌아왔을 때 등, 뗌을 놓쳤을 수 있을 때).
    pub fn reset(&mut self) {
        self.pressed = [0; 4];
    }

    fn is_pressed(&self, code: u16) -> bool {
        code < 256 && self.pressed[(code / 64) as usize] & (1 << (code % 64)) != 0
    }

    fn set_pressed(&mut self, code: u16, on: bool) {
        if code >= 256 {
            return;
        }
        let (i, bit) = ((code / 64) as usize, 1u64 << (code % 64));
        if on {
            self.pressed[i] |= bit;
        } else {
            self.pressed[i] &= !bit;
        }
    }
}

/// Windows 가상 키 코드(VK_*) 분류.
pub fn windows_vk_kind(vk: u16) -> KeyKind {
    match vk {
        0x08 | 0x0D | 0x20 => KeyKind::Counted, // Backspace, Enter, Space
        0x30..=0x39 | 0x41..=0x5A => KeyKind::Counted, // 0-9, A-Z
        0x60..=0x6F => KeyKind::Counted,        // 숫자패드 0-9, * + 구분자 - . /
        0xBA..=0xC0 | 0xDB..=0xDF | 0xE2 => KeyKind::Counted, // OEM 문장부호
        0x10 | 0xA0 | 0xA1 => KeyKind::Shift,
        0x11 | 0x12 | 0x5B | 0x5C | 0xA2..=0xA5 => KeyKind::ShortcutModifier, // Ctrl, Alt, Win
        _ => KeyKind::Other,
    }
}

/// macOS 가상 키 코드(kVK_*) 분류. ANSI · ISO · JIS 배열 포함.
pub fn macos_keycode_kind(code: u16) -> KeyKind {
    match code {
        // 글자 · 숫자 · 문장부호 (kVK_ANSI_A 0x00 ~ kVK_ANSI_Period 0x2F 중 Return 0x24, Tab 0x30 제외)
        0x00..=0x23 | 0x25..=0x2F | 0x32 => KeyKind::Counted,
        0x24 | 0x31 | 0x33 | 0x4C => KeyKind::Counted, // Return, Space, Delete(백스페이스), 키패드 Enter
        // 키패드 숫자 · 연산자
        0x41 | 0x43 | 0x45 | 0x4B | 0x4E | 0x51..=0x59 | 0x5B | 0x5C => KeyKind::Counted,
        // ISO § 키(0x0A)는 위 범위에 포함
        0x5D..=0x5F => KeyKind::Counted, // JIS ¥ _ ,
        0x38 | 0x3C => KeyKind::Shift,
        0x37 | 0x36 | 0x3A | 0x3D | 0x3B | 0x3E => KeyKind::ShortcutModifier, // Cmd, Option, Control
        _ => KeyKind::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Modifiers = Modifiers {
        ctrl: false,
        alt: false,
        meta: false,
    };

    #[test]
    fn counts_letters_digits_space_enter_backspace() {
        let mut f = KeyFilter::new();
        for vk in [0x41u16, 0x5A, 0x30, 0x39, 0x20, 0x0D, 0x08, 0xBC, 0x65] {
            assert!(
                f.key_down(vk, windows_vk_kind(vk), NONE, None),
                "vk {vk:#x}"
            );
            f.key_up(vk);
        }
    }

    #[test]
    fn ignores_modifiers_alone_and_other_keys() {
        let mut f = KeyFilter::new();
        // Shift, Ctrl, Alt, Win, 방향키, F1, Esc, Tab, 한/영
        for vk in [0x10u16, 0xA2, 0x12, 0x5B, 0x25, 0x70, 0x1B, 0x09, 0x15] {
            assert!(
                !f.key_down(vk, windows_vk_kind(vk), NONE, None),
                "vk {vk:#x}"
            );
            f.key_up(vk);
        }
    }

    #[test]
    fn shortcuts_are_not_typing_but_shift_is() {
        let mut f = KeyFilter::new();
        let ctrl = Modifiers { ctrl: true, ..NONE };
        assert!(!f.key_down(0x43, KeyKind::Counted, ctrl, None)); // Ctrl+C
        f.key_up(0x43);
        let meta = Modifiers { meta: true, ..NONE };
        assert!(!f.key_down(0x09, KeyKind::Counted, meta, Some(false))); // Cmd+V (mac)
                                                                         // Shift 는 Modifiers 에 없으므로 대문자 입력은 센다
        assert!(f.key_down(0x41, KeyKind::Counted, NONE, None));
    }

    #[test]
    fn auto_repeat_is_ignored_without_os_flag() {
        let mut f = KeyFilter::new();
        assert!(f.key_down(0x08, KeyKind::Counted, NONE, None));
        assert!(!f.key_down(0x08, KeyKind::Counted, NONE, None)); // 꾹 누름 반복
        assert!(!f.key_down(0x08, KeyKind::Counted, NONE, None));
        f.key_up(0x08);
        assert!(f.key_down(0x08, KeyKind::Counted, NONE, None)); // 떼고 다시 누름
    }

    #[test]
    fn auto_repeat_uses_os_flag_when_given() {
        let mut f = KeyFilter::new();
        assert!(f.key_down(0x00, KeyKind::Counted, NONE, Some(false)));
        assert!(!f.key_down(0x00, KeyKind::Counted, NONE, Some(true)));
    }

    #[test]
    fn reset_forgets_pressed_keys() {
        let mut f = KeyFilter::new();
        assert!(f.key_down(0x41, KeyKind::Counted, NONE, None));
        f.reset(); // 뗌을 놓친 경우
        assert!(f.key_down(0x41, KeyKind::Counted, NONE, None));
    }

    #[test]
    fn macos_classification() {
        for code in [0x00u16, 0x0C, 0x12, 0x1D, 0x2B, 0x31, 0x24, 0x33, 0x52] {
            assert_eq!(macos_keycode_kind(code), KeyKind::Counted, "code {code:#x}");
        }
        assert_eq!(macos_keycode_kind(0x38), KeyKind::Shift);
        assert_eq!(macos_keycode_kind(0x37), KeyKind::ShortcutModifier);
        for code in [0x30u16, 0x35, 0x7B, 0x7A, 0x66, 0x68] {
            // Tab, Esc, 방향키, F1, 영문/한글 전환(JIS 英数·かな)
            assert_eq!(macos_keycode_kind(code), KeyKind::Other, "code {code:#x}");
        }
    }
}
