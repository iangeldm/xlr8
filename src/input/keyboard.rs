//! xterm/legacy key encoding: the default when no other protocol is active.

use winit::keyboard::{Key, KeyCode, KeyLocation, NamedKey};

use super::{KeyInput, KeyState, KeyboardMode, Mods};

/// How xterm encodes a functional key.
enum Functional {
    /// `CSI <final>`, `SS3 <final>` in app cursor mode, `CSI 1;<mods> <final>`
    /// with modifiers: arrows, Home/End.
    Cursor(u8),
    /// `SS3 <final>`, `CSI 1;<mods> <final>` with modifiers: F1–F4.
    Ss3(u8),
    /// `CSI <code> ~`, `CSI <code>;<mods> ~` with modifiers: editing keys and
    /// F5–F12.
    Tilde(u8),
}

fn functional(key: NamedKey) -> Option<Functional> {
    use Functional::{Cursor, Ss3, Tilde};
    Some(match key {
        NamedKey::ArrowUp => Cursor(b'A'),
        NamedKey::ArrowDown => Cursor(b'B'),
        NamedKey::ArrowRight => Cursor(b'C'),
        NamedKey::ArrowLeft => Cursor(b'D'),
        NamedKey::Home => Cursor(b'H'),
        NamedKey::End => Cursor(b'F'),
        NamedKey::F1 => Ss3(b'P'),
        NamedKey::F2 => Ss3(b'Q'),
        NamedKey::F3 => Ss3(b'R'),
        NamedKey::F4 => Ss3(b'S'),
        NamedKey::Insert => Tilde(2),
        NamedKey::Delete => Tilde(3),
        NamedKey::PageUp => Tilde(5),
        NamedKey::PageDown => Tilde(6),
        NamedKey::F5 => Tilde(15),
        NamedKey::F6 => Tilde(17),
        NamedKey::F7 => Tilde(18),
        NamedKey::F8 => Tilde(19),
        NamedKey::F9 => Tilde(20),
        NamedKey::F10 => Tilde(21),
        NamedKey::F11 => Tilde(23),
        NamedKey::F12 => Tilde(24),
        _ => return None,
    })
}

/// xterm modifier parameter: `1 + Shift(1) + Alt(2) + Ctrl(4)`.
fn modifier_param(mods: Mods) -> u8 {
    1 + u8::from(mods.shift()) + 2 * u8::from(mods.alt()) + 4 * u8::from(mods.ctrl())
}

fn encode_functional(key: Functional, mods: Mods, app_cursor: bool) -> Vec<u8> {
    let param = modifier_param(mods);
    match key {
        Functional::Cursor(fin) | Functional::Ss3(fin) if param > 1 => {
            format!("\x1b[1;{param}{}", fin as char).into_bytes()
        }
        Functional::Cursor(fin) if !app_cursor => vec![0x1b, b'[', fin],
        Functional::Cursor(fin) | Functional::Ss3(fin) => vec![0x1b, b'O', fin],
        Functional::Tilde(code) if param > 1 => format!("\x1b[{code};{param}~").into_bytes(),
        Functional::Tilde(code) => format!("\x1b[{code}~").into_bytes(),
    }
}

/// xterm bytes for a key, or `None` if the key produces no input (bare
/// modifiers, unsupported keys).
pub fn encode_xterm(input: &KeyInput, mode: &KeyboardMode) -> Option<Vec<u8>> {
    // xterm has no release events; repeats are plain presses.
    if input.state == KeyState::Release {
        return None;
    }
    encode_with(input, mode, ALT_IS_META)
}

/// Whether Alt acts as Meta (`ESC` prefix) for keys that produce text. On
/// macOS Option composes characters (`@`, `#` on many layouts) instead.
pub(super) const ALT_IS_META: bool = !cfg!(target_os = "macos");

/// [`encode_xterm`] with the platform Meta rule as a parameter, so both
/// rules are tested on every OS.
fn encode_with(input: &KeyInput, mode: &KeyboardMode, alt_is_meta: bool) -> Option<Vec<u8>> {
    let mods = input.mods;
    let meta = |bytes: Vec<u8>| {
        if mods.alt() && alt_is_meta {
            let mut out = Vec::with_capacity(bytes.len() + 1);
            out.push(0x1b);
            out.extend_from_slice(&bytes);
            out
        } else {
            bytes
        }
    };

    if mode.app_keypad
        && !mods.ctrl()
        && !mods.alt()
        && let Some(fin) = keypad_ss3(input)
    {
        return Some(vec![0x1b, b'O', fin]);
    }

    if let Key::Named(named) = input.key {
        if let Some(key) = functional(*named) {
            return Some(encode_functional(key, mods, mode.app_cursor));
        }
        match named {
            NamedKey::Enter => {
                if mods.shift() && !mods.ctrl() && !mods.alt() {
                    return Some(b"\x1b\r".to_vec());
                }
                return Some(meta(b"\r".to_vec()));
            }
            NamedKey::Tab if mods.shift() => return Some(b"\x1b[Z".to_vec()),
            NamedKey::Tab => return Some(b"\t".to_vec()),
            NamedKey::Escape => return Some(b"\x1b".to_vec()),
            // Ctrl+Backspace = BS (delete word in PSReadLine); Alt+Backspace =
            // ESC DEL on every OS: there is no composed text to lose.
            NamedKey::Backspace => {
                let byte = if mods.ctrl() { 0x08 } else { 0x7f };
                let mut out = Vec::with_capacity(2);
                if mods.alt() {
                    out.push(0x1b);
                }
                out.push(byte);
                return Some(out);
            }
            NamedKey::Space if mods.ctrl() => return Some(meta(vec![0x00])),
            _ => {}
        }
    }

    // AltGr: Windows reports it as Ctrl+Alt. If the key produced printable
    // text (AltGr+2 = '@' on a Spanish layout), that text is what the user
    // typed.
    if mods.ctrl()
        && mods.alt()
        && let Some(text) = printable(input.text)
    {
        return Some(text.as_bytes().to_vec());
    }

    // Ctrl+<letter or symbol> → C0 control code (Ctrl+C = 0x03).
    if mods.ctrl()
        && let Some(code) = single_char(input.key).and_then(ctrl_code)
    {
        return Some(meta(vec![code]));
    }

    // Text. With Alt as Meta, fall back to the logical key when the platform
    // reports no text for Alt+key.
    let text = printable(input.text).or_else(|| {
        if mods.alt() && alt_is_meta && !mods.ctrl() {
            match input.key {
                Key::Character(chars) => printable(Some(chars.as_str())),
                Key::Named(NamedKey::Space) => Some(" "),
                _ => None,
            }
        } else {
            None
        }
    })?;
    let bytes = text.as_bytes().to_vec();
    Some(if mods.ctrl() { bytes } else { meta(bytes) })
}

/// Final byte of the SS3 form (`ESC O <fin>`) of a keypad key in
/// application keypad mode (DECKPAM). Only keys that type a character or
/// Enter: with Num Lock off the keypad reports navigation keys, which keep
/// their normal encoding. Matched by physical key, so the decimal key is `n`
/// even on layouts where it types ','.
fn keypad_ss3(input: &KeyInput) -> Option<u8> {
    if input.location != KeyLocation::Numpad
        || !matches!(input.key, Key::Character(_) | Key::Named(NamedKey::Enter))
    {
        return None;
    }
    Some(match input.physical? {
        KeyCode::Numpad0 => b'p',
        KeyCode::Numpad1 => b'q',
        KeyCode::Numpad2 => b'r',
        KeyCode::Numpad3 => b's',
        KeyCode::Numpad4 => b't',
        KeyCode::Numpad5 => b'u',
        KeyCode::Numpad6 => b'v',
        KeyCode::Numpad7 => b'w',
        KeyCode::Numpad8 => b'x',
        KeyCode::Numpad9 => b'y',
        KeyCode::NumpadEnter => b'M',
        KeyCode::NumpadAdd => b'k',
        KeyCode::NumpadSubtract => b'm',
        KeyCode::NumpadMultiply => b'j',
        KeyCode::NumpadDivide => b'o',
        KeyCode::NumpadDecimal => b'n',
        _ => return None,
    })
}

/// `text` if it is non-empty and has no control characters.
pub(super) fn printable(text: Option<&str>) -> Option<&str> {
    text.filter(|t| !t.is_empty() && !t.chars().any(char::is_control))
}

/// The logical key's character, if it is exactly one.
pub(super) fn single_char(key: &Key) -> Option<char> {
    let Key::Character(chars) = key else {
        return None;
    };
    let mut it = chars.chars();
    match (it.next(), it.next()) {
        (Some(c), None) => Some(c),
        _ => None,
    }
}

/// C0 code for Ctrl+`c`, as xterm sends it.
pub(super) fn ctrl_code(c: char) -> Option<u8> {
    Some(match c {
        'a'..='z' | 'A'..='Z' => (c.to_ascii_lowercase() as u8) & 0x1f,
        '@' | '2' => 0x00,
        '[' => 0x1b,
        '\\' => 0x1c,
        ']' => 0x1d,
        '^' | '6' => 0x1e,
        '_' | '-' | '/' => 0x1f,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::Mods;
    use winit::keyboard::KeyLocation;

    const CTRL: Mods = Mods {
        lshift: false,
        rshift: false,
        lctrl: true,
        rctrl: false,
        lalt: false,
        ralt: false,
        lsuper: false,
        rsuper: false,
        caps_lock: false,
        num_lock: false,
    };

    fn encode(key: &Key, text: Option<&str>, mods: Mods, app_cursor: bool) -> Option<Vec<u8>> {
        let input = KeyInput {
            key,
            text,
            physical: None,
            key_without_mods: None,
            location: KeyLocation::Standard,
            mods,
            state: KeyState::Press,
        };
        let mode = KeyboardMode {
            app_cursor,
            ..KeyboardMode::default()
        };
        encode_xterm(&input, &mode)
    }

    fn named(key: NamedKey) -> Option<Vec<u8>> {
        encode(&Key::Named(key), None, Mods::default(), false)
    }

    #[test]
    fn enter_sends_carriage_return() {
        assert_eq!(named(NamedKey::Enter), Some(b"\r".to_vec()));
    }

    #[test]
    fn shift_enter_and_alt_enter_send_esc_cr() {
        assert_eq!(named_with(NamedKey::Enter, SHIFT, false), b"\x1b\r");
        assert_eq!(
            encode_meta(&Key::Named(NamedKey::Enter), None, ALT, true),
            Some(b"\x1b\r".to_vec())
        );
    }

    #[test]
    fn backspace_sends_del() {
        assert_eq!(named(NamedKey::Backspace), Some(b"\x7f".to_vec()));
    }

    #[test]
    fn arrows_send_csi_sequences() {
        assert_eq!(named(NamedKey::ArrowUp), Some(b"\x1b[A".to_vec()));
        assert_eq!(named(NamedKey::ArrowDown), Some(b"\x1b[B".to_vec()));
        assert_eq!(named(NamedKey::ArrowRight), Some(b"\x1b[C".to_vec()));
        assert_eq!(named(NamedKey::ArrowLeft), Some(b"\x1b[D".to_vec()));
    }

    #[test]
    fn arrows_in_app_cursor_mode_send_ss3() {
        let up = encode(&Key::Named(NamedKey::ArrowUp), None, Mods::default(), true);
        assert_eq!(up, Some(b"\x1bOA".to_vec()));
    }

    const SHIFT: Mods = Mods {
        lshift: true,
        lctrl: false,
        ..CTRL
    };
    const ALT: Mods = Mods {
        lalt: true,
        lctrl: false,
        ..CTRL
    };

    fn named_with(key: NamedKey, mods: Mods, app_cursor: bool) -> Vec<u8> {
        encode(&Key::Named(key), None, mods, app_cursor).unwrap_or_default()
    }

    #[test]
    fn modifier_param_sums_shift_alt_ctrl() {
        assert_eq!(modifier_param(Mods::default()), 1);
        assert_eq!(modifier_param(SHIFT), 2);
        assert_eq!(modifier_param(ALT), 3);
        assert_eq!(modifier_param(CTRL), 5);
        let all = Mods {
            lshift: true,
            lalt: true,
            ..CTRL
        };
        assert_eq!(modifier_param(all), 8);
        // Right-hand modifiers count the same.
        let rctrl = Mods {
            lctrl: false,
            rctrl: true,
            ..CTRL
        };
        assert_eq!(modifier_param(rctrl), 5);
    }

    #[test]
    fn cursor_keys_with_modifiers() {
        let cases: [(NamedKey, u8); 6] = [
            (NamedKey::ArrowUp, b'A'),
            (NamedKey::ArrowDown, b'B'),
            (NamedKey::ArrowRight, b'C'),
            (NamedKey::ArrowLeft, b'D'),
            (NamedKey::Home, b'H'),
            (NamedKey::End, b'F'),
        ];
        for (key, fin) in cases {
            let fin = fin as char;
            assert_eq!(
                named_with(key, Mods::default(), false),
                format!("\x1b[{fin}").into_bytes()
            );
            assert_eq!(
                named_with(key, Mods::default(), true),
                format!("\x1bO{fin}").into_bytes()
            );
            for (mods, param) in [(SHIFT, 2), (ALT, 3), (CTRL, 5)] {
                let want = format!("\x1b[1;{param}{fin}").into_bytes();
                assert_eq!(named_with(key, mods, false), want, "{key:?} {param}");
                // Modified cursor keys ignore app cursor mode.
                assert_eq!(named_with(key, mods, true), want, "{key:?} {param} app");
            }
        }
    }

    #[test]
    fn ctrl_up_sends_csi_1_5_a() {
        assert_eq!(named_with(NamedKey::ArrowUp, CTRL, false), b"\x1b[1;5A");
    }

    #[test]
    fn f1_to_f4_use_ss3() {
        let cases = [
            (NamedKey::F1, 'P'),
            (NamedKey::F2, 'Q'),
            (NamedKey::F3, 'R'),
            (NamedKey::F4, 'S'),
        ];
        for (key, fin) in cases {
            assert_eq!(
                named_with(key, Mods::default(), false),
                format!("\x1bO{fin}").into_bytes()
            );
            assert_eq!(
                named_with(key, Mods::default(), true),
                format!("\x1bO{fin}").into_bytes()
            );
            for (mods, param) in [(SHIFT, 2), (ALT, 3), (CTRL, 5)] {
                assert_eq!(
                    named_with(key, mods, false),
                    format!("\x1b[1;{param}{fin}").into_bytes(),
                    "{key:?} {param}"
                );
            }
        }
    }

    #[test]
    fn tilde_keys_with_and_without_modifiers() {
        let cases = [
            (NamedKey::Insert, 2),
            (NamedKey::Delete, 3),
            (NamedKey::PageUp, 5),
            (NamedKey::PageDown, 6),
            (NamedKey::F5, 15),
            (NamedKey::F6, 17),
            (NamedKey::F7, 18),
            (NamedKey::F8, 19),
            (NamedKey::F9, 20),
            (NamedKey::F10, 21),
            (NamedKey::F11, 23),
            (NamedKey::F12, 24),
        ];
        for (key, code) in cases {
            assert_eq!(
                named_with(key, Mods::default(), false),
                format!("\x1b[{code}~").into_bytes()
            );
            for (mods, param) in [(SHIFT, 2), (ALT, 3), (CTRL, 5)] {
                assert_eq!(
                    named_with(key, mods, false),
                    format!("\x1b[{code};{param}~").into_bytes(),
                    "{key:?} {param}"
                );
            }
        }
    }

    #[test]
    fn spec_examples() {
        assert_eq!(named_with(NamedKey::F5, SHIFT, false), b"\x1b[15;2~");
        assert_eq!(named_with(NamedKey::F1, Mods::default(), false), b"\x1bOP");
        assert_eq!(named_with(NamedKey::PageUp, ALT, false), b"\x1b[5;3~");
    }

    #[test]
    fn ctrl_c_sends_etx() {
        let key = Key::Character("c".into());
        assert_eq!(encode(&key, Some("\x03"), CTRL, false), Some(vec![0x03]));
    }

    #[test]
    fn printable_text_is_sent_as_utf8() {
        let key = Key::Character("ñ".into());
        assert_eq!(
            encode(&key, Some("ñ"), Mods::default(), false),
            Some("ñ".as_bytes().to_vec())
        );
    }

    #[test]
    fn altgr_text_is_not_treated_as_ctrl() {
        // Spanish layout: AltGr+2 = '@', reported with Ctrl+Alt on Windows.
        let key = Key::Character("@".into());
        let mods = Mods { lalt: true, ..CTRL };
        assert_eq!(encode(&key, Some("@"), mods, false), Some(b"@".to_vec()));
    }

    #[test]
    fn altgr_euro_is_sent_as_text() {
        // Spanish layout: AltGr+E = '€'; logical key under Ctrl+Alt is 'e'.
        let key = Key::Character("e".into());
        let mods = Mods { ralt: true, ..CTRL };
        assert_eq!(
            encode(&key, Some("€"), mods, false),
            Some("€".as_bytes().to_vec())
        );
    }

    /// Encodes with an explicit Meta rule (`alt_is_meta`).
    fn encode_meta(
        key: &Key,
        text: Option<&str>,
        mods: Mods,
        alt_is_meta: bool,
    ) -> Option<Vec<u8>> {
        let input = KeyInput {
            key,
            text,
            physical: None,
            key_without_mods: None,
            location: KeyLocation::Standard,
            mods,
            state: KeyState::Press,
        };
        encode_with(&input, &KeyboardMode::default(), alt_is_meta)
    }

    fn ch(c: &str) -> Key {
        Key::Character(c.into())
    }

    #[test]
    fn shift_tab_sends_csi_z() {
        assert_eq!(named_with(NamedKey::Tab, SHIFT, false), b"\x1b[Z");
        assert_eq!(named_with(NamedKey::Tab, Mods::default(), false), b"\t");
    }

    #[test]
    fn ctrl_space_sends_nul() {
        assert_eq!(
            encode(&Key::Named(NamedKey::Space), Some(" "), CTRL, false),
            Some(vec![0x00])
        );
        assert_eq!(
            encode(
                &Key::Named(NamedKey::Space),
                Some(" "),
                Mods::default(),
                false
            ),
            Some(b" ".to_vec())
        );
    }

    #[test]
    fn backspace_variants() {
        assert_eq!(named_with(NamedKey::Backspace, CTRL, false), [0x08]);
        assert_eq!(named_with(NamedKey::Backspace, ALT, false), [0x1b, 0x7f]);
        assert_eq!(
            named_with(NamedKey::Backspace, Mods::default(), false),
            [0x7f]
        );
    }

    #[test]
    fn ctrl_symbols_send_c0_codes() {
        let cases = [
            ("@", 0x00),
            ("2", 0x00),
            ("[", 0x1b),
            ("\\", 0x1c),
            ("]", 0x1d),
            ("^", 0x1e),
            ("6", 0x1e),
            ("_", 0x1f),
            ("-", 0x1f),
            ("/", 0x1f),
        ];
        for (key, code) in cases {
            assert_eq!(
                encode(&ch(key), None, CTRL, false),
                Some(vec![code]),
                "{key}"
            );
        }
        // Ctrl+<other digit> is not mapped: falls back to the (absent) text.
        assert_eq!(encode(&ch("1"), None, CTRL, false), None);
    }

    #[test]
    fn alt_is_meta_on_windows_and_linux() {
        assert_eq!(
            encode_meta(&ch("b"), Some("b"), ALT, true),
            Some(b"\x1bb".to_vec())
        );
        // No text reported for Alt+key: the logical key is used.
        assert_eq!(
            encode_meta(&ch("b"), None, ALT, true),
            Some(b"\x1bb".to_vec())
        );
        // Ctrl+Alt+letter without AltGr text: ESC + control code.
        let ctrl_alt = Mods { lalt: true, ..CTRL };
        assert_eq!(
            encode_meta(&ch("c"), None, ctrl_alt, true),
            Some(vec![0x1b, 0x03])
        );
    }

    #[test]
    fn option_composes_text_on_macos() {
        // Spanish Mac layout: Option+2 = '@'.
        assert_eq!(
            encode_meta(&ch("2"), Some("@"), ALT, false),
            Some(b"@".to_vec())
        );
        assert_eq!(encode_meta(&ch("b"), None, ALT, false), None);
        // Ctrl still sends control codes on macOS.
        assert_eq!(
            encode_meta(&ch("c"), Some("\x03"), CTRL, false),
            Some(vec![0x03])
        );
    }

    fn keypad(key: Key, text: Option<&str>, code: KeyCode, app_keypad: bool) -> Option<Vec<u8>> {
        let input = KeyInput {
            key: &key,
            text,
            physical: Some(code),
            key_without_mods: None,
            location: KeyLocation::Numpad,
            mods: Mods::default(),
            state: KeyState::Press,
        };
        let mode = KeyboardMode {
            app_keypad,
            ..KeyboardMode::default()
        };
        encode_xterm(&input, &mode)
    }

    #[test]
    fn keypad_in_app_mode_sends_ss3() {
        let digits = [
            KeyCode::Numpad0,
            KeyCode::Numpad1,
            KeyCode::Numpad2,
            KeyCode::Numpad3,
            KeyCode::Numpad4,
            KeyCode::Numpad5,
            KeyCode::Numpad6,
            KeyCode::Numpad7,
            KeyCode::Numpad8,
            KeyCode::Numpad9,
        ];
        for (i, code) in digits.into_iter().enumerate() {
            let digit = i.to_string();
            let fin = b'p' + i as u8;
            assert_eq!(
                keypad(ch(&digit), Some(&digit), code, true),
                Some(vec![0x1b, b'O', fin]),
                "{code:?}"
            );
        }
        let symbols = [
            ("+", KeyCode::NumpadAdd, b'k'),
            ("-", KeyCode::NumpadSubtract, b'm'),
            ("*", KeyCode::NumpadMultiply, b'j'),
            ("/", KeyCode::NumpadDivide, b'o'),
            // Spanish layout: the decimal key types ','.
            (",", KeyCode::NumpadDecimal, b'n'),
        ];
        for (text, code, fin) in symbols {
            assert_eq!(
                keypad(ch(text), Some(text), code, true),
                Some(vec![0x1b, b'O', fin]),
                "{code:?}"
            );
        }
        assert_eq!(
            keypad(
                Key::Named(NamedKey::Enter),
                Some("\r"),
                KeyCode::NumpadEnter,
                true
            ),
            Some(b"\x1bOM".to_vec())
        );
    }

    #[test]
    fn keypad_without_app_mode_sends_text() {
        assert_eq!(
            keypad(ch("5"), Some("5"), KeyCode::Numpad5, false),
            Some(b"5".to_vec())
        );
        assert_eq!(
            keypad(ch("+"), Some("+"), KeyCode::NumpadAdd, false),
            Some(b"+".to_vec())
        );
        assert_eq!(
            keypad(
                Key::Named(NamedKey::Enter),
                Some("\r"),
                KeyCode::NumpadEnter,
                false
            ),
            Some(b"\r".to_vec())
        );
    }

    #[test]
    fn keypad_navigation_keeps_normal_encoding() {
        // Num Lock off: keypad 8 reports ArrowUp.
        assert_eq!(
            keypad(Key::Named(NamedKey::ArrowUp), None, KeyCode::Numpad8, true),
            Some(b"\x1b[A".to_vec())
        );
    }

    #[test]
    fn main_row_digits_ignore_app_keypad() {
        let input = KeyInput {
            key: &ch("5"),
            text: Some("5"),
            physical: Some(KeyCode::Digit5),
            key_without_mods: None,
            location: KeyLocation::Standard,
            mods: Mods::default(),
            state: KeyState::Press,
        };
        let mode = KeyboardMode {
            app_keypad: true,
            ..KeyboardMode::default()
        };
        assert_eq!(encode_xterm(&input, &mode), Some(b"5".to_vec()));
    }
}
