//! Keyboard input: translates winit key events into bytes for the PTY.
//!
//! winit events are converted once into a platform-free [`KeyInput`]; the
//! encoders only see that type, so they can be tested without constructing
//! platform `KeyEvent`s.

mod keyboard;
mod kitty;
pub mod mouse;
pub(crate) mod win32;

use winit::event::{ElementState, KeyEvent, Modifiers};
use winit::keyboard::{Key, KeyCode, KeyLocation, ModifiersKeyState, PhysicalKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;

use keyboard::encode_xterm;
pub use kitty::KittyFlags;
use kitty::encode_kitty;

/// A key event without platform types.
#[derive(Debug, Clone, Copy)]
pub struct KeyInput<'a> {
    /// winit logical key (layout applied).
    pub key: &'a Key,
    /// Text the key produces, with modifiers and dead keys applied.
    pub text: Option<&'a str>,
    /// Physical key, for kitty's base layout key and win32-input-mode.
    pub physical: Option<KeyCode>,
    /// Logical key without any modifier (kitty's unshifted key code).
    /// `None` where the platform cannot tell.
    pub key_without_mods: Option<&'a Key>,
    /// Standard, left/right or numpad.
    pub location: KeyLocation,
    pub mods: Mods,
    pub state: KeyState,
}

/// Modifier state with left and right sides kept apart, as
/// win32-input-mode needs them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Mods {
    pub lshift: bool,
    pub rshift: bool,
    pub lctrl: bool,
    pub rctrl: bool,
    pub lalt: bool,
    pub ralt: bool,
    pub lsuper: bool,
    pub rsuper: bool,
    pub caps_lock: bool,
    pub num_lock: bool,
}

impl Mods {
    pub fn shift(self) -> bool {
        self.lshift || self.rshift
    }

    pub fn ctrl(self) -> bool {
        self.lctrl || self.rctrl
    }

    pub fn alt(self) -> bool {
        self.lalt || self.ralt
    }

    pub fn super_key(self) -> bool {
        self.lsuper || self.rsuper
    }

    /// Converts winit modifiers. When a platform does not report the side
    /// of a held modifier, it counts as the left one. winit 0.30 does not
    /// report Caps Lock or Num Lock, so both stay `false`.
    pub fn from_winit(modifiers: &Modifiers) -> Self {
        let state = modifiers.state();
        let sides = |held: bool, left: ModifiersKeyState, right: ModifiersKeyState| {
            let left = left == ModifiersKeyState::Pressed;
            let right = right == ModifiersKeyState::Pressed;
            match (held, left || right) {
                (false, _) => (false, false),
                (true, true) => (left, right),
                (true, false) => (true, false),
            }
        };
        let (lshift, rshift) = sides(
            state.shift_key(),
            modifiers.lshift_state(),
            modifiers.rshift_state(),
        );
        let (lctrl, rctrl) = sides(
            state.control_key(),
            modifiers.lcontrol_state(),
            modifiers.rcontrol_state(),
        );
        let (lalt, ralt) = sides(
            state.alt_key(),
            modifiers.lalt_state(),
            modifiers.ralt_state(),
        );
        let (lsuper, rsuper) = sides(
            state.super_key(),
            modifiers.lsuper_state(),
            modifiers.rsuper_state(),
        );
        Self {
            lshift,
            rshift,
            lctrl,
            rctrl,
            lalt,
            ralt,
            lsuper,
            rsuper,
            caps_lock: false,
            num_lock: false,
        }
    }
}

/// Press, auto-repeat or release.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyState {
    Press,
    Repeat,
    Release,
}

/// Terminal modes that change how keys are encoded.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KeyboardMode {
    /// DECCKM: arrows and Home/End use their `ESC O` forms.
    pub app_cursor: bool,
    /// DECKPAM: keypad keys use their SS3 forms.
    pub app_keypad: bool,
    /// kitty keyboard protocol flags pushed by the application.
    pub kitty: KittyFlags,
    /// xterm `modifyOtherKeys` level (`CSI > 4 ; N m`, 0 = off, 1 or 2 = on).
    pub modify_other_keys: u8,
    /// Alternate screen buffer (`CSI ?1049h` / `?47h` / `?1047h`) is active.
    pub alt_screen: bool,
    /// Bracketed paste (`CSI ?2004h`) is active — enabled by modern shells and
    /// VT-input TUIs (Claude Code, OpenCode, Antigravity, bash, zsh).
    pub bracketed_paste: bool,
    /// ConPTY asked for win32-input-mode (`CSI ?9001h`). Only read on
    /// Windows.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub win32_input: bool,
}

/// Encodes modified Enter under xterm `modifyOtherKeys` (`CSI 27;<mod>;13~`).
fn encode_modify_other_keys_enter(input: &KeyInput) -> Option<Vec<u8>> {
    use winit::keyboard::NamedKey;
    if !matches!(input.key, Key::Named(NamedKey::Enter)) {
        return None;
    }
    let mods = input.mods;
    let param = 1 + u8::from(mods.shift()) + 2 * u8::from(mods.alt()) + 4 * u8::from(mods.ctrl());
    if param == 1 {
        return None;
    }
    Some(format!("\x1b[27;{param};13~").into_bytes())
}

/// Whether `input` is a plain `Shift+Enter` (no Ctrl or Alt).
#[cfg(windows)]
fn is_shift_enter(input: &KeyInput) -> bool {
    use winit::keyboard::NamedKey;
    matches!(input.key, Key::Named(NamedKey::Enter))
        && input.mods.shift()
        && !input.mods.ctrl()
        && !input.mods.alt()
}

/// Bytes to send to the PTY for a key, or `None` if the key produces no
/// input. Precedence: kitty > modifyOtherKeys (modified Enter) >
/// win32-input-mode > xterm. Under kitty, keys the protocol leaves unchanged
/// use xterm's encoding.
pub fn encode_key(input: &KeyInput, mode: &KeyboardMode) -> Option<Vec<u8>> {
    if !mode.kitty.is_empty() {
        if let Some(bytes) = encode_kitty(input, mode.kitty) {
            return Some(bytes);
        }
        return encode_xterm(input, mode);
    }
    if mode.modify_other_keys > 0
        && let Some(bytes) = encode_modify_other_keys_enter(input)
    {
        return (input.state != KeyState::Release).then_some(bytes);
    }
    #[cfg(windows)]
    if mode.win32_input {
        // Under Windows ConPTY, win32-input-mode `VK_RETURN` with `SHIFT_PRESSED`
        // loses the Shift modifier when translated for VT-input TUIs (Claude Code,
        // OpenCode, Antigravity, etc.), turning Shift+Enter into a plain `\r`.
        // Sending `ESC CR` (`\x1b\r`) is preserved by ConPTY and inserts a newline
        // in VT-input TUIs, while native Win32 console apps (like PowerShell
        // PSReadLine, which do not enable alt screen or bracketed paste) keep
        // their native win32 key record.
        if is_shift_enter(input) && (mode.alt_screen || mode.bracketed_paste) {
            return (input.state != KeyState::Release).then(|| b"\x1b\r".to_vec());
        }
        if let Some(bytes) = win32::encode(input) {
            return Some(bytes);
        }
    }
    encode_xterm(input, mode)
}

/// Whether `key` is a modifier or lock key on its own (Shift, Ctrl, Caps
/// Lock...), which win32-input-mode and kitty flag 8 still send to the PTY.
pub fn is_modifier_key(key: &Key) -> bool {
    use winit::keyboard::NamedKey;
    matches!(
        key,
        Key::Named(
            NamedKey::Shift
                | NamedKey::Control
                | NamedKey::Alt
                | NamedKey::AltGraph
                | NamedKey::Super
                | NamedKey::Meta
                | NamedKey::Hyper
                | NamedKey::CapsLock
                | NamedKey::NumLock
                | NamedKey::ScrollLock
        )
    )
}

/// Focus report for apps that enabled `FOCUS_IN_OUT` (mode 1004):
/// `ESC[I` on focus gained, `ESC[O` on focus lost.
pub fn focus_report(focused: bool, focus_in_out: bool) -> Option<&'static [u8]> {
    match (focus_in_out, focused) {
        (false, _) => None,
        (true, true) => Some(b"\x1b[I"),
        (true, false) => Some(b"\x1b[O"),
    }
}

/// Bytes to send to the PTY for a winit key event.
pub fn key_to_bytes(
    event: &KeyEvent,
    modifiers: &Modifiers,
    mode: &KeyboardMode,
) -> Option<Vec<u8>> {
    let state = match (event.state, event.repeat) {
        (ElementState::Released, _) => KeyState::Release,
        (ElementState::Pressed, true) => KeyState::Repeat,
        (ElementState::Pressed, false) => KeyState::Press,
    };
    let unmodified = event.key_without_modifiers();
    let physical = match event.physical_key {
        PhysicalKey::Code(code) => Some(code),
        PhysicalKey::Unidentified(_) => None,
    };
    let input = KeyInput {
        key: &event.logical_key,
        text: event.text.as_deref(),
        physical,
        key_without_mods: Some(&unmodified),
        location: event.location,
        mods: Mods::from_winit(modifiers),
        state,
    };
    encode_key(&input, mode)
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::keyboard::NamedKey;

    fn press<'a>(key: &'a Key, text: Option<&'a str>, mods: Mods) -> KeyInput<'a> {
        KeyInput {
            key,
            text,
            physical: None,
            key_without_mods: None,
            location: KeyLocation::Standard,
            mods,
            state: KeyState::Press,
        }
    }

    fn kitty(flags: KittyFlags) -> KeyboardMode {
        KeyboardMode {
            kitty: flags,
            ..KeyboardMode::default()
        }
    }

    #[test]
    fn modifier_keys_are_recognized() {
        use winit::keyboard::NamedKey;
        assert!(is_modifier_key(&Key::Named(NamedKey::Shift)));
        assert!(is_modifier_key(&Key::Named(NamedKey::Control)));
        assert!(is_modifier_key(&Key::Named(NamedKey::CapsLock)));
        assert!(!is_modifier_key(&Key::Named(NamedKey::Enter)));
        assert!(!is_modifier_key(&Key::Character("a".into())));
    }

    #[test]
    fn focus_reports_only_with_mode_1004() {
        assert_eq!(focus_report(true, false), None);
        assert_eq!(focus_report(false, false), None);
        assert_eq!(focus_report(true, true), Some(&b"\x1b[I"[..]));
        assert_eq!(focus_report(false, true), Some(&b"\x1b[O"[..]));
    }

    #[test]
    fn kitty_takes_precedence_over_xterm() {
        let enter = Key::Named(NamedKey::Enter);
        let shift = Mods {
            lshift: true,
            ..Mods::default()
        };
        let input = press(&enter, Some("\r"), shift);
        assert_eq!(
            encode_key(&input, &KeyboardMode::default()),
            Some(b"\x1b\r".to_vec())
        );
        assert_eq!(
            encode_key(&input, &kitty(KittyFlags::DISAMBIGUATE)),
            Some(b"\x1b[13;2u".to_vec())
        );
    }

    #[test]
    fn kitty_takes_precedence_over_win32_input() {
        let enter = Key::Named(NamedKey::Enter);
        let shift = Mods {
            lshift: true,
            ..Mods::default()
        };
        let mut input = press(&enter, Some("\r"), shift);
        input.physical = Some(KeyCode::Enter);
        let mode = KeyboardMode {
            kitty: KittyFlags::DISAMBIGUATE,
            win32_input: true,
            ..KeyboardMode::default()
        };
        assert_eq!(encode_key(&input, &mode), Some(b"\x1b[13;2u".to_vec()));
        // Release without EVENT_TYPES is dropped instead of falling back to win32.
        input.state = KeyState::Release;
        assert_eq!(encode_key(&input, &mode), None);
    }

    #[test]
    fn modify_other_keys_encodes_shift_enter() {
        let enter = Key::Named(NamedKey::Enter);
        let shift = Mods {
            lshift: true,
            ..Mods::default()
        };
        let mut input = press(&enter, Some("\r"), shift);
        let mode = KeyboardMode {
            modify_other_keys: 2,
            win32_input: true,
            ..KeyboardMode::default()
        };
        assert_eq!(encode_key(&input, &mode), Some(b"\x1b[27;2;13~".to_vec()));
        input.state = KeyState::Release;
        assert_eq!(encode_key(&input, &mode), None);
    }

    #[cfg(windows)]
    #[test]
    fn win32_shift_enter_sends_esc_cr_for_vt_tuis() {
        let enter = Key::Named(NamedKey::Enter);
        let shift = Mods {
            lshift: true,
            ..Mods::default()
        };
        let mut input = press(&enter, Some("\r"), shift);
        input.physical = Some(KeyCode::Enter);
        let tui_mode = KeyboardMode {
            win32_input: true,
            bracketed_paste: true,
            ..KeyboardMode::default()
        };
        assert_eq!(encode_key(&input, &tui_mode), Some(b"\x1b\r".to_vec()));
        input.state = KeyState::Release;
        assert_eq!(encode_key(&input, &tui_mode), None);
    }

    #[test]
    fn plain_text_without_flag_8_is_text() {
        let a = Key::Character("a".into());
        let input = press(&a, Some("a"), Mods::default());
        assert_eq!(
            encode_key(&input, &kitty(KittyFlags::DISAMBIGUATE)),
            Some(b"a".to_vec())
        );
    }

    #[test]
    fn unmodified_arrows_under_kitty_honor_app_cursor() {
        let up = Key::Named(NamedKey::ArrowUp);
        let input = press(&up, None, Mods::default());
        let mode = KeyboardMode {
            app_cursor: true,
            ..kitty(KittyFlags::DISAMBIGUATE)
        };
        assert_eq!(encode_key(&input, &mode), Some(b"\x1bOA".to_vec()));
    }
}
