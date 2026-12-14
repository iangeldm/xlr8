//! win32-input-mode: keys as serialized Windows `KEY_EVENT_RECORD`s.
//!
//! ConPTY asks for it with `CSI ?9001h`. Each press and release, modifier
//! keys included, is sent as `CSI Vk;Sc;Uc;Kd;Cs;Rc _`, as Windows Terminal
//! does, so console apps get every modifier (Shift+Enter, Ctrl+Backspace).
//! The encoder is pure and tested on every OS; the virtual-key lookup
//! (`MapVirtualKeyW`) only exists on Windows.

#![cfg_attr(not(windows), allow(dead_code))]

use winit::keyboard::{Key, KeyLocation, NamedKey};

use super::{KeyInput, Mods};

/// `dwControlKeyState` bits.
pub const RIGHT_ALT_PRESSED: u32 = 0x0001;
pub const LEFT_ALT_PRESSED: u32 = 0x0002;
pub const RIGHT_CTRL_PRESSED: u32 = 0x0004;
pub const LEFT_CTRL_PRESSED: u32 = 0x0008;
pub const SHIFT_PRESSED: u32 = 0x0010;
pub const NUMLOCK_ON: u32 = 0x0020;
pub const SCROLLLOCK_ON: u32 = 0x0040;
pub const CAPSLOCK_ON: u32 = 0x0080;
pub const ENHANCED_KEY: u32 = 0x0100;

/// One `KEY_EVENT_RECORD`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Win32Key {
    pub vk: u16,
    pub scan: u16,
    pub unicode: u32,
    pub down: bool,
    pub ctrl_state: u32,
    pub repeat: u16,
}

/// `CSI Vk;Sc;Uc;Kd;Cs;Rc _`.
pub fn encode_win32(key: &Win32Key) -> Vec<u8> {
    format!(
        "\x1b[{};{};{};{};{};{}_",
        key.vk,
        key.scan,
        key.unicode,
        u8::from(key.down),
        key.ctrl_state,
        key.repeat
    )
    .into_bytes()
}

/// `dwControlKeyState` for `mods`; `enhanced` marks extended keys (arrows,
/// right Ctrl/Alt, the navigation block, keypad Enter and /).
pub fn control_key_state(mods: Mods, enhanced: bool) -> u32 {
    [
        (mods.ralt, RIGHT_ALT_PRESSED),
        (mods.lalt, LEFT_ALT_PRESSED),
        (mods.rctrl, RIGHT_CTRL_PRESSED),
        (mods.lctrl, LEFT_CTRL_PRESSED),
        (mods.shift(), SHIFT_PRESSED),
        (mods.num_lock, NUMLOCK_ON),
        (mods.caps_lock, CAPSLOCK_ON),
        (enhanced, ENHANCED_KEY),
    ]
    .into_iter()
    .filter(|(on, _)| *on)
    .fold(0, |acc, (_, bit)| acc | bit)
}

/// Modifier state as Windows reports it in the record of a modifier key:
/// set while pressed, cleared on release. winit may deliver
/// `ModifiersChanged` after the key event.
fn with_own_modifier(mut mods: Mods, key: &Key, location: KeyLocation, down: bool) -> Mods {
    let right = location == KeyLocation::Right;
    let side = match key {
        Key::Named(NamedKey::Shift) if right => &mut mods.rshift,
        Key::Named(NamedKey::Shift) => &mut mods.lshift,
        Key::Named(NamedKey::Control) if right => &mut mods.rctrl,
        Key::Named(NamedKey::Control) => &mut mods.lctrl,
        Key::Named(NamedKey::Alt) if right => &mut mods.ralt,
        Key::Named(NamedKey::Alt) => &mut mods.lalt,
        Key::Named(NamedKey::AltGraph) => &mut mods.ralt,
        _ => return mods,
    };
    *side = down;
    mods
}

/// The record's `uChar`: the key's text as one UTF-16 unit, or the control
/// character Windows reports for keys without printable text (Ctrl+C =
/// 0x03, which ConPTY turns into `CTRL_C_EVENT`). 0 on release.
fn unicode_char(input: &KeyInput, down: bool) -> u32 {
    if !down {
        return 0;
    }
    let mods = input.mods;
    // Ctrl+<letter or symbol> is its C0 control code whatever text the
    // platform reports with it (Windows may report the plain letter): with
    // `c` instead of 0x03, ConPTY types a `c` and never raises
    // `CTRL_C_EVENT`, so Ctrl+C would not stop a dev server or an agent.
    // Ctrl+Alt is AltGr and keeps its text.
    if mods.ctrl()
        && !mods.alt()
        && let Some(code) =
            super::keyboard::single_char(input.key).and_then(super::keyboard::ctrl_code)
    {
        return u32::from(code);
    }
    if let Some(text) = input.text {
        let mut units = text.encode_utf16();
        if let (Some(unit), None) = (units.next(), units.next()) {
            return u32::from(unit);
        }
    }
    match input.key {
        Key::Named(NamedKey::Enter) => 0x0d,
        Key::Named(NamedKey::Tab) => 0x09,
        Key::Named(NamedKey::Escape) => 0x1b,
        Key::Named(NamedKey::Backspace) if mods.ctrl() => 0x7f,
        Key::Named(NamedKey::Backspace) => 0x08,
        Key::Named(NamedKey::Space) if mods.ctrl() => 0x00,
        Key::Named(NamedKey::Space) => 0x20,
        key if mods.ctrl() && !mods.alt() => super::keyboard::single_char(key)
            .and_then(super::keyboard::ctrl_code)
            .map_or(0, u32::from),
        _ => 0,
    }
}

/// Left/right virtual keys collapsed to the generic ones Windows puts in
/// console records (`VK_LSHIFT` → `VK_SHIFT`).
fn generic_vk(vk: u16) -> u16 {
    match vk {
        0xa0 | 0xa1 => 0x10,
        0xa2 | 0xa3 => 0x11,
        0xa4 | 0xa5 => 0x12,
        other => other,
    }
}

/// Builds the record for `input` from its virtual key and 16-bit extended
/// scancode (`0xE0xx` for extended keys). Platform-free part of
/// [`win32_key`].
fn record(input: &KeyInput, vk: u16, scancode: u32, locks: u32) -> Win32Key {
    let down = input.state != super::KeyState::Release;
    let enhanced = matches!(scancode >> 8, 0xe0 | 0xe1);
    let mods = with_own_modifier(input.mods, input.key, input.location, down);
    Win32Key {
        vk: generic_vk(vk),
        scan: (scancode & 0xff) as u16,
        unicode: unicode_char(input, down),
        down,
        ctrl_state: control_key_state(mods, enhanced) | locks,
        repeat: 1,
    }
}

/// Virtual key of a keypad key that types a digit or '.' (Num Lock on).
/// The scancode alone maps to the navigation key (8 → VK_UP).
fn numpad_vk(input: &KeyInput) -> Option<u16> {
    use winit::keyboard::KeyCode;
    if input.location != KeyLocation::Numpad || !matches!(input.key, Key::Character(_)) {
        return None;
    }
    Some(match input.physical? {
        KeyCode::Numpad0 => 0x60,
        KeyCode::Numpad1 => 0x61,
        KeyCode::Numpad2 => 0x62,
        KeyCode::Numpad3 => 0x63,
        KeyCode::Numpad4 => 0x64,
        KeyCode::Numpad5 => 0x65,
        KeyCode::Numpad6 => 0x66,
        KeyCode::Numpad7 => 0x67,
        KeyCode::Numpad8 => 0x68,
        KeyCode::Numpad9 => 0x69,
        KeyCode::NumpadDecimal => 0x6e,
        _ => return None,
    })
}

/// The record for a key from its 16-bit extended scancode, with the
/// virtual key from `MapVirtualKeyW(MAPVK_VSC_TO_VK_EX)` and the lock
/// states from `GetKeyState`.
#[cfg(windows)]
pub fn win32_key(input: &KeyInput, scancode: u32) -> Option<Win32Key> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetKeyState, MAPVK_VSC_TO_VK_EX, MapVirtualKeyW, VK_CAPITAL, VK_NUMLOCK, VK_SCROLL,
    };

    let vk = match numpad_vk(input) {
        Some(vk) => vk,
        // SAFETY: plain Win32 call with no pointers.
        None => u16::try_from(unsafe { MapVirtualKeyW(scancode, MAPVK_VSC_TO_VK_EX) }).ok()?,
    };
    if vk == 0 {
        return None;
    }
    // SAFETY: plain Win32 calls with no pointers. The low bit is the toggle.
    let toggled = |vk: u16| unsafe { GetKeyState(i32::from(vk)) } & 1 != 0;
    let locks = [
        (VK_NUMLOCK, NUMLOCK_ON),
        (VK_SCROLL, SCROLLLOCK_ON),
        (VK_CAPITAL, CAPSLOCK_ON),
    ]
    .into_iter()
    .filter(|(vk, _)| toggled(*vk))
    .fold(0, |acc, (_, bit)| acc | bit);
    Some(record(input, vk, scancode, locks))
}

/// Bytes for a key in win32-input-mode, or `None` to fall back to the other
/// encoders (unidentified physical key). Text that needs more than one
/// UTF-16 unit (emoji, IME) goes as plain text, which ConPTY also accepts.
#[cfg(windows)]
pub fn encode(input: &KeyInput) -> Option<Vec<u8>> {
    use winit::platform::scancode::PhysicalKeyExtScancode;

    if let Some(text) = input.text
        && text.encode_utf16().nth(1).is_some()
    {
        return (input.state != super::KeyState::Release).then(|| text.as_bytes().to_vec());
    }
    let scancode = input.physical?.to_scancode()?;
    win32_key(input, scancode).map(|key| encode_win32(&key))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::KeyState;

    fn input<'a>(key: &'a Key, text: Option<&'a str>, mods: Mods, state: KeyState) -> KeyInput<'a> {
        KeyInput {
            key,
            text,
            physical: None,
            key_without_mods: None,
            location: KeyLocation::Standard,
            mods,
            state,
        }
    }

    #[test]
    fn encodes_all_fields() {
        let key = Win32Key {
            vk: 0x41,
            scan: 0x1e,
            unicode: 0x61,
            down: true,
            ctrl_state: 0,
            repeat: 1,
        };
        assert_eq!(encode_win32(&key), b"\x1b[65;30;97;1;0;1_");
        let up = Win32Key {
            down: false,
            unicode: 0,
            ..key
        };
        assert_eq!(encode_win32(&up), b"\x1b[65;30;0;0;0;1_");
    }

    #[test]
    fn control_key_state_bits() {
        assert_eq!(control_key_state(Mods::default(), false), 0);
        let all = Mods {
            lshift: true,
            rshift: true,
            lctrl: true,
            rctrl: true,
            lalt: true,
            ralt: true,
            caps_lock: true,
            num_lock: true,
            ..Mods::default()
        };
        assert_eq!(control_key_state(all, true), 0x1bf);
        let altgr = Mods {
            lctrl: true,
            ralt: true,
            ..Mods::default()
        };
        assert_eq!(
            control_key_state(altgr, false),
            LEFT_CTRL_PRESSED | RIGHT_ALT_PRESSED
        );
        let shift = Mods {
            rshift: true,
            ..Mods::default()
        };
        assert_eq!(control_key_state(shift, false), SHIFT_PRESSED);
    }

    #[test]
    fn shift_enter_record() {
        let enter = Key::Named(NamedKey::Enter);
        let shift = Mods {
            lshift: true,
            ..Mods::default()
        };
        let rec = record(
            &input(&enter, Some("\r"), shift, KeyState::Press),
            0x0d,
            0x1c,
            0,
        );
        assert_eq!(encode_win32(&rec), b"\x1b[13;28;13;1;16;1_");
    }

    #[test]
    fn ctrl_letter_is_its_control_code_even_with_text() {
        let ctrl = Mods {
            lctrl: true,
            ..Mods::default()
        };
        let c = Key::Character("c".into());
        // Windows may report the letter as text with Ctrl held.
        let rec = record(&input(&c, Some("c"), ctrl, KeyState::Press), 0x43, 0x2e, 0);
        assert_eq!(rec.unicode, 0x03);
        let rec = record(
            &input(&c, Some("\u{3}"), ctrl, KeyState::Press),
            0x43,
            0x2e,
            0,
        );
        assert_eq!(rec.unicode, 0x03);
        // AltGr (Ctrl+Alt) keeps the character it types.
        let altgr = Mods {
            lctrl: true,
            ralt: true,
            ..Mods::default()
        };
        let at = Key::Character("@".into());
        let rec = record(
            &input(&at, Some("@"), altgr, KeyState::Press),
            0x32,
            0x03,
            0,
        );
        assert_eq!(rec.unicode, u32::from('@'));
    }

    #[test]
    fn ctrl_backspace_and_ctrl_c_chars() {
        let ctrl = Mods {
            lctrl: true,
            ..Mods::default()
        };
        let bs = Key::Named(NamedKey::Backspace);
        let rec = record(&input(&bs, None, ctrl, KeyState::Press), 0x08, 0x0e, 0);
        assert_eq!(rec.unicode, 0x7f);
        assert_eq!(rec.ctrl_state, LEFT_CTRL_PRESSED);
        let c = Key::Character("c".into());
        let rec = record(&input(&c, None, ctrl, KeyState::Press), 0x43, 0x2e, 0);
        assert_eq!(rec.unicode, 0x03);
    }

    #[test]
    fn extended_keys_set_enhanced() {
        let up = Key::Named(NamedKey::ArrowUp);
        let rec = record(
            &input(&up, None, Mods::default(), KeyState::Press),
            0x26,
            0xe048,
            0,
        );
        assert_eq!(rec.scan, 0x48);
        assert_eq!(rec.ctrl_state, ENHANCED_KEY);
        assert_eq!(rec.unicode, 0);
    }

    #[test]
    fn modifier_keys_are_sent_with_their_own_state() {
        let shift = Key::Named(NamedKey::Shift);
        let press = record(
            &input(&shift, None, Mods::default(), KeyState::Press),
            0xa0,
            0x2a,
            0,
        );
        assert_eq!(press.vk, 0x10);
        assert!(press.down);
        assert_eq!(press.ctrl_state, SHIFT_PRESSED);
        let held = Mods {
            lshift: true,
            ..Mods::default()
        };
        let release = record(&input(&shift, None, held, KeyState::Release), 0xa0, 0x2a, 0);
        assert!(!release.down);
        assert_eq!(release.ctrl_state, 0);

        let mut rctrl = input(
            &Key::Named(NamedKey::Control),
            None,
            Mods::default(),
            KeyState::Press,
        );
        rctrl.location = KeyLocation::Right;
        let rec = record(&rctrl, 0xa3, 0xe01d, 0);
        assert_eq!(rec.vk, 0x11);
        assert_eq!(rec.ctrl_state, RIGHT_CTRL_PRESSED | ENHANCED_KEY);
    }

    #[test]
    fn release_has_no_char_and_locks_are_kept() {
        let a = Key::Character("a".into());
        let rec = record(
            &input(&a, None, Mods::default(), KeyState::Release),
            0x41,
            0x1e,
            NUMLOCK_ON,
        );
        assert_eq!(encode_win32(&rec), b"\x1b[65;30;0;0;32;1_");
    }

    #[test]
    fn repeat_is_a_key_down() {
        let a = Key::Character("a".into());
        let rec = record(
            &input(&a, Some("a"), Mods::default(), KeyState::Repeat),
            0x41,
            0x1e,
            0,
        );
        assert!(rec.down);
        assert_eq!(rec.unicode, 0x61);
    }

    #[test]
    fn numpad_digits_use_numpad_vks() {
        use winit::keyboard::KeyCode;
        let five = Key::Character("5".into());
        let mut ki = input(&five, Some("5"), Mods::default(), KeyState::Press);
        ki.location = KeyLocation::Numpad;
        ki.physical = Some(KeyCode::Numpad5);
        assert_eq!(numpad_vk(&ki), Some(0x65));
        // Num Lock off: the key is a navigation key, mapped by scancode.
        let home = Key::Named(NamedKey::Home);
        let mut ki = input(&home, None, Mods::default(), KeyState::Press);
        ki.location = KeyLocation::Numpad;
        ki.physical = Some(KeyCode::Numpad7);
        assert_eq!(numpad_vk(&ki), None);
    }
}
