//! kitty keyboard protocol (CSI u).
//!
//! <https://sw.kovidgoyal.net/kitty/keyboard-protocol/>. `alacritty_terminal`
//! tracks the flags the application pushes; this module only encodes keys.
//! Implemented so far: flags 1 (disambiguate) and 8 (all keys as escapes).

use std::ops::BitOr;

use alacritty_terminal::term::TermMode;
use winit::keyboard::{Key, KeyCode, KeyLocation, NamedKey};

use super::keyboard::{ALT_IS_META, printable, single_char};
use super::{KeyInput, KeyState, Mods};

/// Progressive enhancement flags pushed by the application. A plain
/// newtype instead of the `bitflags` crate: five constants do not justify a
/// direct dependency.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KittyFlags(u8);

impl KittyFlags {
    pub const DISAMBIGUATE: Self = Self(1);
    pub const EVENT_TYPES: Self = Self(2);
    pub const ALTERNATE_KEYS: Self = Self(4);
    pub const ALL_KEYS_AS_ESC: Self = Self(8);
    pub const ASSOCIATED_TEXT: Self = Self(16);

    pub const fn empty() -> Self {
        Self(0)
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    /// The flags active in the terminal mode.
    pub fn from_mode(mode: TermMode) -> Self {
        let pairs = [
            (TermMode::DISAMBIGUATE_ESC_CODES, Self::DISAMBIGUATE),
            (TermMode::REPORT_EVENT_TYPES, Self::EVENT_TYPES),
            (TermMode::REPORT_ALTERNATE_KEYS, Self::ALTERNATE_KEYS),
            (TermMode::REPORT_ALL_KEYS_AS_ESC, Self::ALL_KEYS_AS_ESC),
            (TermMode::REPORT_ASSOCIATED_TEXT, Self::ASSOCIATED_TEXT),
        ];
        pairs
            .into_iter()
            .filter(|(mode_bit, _)| mode.contains(*mode_bit))
            .fold(Self::empty(), |acc, (_, flag)| acc | flag)
    }
}

impl BitOr for KittyFlags {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}

/// Modifier bits of the protocol (the parameter is `1 + bits`).
const SHIFT: u8 = 1;
const ALT: u8 = 2;
const CTRL: u8 = 4;
const SUPER: u8 = 8;
const HYPER: u8 = 16;
const META: u8 = 32;
const CAPS_LOCK: u8 = 64;
const NUM_LOCK: u8 = 128;

fn mod_bits(mods: Mods) -> u8 {
    let mut bits = 0;
    for (on, bit) in [
        (mods.shift(), SHIFT),
        (mods.alt(), ALT),
        (mods.ctrl(), CTRL),
        (mods.super_key(), SUPER),
        (mods.caps_lock, CAPS_LOCK),
        (mods.num_lock, NUM_LOCK),
    ] {
        if on {
            bits |= bit;
        }
    }
    bits
}

/// How a key is written in the protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KittyKey {
    /// `CSI code[;mods] u`.
    Unicode(u32),
    /// `CSI [number[;mods]] final`: the legacy functional forms. Number 1
    /// is omitted when there are no modifiers (`CSI A`).
    Legacy(u32, u8),
}

/// Code of a functional (non-text) key from the protocol's table, plus the
/// modifier bit the key itself sets, if it is a modifier key.
fn functional(key: NamedKey, location: KeyLocation) -> Option<(KittyKey, u8)> {
    use KittyKey::{Legacy, Unicode};
    let right = location == KeyLocation::Right;
    let side = |left: u32, right_code: u32| if right { right_code } else { left };
    Some(match key {
        NamedKey::Escape => (Unicode(27), 0),
        NamedKey::Enter => (Unicode(13), 0),
        NamedKey::Tab => (Unicode(9), 0),
        NamedKey::Backspace => (Unicode(127), 0),
        NamedKey::Insert => (Legacy(2, b'~'), 0),
        NamedKey::Delete => (Legacy(3, b'~'), 0),
        NamedKey::ArrowLeft => (Legacy(1, b'D'), 0),
        NamedKey::ArrowRight => (Legacy(1, b'C'), 0),
        NamedKey::ArrowUp => (Legacy(1, b'A'), 0),
        NamedKey::ArrowDown => (Legacy(1, b'B'), 0),
        NamedKey::PageUp => (Legacy(5, b'~'), 0),
        NamedKey::PageDown => (Legacy(6, b'~'), 0),
        NamedKey::Home => (Legacy(1, b'H'), 0),
        NamedKey::End => (Legacy(1, b'F'), 0),
        NamedKey::CapsLock => (Unicode(57358), 0),
        NamedKey::ScrollLock => (Unicode(57359), 0),
        NamedKey::NumLock => (Unicode(57360), 0),
        NamedKey::PrintScreen => (Unicode(57361), 0),
        NamedKey::Pause => (Unicode(57362), 0),
        NamedKey::ContextMenu => (Unicode(57363), 0),
        NamedKey::F1 => (Legacy(1, b'P'), 0),
        NamedKey::F2 => (Legacy(1, b'Q'), 0),
        // `CSI R` would clash with the cursor position report.
        NamedKey::F3 => (Legacy(13, b'~'), 0),
        NamedKey::F4 => (Legacy(1, b'S'), 0),
        NamedKey::F5 => (Legacy(15, b'~'), 0),
        NamedKey::F6 => (Legacy(17, b'~'), 0),
        NamedKey::F7 => (Legacy(18, b'~'), 0),
        NamedKey::F8 => (Legacy(19, b'~'), 0),
        NamedKey::F9 => (Legacy(20, b'~'), 0),
        NamedKey::F10 => (Legacy(21, b'~'), 0),
        NamedKey::F11 => (Legacy(23, b'~'), 0),
        NamedKey::F12 => (Legacy(24, b'~'), 0),
        NamedKey::F13 => (Unicode(57376), 0),
        NamedKey::F14 => (Unicode(57377), 0),
        NamedKey::F15 => (Unicode(57378), 0),
        NamedKey::F16 => (Unicode(57379), 0),
        NamedKey::F17 => (Unicode(57380), 0),
        NamedKey::F18 => (Unicode(57381), 0),
        NamedKey::F19 => (Unicode(57382), 0),
        NamedKey::F20 => (Unicode(57383), 0),
        NamedKey::F21 => (Unicode(57384), 0),
        NamedKey::F22 => (Unicode(57385), 0),
        NamedKey::F23 => (Unicode(57386), 0),
        NamedKey::F24 => (Unicode(57387), 0),
        NamedKey::F25 => (Unicode(57388), 0),
        NamedKey::F26 => (Unicode(57389), 0),
        NamedKey::F27 => (Unicode(57390), 0),
        NamedKey::F28 => (Unicode(57391), 0),
        NamedKey::F29 => (Unicode(57392), 0),
        NamedKey::F30 => (Unicode(57393), 0),
        NamedKey::F31 => (Unicode(57394), 0),
        NamedKey::F32 => (Unicode(57395), 0),
        NamedKey::F33 => (Unicode(57396), 0),
        NamedKey::F34 => (Unicode(57397), 0),
        NamedKey::F35 => (Unicode(57398), 0),
        NamedKey::MediaPlay => (Unicode(57428), 0),
        NamedKey::MediaPause => (Unicode(57429), 0),
        NamedKey::MediaPlayPause => (Unicode(57430), 0),
        NamedKey::MediaStop => (Unicode(57432), 0),
        NamedKey::MediaFastForward => (Unicode(57433), 0),
        NamedKey::MediaRewind => (Unicode(57434), 0),
        NamedKey::MediaTrackNext => (Unicode(57435), 0),
        NamedKey::MediaTrackPrevious => (Unicode(57436), 0),
        NamedKey::MediaRecord => (Unicode(57437), 0),
        NamedKey::AudioVolumeDown => (Unicode(57438), 0),
        NamedKey::AudioVolumeUp => (Unicode(57439), 0),
        NamedKey::AudioVolumeMute => (Unicode(57440), 0),
        NamedKey::Shift => (Unicode(side(57441, 57447)), SHIFT),
        NamedKey::Control => (Unicode(side(57442, 57448)), CTRL),
        NamedKey::Alt => (Unicode(side(57443, 57449)), ALT),
        NamedKey::Super => (Unicode(side(57444, 57450)), SUPER),
        NamedKey::Hyper => (Unicode(side(57445, 57451)), HYPER),
        NamedKey::Meta => (Unicode(side(57446, 57452)), META),
        NamedKey::AltGraph => (Unicode(57453), 0),
        _ => return None,
    })
}

/// Code of a keypad key (`KP_*` in the protocol's table), by physical key.
fn keypad(physical: KeyCode) -> Option<u32> {
    Some(match physical {
        KeyCode::Numpad0 => 57399,
        KeyCode::Numpad1 => 57400,
        KeyCode::Numpad2 => 57401,
        KeyCode::Numpad3 => 57402,
        KeyCode::Numpad4 => 57403,
        KeyCode::Numpad5 => 57404,
        KeyCode::Numpad6 => 57405,
        KeyCode::Numpad7 => 57406,
        KeyCode::Numpad8 => 57407,
        KeyCode::Numpad9 => 57408,
        KeyCode::NumpadDecimal => 57409,
        KeyCode::NumpadDivide => 57410,
        KeyCode::NumpadMultiply => 57411,
        KeyCode::NumpadSubtract => 57412,
        KeyCode::NumpadAdd => 57413,
        KeyCode::NumpadEnter => 57414,
        KeyCode::NumpadEqual => 57415,
        _ => return None,
    })
}

/// Keypad code for a key that types a character or Enter on the keypad.
/// With Num Lock off the keypad reports navigation keys, which keep their
/// normal codes.
fn keypad_code(input: &KeyInput) -> Option<u32> {
    if input.location != KeyLocation::Numpad
        || !matches!(input.key, Key::Character(_) | Key::Named(NamedKey::Enter))
    {
        return None;
    }
    keypad(input.physical?)
}

/// Event type field: press is the default and is omitted.
const EVENT_PRESS: u8 = 1;
const EVENT_REPEAT: u8 = 2;
const EVENT_RELEASE: u8 = 3;

/// One encoded key event.
struct Report<'a> {
    key: KittyKey,
    /// Flag 4: the shifted key, if Shift is held and it differs.
    shifted: Option<u32>,
    /// Flag 4: the key in the PC-101 US layout, if it differs.
    base_layout: Option<u32>,
    bits: u8,
    event: u8,
    /// Flag 16: text the key produces.
    text: Option<&'a str>,
}

impl Report<'_> {
    fn write(&self) -> Vec<u8> {
        let param = 1 + u32::from(self.bits);
        let mut out = String::from("\x1b[");
        match self.key {
            KittyKey::Unicode(code) => {
                out.push_str(&code.to_string());
                match (self.shifted, self.base_layout) {
                    (Some(shifted), Some(base)) => out.push_str(&format!(":{shifted}:{base}")),
                    (Some(shifted), None) => out.push_str(&format!(":{shifted}")),
                    (None, Some(base)) => out.push_str(&format!("::{base}")),
                    (None, None) => {}
                }
                if param > 1 || self.event != EVENT_PRESS || self.text.is_some() {
                    out.push_str(&format!(";{param}"));
                    if self.event != EVENT_PRESS {
                        out.push_str(&format!(":{}", self.event));
                    }
                }
                if let Some(text) = self.text {
                    let codepoints: Vec<String> =
                        text.chars().map(|c| u32::from(c).to_string()).collect();
                    out.push(';');
                    out.push_str(&codepoints.join(":"));
                }
                out.push('u');
            }
            KittyKey::Legacy(number, fin) => {
                if param > 1 || self.event != EVENT_PRESS {
                    out.push_str(&format!("{number};{param}"));
                    if self.event != EVENT_PRESS {
                        out.push_str(&format!(":{}", self.event));
                    }
                } else if number != 1 {
                    out.push_str(&number.to_string());
                }
                out.push(fin as char);
            }
        }
        out.into_bytes()
    }
}

/// The key at `physical` in the PC-101 US layout (flag 4's base layout key).
fn us_layout(physical: KeyCode) -> Option<char> {
    Some(match physical {
        KeyCode::KeyA => 'a',
        KeyCode::KeyB => 'b',
        KeyCode::KeyC => 'c',
        KeyCode::KeyD => 'd',
        KeyCode::KeyE => 'e',
        KeyCode::KeyF => 'f',
        KeyCode::KeyG => 'g',
        KeyCode::KeyH => 'h',
        KeyCode::KeyI => 'i',
        KeyCode::KeyJ => 'j',
        KeyCode::KeyK => 'k',
        KeyCode::KeyL => 'l',
        KeyCode::KeyM => 'm',
        KeyCode::KeyN => 'n',
        KeyCode::KeyO => 'o',
        KeyCode::KeyP => 'p',
        KeyCode::KeyQ => 'q',
        KeyCode::KeyR => 'r',
        KeyCode::KeyS => 's',
        KeyCode::KeyT => 't',
        KeyCode::KeyU => 'u',
        KeyCode::KeyV => 'v',
        KeyCode::KeyW => 'w',
        KeyCode::KeyX => 'x',
        KeyCode::KeyY => 'y',
        KeyCode::KeyZ => 'z',
        KeyCode::Digit0 => '0',
        KeyCode::Digit1 => '1',
        KeyCode::Digit2 => '2',
        KeyCode::Digit3 => '3',
        KeyCode::Digit4 => '4',
        KeyCode::Digit5 => '5',
        KeyCode::Digit6 => '6',
        KeyCode::Digit7 => '7',
        KeyCode::Digit8 => '8',
        KeyCode::Digit9 => '9',
        KeyCode::Minus => '-',
        KeyCode::Equal => '=',
        KeyCode::BracketLeft => '[',
        KeyCode::BracketRight => ']',
        KeyCode::Backslash => '\\',
        KeyCode::Semicolon => ';',
        KeyCode::Quote => '\'',
        KeyCode::Backquote => '`',
        KeyCode::Comma => ',',
        KeyCode::Period => '.',
        KeyCode::Slash => '/',
        KeyCode::Space => ' ',
        _ => return None,
    })
}

/// Lowercase form of `c` if it is a single character.
fn lower(c: char) -> char {
    let mut it = c.to_lowercase();
    match (it.next(), it.next()) {
        (Some(l), None) => l,
        _ => c,
    }
}

/// Bytes for a key under the kitty protocol, or `None` when the key keeps
/// its legacy (xterm) encoding under `flags`, or is not reported at all.
pub fn encode_kitty(input: &KeyInput, flags: KittyFlags) -> Option<Vec<u8>> {
    encode_with(input, flags, ALT_IS_META)
}

/// [`encode_kitty`] with the platform Meta rule as a parameter, so both
/// rules are tested on every OS.
fn encode_with(input: &KeyInput, flags: KittyFlags, alt_is_meta: bool) -> Option<Vec<u8>> {
    let all_keys = flags.contains(KittyFlags::ALL_KEYS_AS_ESC);
    let event_types = flags.contains(KittyFlags::EVENT_TYPES);
    let event = match input.state {
        KeyState::Press => EVENT_PRESS,
        KeyState::Repeat if event_types => EVENT_REPEAT,
        KeyState::Repeat => EVENT_PRESS,
        // Releases are only reported with flag 2.
        KeyState::Release if event_types => EVENT_RELEASE,
        KeyState::Release => return None,
    };
    let release = event == EVENT_RELEASE;
    let mut report = Report {
        key: KittyKey::Unicode(0),
        shifted: None,
        base_layout: None,
        bits: mod_bits(input.mods),
        event,
        text: None,
    };

    if all_keys && let Some(code) = keypad_code(input) {
        report.key = KittyKey::Unicode(code);
        return Some(report.write());
    }

    if let Key::Named(named) = input.key
        && let Some((key, own_bit)) = functional(*named, input.location)
    {
        // A modifier key sets its own bit while pressed and clears it
        // on release.
        if release {
            report.bits &= !own_bit;
        } else {
            report.bits |= own_bit;
        }
        let bits = report.bits;
        let modifier_like = own_bit != 0
            || matches!(
                named,
                NamedKey::AltGraph | NamedKey::CapsLock | NamedKey::NumLock | NamedKey::ScrollLock
            );
        let legacy = if modifier_like {
            // Modifier and lock keys are only reported with flag 8.
            !all_keys
        } else {
            match key {
                // Enter, Tab and Backspace keep their legacy bytes
                // without modifiers, so a shell stays usable if an app
                // crashes without popping its flags. Their releases are
                // only reported with flag 8.
                KittyKey::Unicode(9 | 13 | 127) => !all_keys && (bits == 0 || release),
                // Esc and keys with no legacy encoding (F13+, media
                // keys) are always reported.
                KittyKey::Unicode(_) => false,
                // Legacy functional keys keep xterm's encoding (which
                // honors DECCKM) when unmodified.
                KittyKey::Legacy(..) => !all_keys && bits == 0 && !release,
            }
        };
        if legacy {
            return None;
        }
        report.key = key;
        return Some(report.write());
    }

    let associated_text = flags.contains(KittyFlags::ASSOCIATED_TEXT) && !release;
    let alternates = flags.contains(KittyFlags::ALTERNATE_KEYS);

    // Text keys. AltGr (Ctrl+Alt on Windows) and macOS Option produce
    // composed text: that text is the key, without those modifiers.
    let composed = printable(input.text).filter(|_| {
        let altgr = input.mods.ctrl() && input.mods.alt();
        let option = input.mods.alt() && !alt_is_meta && !input.mods.ctrl();
        altgr || option
    });
    if let Some(text) = composed {
        if !all_keys && !release {
            return None;
        }
        let mut chars = text.chars();
        let (Some(c), None) = (chars.next(), chars.next()) else {
            return None;
        };
        report.key = KittyKey::Unicode(u32::from(c));
        report.bits &= !(CTRL | ALT);
        report.text = associated_text.then_some(text);
        return Some(report.write());
    }

    // The key's code is its unshifted character in the current layout.
    let logical = match input.key {
        Key::Named(NamedKey::Space) => ' ',
        key => single_char(key)?,
    };
    let code = input
        .key_without_mods
        .and_then(single_char)
        .map_or_else(|| lower(logical), lower);
    // Shift alone does not make a text key ambiguous: its text is enough.
    let ambiguous = report.bits & !(SHIFT | CAPS_LOCK | NUM_LOCK) != 0;
    if !all_keys && !ambiguous && !release {
        return None;
    }

    report.key = KittyKey::Unicode(u32::from(code));
    if alternates {
        if input.mods.shift() && logical != code {
            report.shifted = Some(u32::from(logical));
        }
        report.base_layout = input
            .physical
            .and_then(us_layout)
            .filter(|base| *base != code)
            .map(u32::from);
    }
    // Text typed with Ctrl or Alt (as Meta) is not text the user meant.
    let meta = input.mods.alt() && alt_is_meta;
    if associated_text && !input.mods.ctrl() && !meta {
        report.text = printable(input.text);
    }
    Some(report.write())
}

#[cfg(test)]
mod tests {
    use super::*;

    const D: KittyFlags = KittyFlags::DISAMBIGUATE;
    const ALL: KittyFlags = KittyFlags(1 | 8);

    fn mods(shift: bool, alt: bool, ctrl: bool) -> Mods {
        Mods {
            lshift: shift,
            lalt: alt,
            lctrl: ctrl,
            ..Mods::default()
        }
    }

    fn enc(key: Key, text: Option<&str>, m: Mods, flags: KittyFlags) -> Option<Vec<u8>> {
        let input = KeyInput {
            key: &key,
            text,
            physical: None,
            key_without_mods: None,
            location: KeyLocation::Standard,
            mods: m,
            state: KeyState::Press,
        };
        encode_with(&input, flags, true)
    }

    fn named(key: NamedKey, m: Mods, flags: KittyFlags) -> Option<Vec<u8>> {
        enc(Key::Named(key), None, m, flags)
    }

    fn ch(c: &str) -> Key {
        Key::Character(c.into())
    }

    fn bytes(s: &str) -> Option<Vec<u8>> {
        Some(s.as_bytes().to_vec())
    }

    #[test]
    fn flags_from_term_mode() {
        assert!(KittyFlags::from_mode(TermMode::empty()).is_empty());
        let mode = TermMode::DISAMBIGUATE_ESC_CODES | TermMode::REPORT_ALL_KEYS_AS_ESC;
        assert_eq!(KittyFlags::from_mode(mode), ALL);
        assert_eq!(
            KittyFlags::from_mode(TermMode::KITTY_KEYBOARD_PROTOCOL),
            KittyFlags(31)
        );
    }

    #[test]
    fn shift_enter_with_disambiguate() {
        assert_eq!(
            named(NamedKey::Enter, mods(true, false, false), D),
            bytes("\x1b[13;2u")
        );
    }

    #[test]
    fn escape_is_always_disambiguated() {
        assert_eq!(
            named(NamedKey::Escape, Mods::default(), D),
            bytes("\x1b[27u")
        );
        assert_eq!(
            named(NamedKey::Escape, mods(false, true, false), D),
            bytes("\x1b[27;3u")
        );
    }

    #[test]
    fn ctrl_and_alt_text_keys_use_csi_u() {
        assert_eq!(
            enc(ch("a"), Some("\x01"), mods(false, false, true), D),
            bytes("\x1b[97;5u")
        );
        assert_eq!(
            enc(ch("b"), Some("b"), mods(false, true, false), D),
            bytes("\x1b[98;3u")
        );
        // Ctrl+Shift+A: the code is the unshifted key.
        assert_eq!(
            enc(ch("A"), None, mods(true, false, true), D),
            bytes("\x1b[97;6u")
        );
        assert_eq!(
            enc(
                Key::Named(NamedKey::Space),
                Some(" "),
                mods(false, false, true),
                D
            ),
            bytes("\x1b[32;5u")
        );
    }

    #[test]
    fn plain_text_stays_legacy_without_flag_8() {
        assert_eq!(enc(ch("a"), Some("a"), Mods::default(), D), None);
        assert_eq!(enc(ch("A"), Some("A"), mods(true, false, false), D), None);
        assert_eq!(named(NamedKey::Enter, Mods::default(), D), None);
        assert_eq!(named(NamedKey::Tab, Mods::default(), D), None);
        assert_eq!(named(NamedKey::Backspace, Mods::default(), D), None);
        assert_eq!(named(NamedKey::ArrowUp, Mods::default(), D), None);
        assert_eq!(named(NamedKey::Shift, mods(true, false, false), D), None);
    }

    #[test]
    fn altgr_text_stays_text() {
        let altgr = Mods {
            lctrl: true,
            ralt: true,
            ..Mods::default()
        };
        assert_eq!(enc(ch("2"), Some("@"), altgr, D), None);
        // With flag 8 the composed character is the key, without Ctrl+Alt.
        assert_eq!(enc(ch("2"), Some("@"), altgr, ALL), bytes("\x1b[64u"));
    }

    #[test]
    fn macos_option_composes() {
        let input = KeyInput {
            key: &ch("2"),
            text: Some("@"),
            physical: None,
            key_without_mods: None,
            location: KeyLocation::Standard,
            mods: mods(false, true, false),
            state: KeyState::Press,
        };
        assert_eq!(encode_with(&input, D, false), None);
        assert_eq!(encode_with(&input, D, true), bytes("\x1b[50;3u"));
    }

    #[test]
    fn functional_keys_with_modifiers() {
        let ctrl = mods(false, false, true);
        assert_eq!(named(NamedKey::ArrowUp, ctrl, D), bytes("\x1b[1;5A"));
        assert_eq!(named(NamedKey::F3, ctrl, D), bytes("\x1b[13;5~"));
        assert_eq!(named(NamedKey::PageUp, ctrl, D), bytes("\x1b[5;5~"));
        assert_eq!(named(NamedKey::F1, ctrl, D), bytes("\x1b[1;5P"));
        assert_eq!(named(NamedKey::Backspace, ctrl, D), bytes("\x1b[127;5u"));
        assert_eq!(
            named(NamedKey::Tab, mods(true, false, false), D),
            bytes("\x1b[9;2u")
        );
    }

    #[test]
    fn all_keys_as_escapes() {
        assert_eq!(
            enc(ch("a"), Some("a"), Mods::default(), ALL),
            bytes("\x1b[97u")
        );
        assert_eq!(
            enc(ch("A"), Some("A"), mods(true, false, false), ALL),
            bytes("\x1b[97;2u")
        );
        assert_eq!(
            named(NamedKey::Enter, Mods::default(), ALL),
            bytes("\x1b[13u")
        );
        assert_eq!(named(NamedKey::Tab, Mods::default(), ALL), bytes("\x1b[9u"));
        assert_eq!(
            named(NamedKey::Backspace, Mods::default(), ALL),
            bytes("\x1b[127u")
        );
        assert_eq!(
            named(NamedKey::ArrowUp, Mods::default(), ALL),
            bytes("\x1b[A")
        );
        assert_eq!(named(NamedKey::F1, Mods::default(), ALL), bytes("\x1b[P"));
        assert_eq!(named(NamedKey::F3, Mods::default(), ALL), bytes("\x1b[13~"));
        assert_eq!(
            named(NamedKey::Insert, Mods::default(), ALL),
            bytes("\x1b[2~")
        );
        assert_eq!(
            named(NamedKey::F13, Mods::default(), ALL),
            bytes("\x1b[57376u")
        );
    }

    #[test]
    fn modifier_keys_only_with_flag_8() {
        // The pressed modifier sets its own bit even if winit has not
        // reported it yet.
        assert_eq!(
            named(NamedKey::Shift, Mods::default(), ALL),
            bytes("\x1b[57441;2u")
        );
        let input = KeyInput {
            key: &Key::Named(NamedKey::Control),
            text: None,
            physical: None,
            key_without_mods: None,
            location: KeyLocation::Right,
            mods: Mods::default(),
            state: KeyState::Press,
        };
        assert_eq!(encode_with(&input, ALL, true), bytes("\x1b[57448;5u"));
    }

    #[test]
    fn keypad_keys_with_flag_8() {
        let input = |key: Key, code: KeyCode| (key, code);
        for ((key, code), want) in [
            (input(ch("5"), KeyCode::Numpad5), "\x1b[57404u"),
            (input(ch("+"), KeyCode::NumpadAdd), "\x1b[57413u"),
            (
                input(Key::Named(NamedKey::Enter), KeyCode::NumpadEnter),
                "\x1b[57414u",
            ),
        ] {
            let ki = KeyInput {
                key: &key,
                text: None,
                physical: Some(code),
                key_without_mods: None,
                location: KeyLocation::Numpad,
                mods: Mods::default(),
                state: KeyState::Press,
            };
            assert_eq!(encode_with(&ki, ALL, true), bytes(want), "{code:?}");
            // Flag 1 alone: keypad text stays text.
            assert_eq!(encode_with(&ki, D, true), None, "{code:?}");
        }
    }

    const D_EVENTS: KittyFlags = KittyFlags(1 | 2);

    fn with_state(key: &Key, m: Mods, state: KeyState, flags: KittyFlags) -> Option<Vec<u8>> {
        let input = KeyInput {
            key,
            text: None,
            physical: None,
            key_without_mods: None,
            location: KeyLocation::Standard,
            mods: m,
            state,
        };
        encode_with(&input, flags, true)
    }

    #[test]
    fn event_types_repeat_and_release() {
        let a = ch("a");
        let ctrl = mods(false, false, true);
        assert_eq!(
            with_state(&a, ctrl, KeyState::Repeat, D_EVENTS),
            bytes("\x1b[97;5:2u")
        );
        assert_eq!(
            with_state(&a, ctrl, KeyState::Release, D_EVENTS),
            bytes("\x1b[97;5:3u")
        );
        // A plain text key's release is reported even though its press was
        // text.
        assert_eq!(
            with_state(&a, Mods::default(), KeyState::Release, D_EVENTS),
            bytes("\x1b[97;1:3u")
        );
        let up = Key::Named(NamedKey::ArrowUp);
        assert_eq!(
            with_state(&up, Mods::default(), KeyState::Release, D_EVENTS),
            bytes("\x1b[1;1:3A")
        );
        assert_eq!(
            with_state(&up, ctrl, KeyState::Repeat, D_EVENTS),
            bytes("\x1b[1;5:2A")
        );
        let esc = Key::Named(NamedKey::Escape);
        assert_eq!(
            with_state(&esc, Mods::default(), KeyState::Release, D_EVENTS),
            bytes("\x1b[27;1:3u")
        );
    }

    #[test]
    fn without_event_types_releases_are_dropped_and_repeats_are_presses() {
        let a = ch("a");
        let ctrl = mods(false, false, true);
        assert_eq!(with_state(&a, ctrl, KeyState::Release, D), None);
        assert_eq!(
            with_state(&a, ctrl, KeyState::Repeat, D),
            bytes("\x1b[97;5u")
        );
    }

    #[test]
    fn enter_tab_backspace_releases_need_flag_8() {
        let enter = Key::Named(NamedKey::Enter);
        let shift = mods(true, false, false);
        assert_eq!(with_state(&enter, shift, KeyState::Release, D_EVENTS), None);
        assert_eq!(
            with_state(
                &enter,
                Mods::default(),
                KeyState::Release,
                KittyFlags(1 | 2 | 8)
            ),
            bytes("\x1b[13;1:3u")
        );
    }

    #[test]
    fn modifier_release_clears_its_own_bit() {
        let shift = Key::Named(NamedKey::Shift);
        assert_eq!(
            with_state(
                &shift,
                mods(true, false, false),
                KeyState::Release,
                KittyFlags(1 | 2 | 8)
            ),
            bytes("\x1b[57441;1:3u")
        );
    }

    fn alt_input<'a>(
        key: &'a Key,
        unmodified: &'a Key,
        text: Option<&'a str>,
        physical: KeyCode,
        m: Mods,
    ) -> KeyInput<'a> {
        KeyInput {
            key,
            text,
            physical: Some(physical),
            key_without_mods: Some(unmodified),
            location: KeyLocation::Standard,
            mods: m,
            state: KeyState::Press,
        }
    }

    #[test]
    fn alternate_keys_shifted() {
        let flags = KittyFlags(1 | 4 | 8);
        // Shift+a → code 97, shifted 65.
        let (key, raw) = (ch("A"), ch("a"));
        let input = alt_input(
            &key,
            &raw,
            Some("A"),
            KeyCode::KeyA,
            mods(true, false, false),
        );
        assert_eq!(encode_with(&input, flags, true), bytes("\x1b[97:65;2u"));
        // Ctrl+Shift+2 on a US layout: code '2', shifted '@'.
        let (key, raw) = (ch("@"), ch("2"));
        let input = alt_input(&key, &raw, None, KeyCode::Digit2, mods(true, false, true));
        assert_eq!(
            encode_with(&input, KittyFlags(1 | 4), true),
            bytes("\x1b[50:64;6u")
        );
    }

    #[test]
    fn alternate_keys_base_layout() {
        // Russian layout: 'ф' sits on the US 'a' key.
        let (key, raw) = (ch("ф"), ch("ф"));
        let input = alt_input(
            &key,
            &raw,
            Some("ф"),
            KeyCode::KeyA,
            mods(false, false, true),
        );
        assert_eq!(
            encode_with(&input, KittyFlags(1 | 4), true),
            bytes("\x1b[1092::97;5u")
        );
        // Same key as the US layout: no base layout field.
        let (key, raw) = (ch("a"), ch("a"));
        let input = alt_input(&key, &raw, None, KeyCode::KeyA, mods(false, false, true));
        assert_eq!(
            encode_with(&input, KittyFlags(1 | 4), true),
            bytes("\x1b[97;5u")
        );
    }

    #[test]
    fn alternate_keys_need_flag_4() {
        let (key, raw) = (ch("A"), ch("a"));
        let input = alt_input(
            &key,
            &raw,
            Some("A"),
            KeyCode::KeyA,
            mods(true, false, false),
        );
        assert_eq!(encode_with(&input, ALL, true), bytes("\x1b[97;2u"));
    }

    #[test]
    fn associated_text() {
        let flags = KittyFlags(1 | 8 | 16);
        assert_eq!(
            enc(ch("a"), Some("a"), Mods::default(), flags),
            bytes("\x1b[97;1;97u")
        );
        assert_eq!(
            enc(ch("A"), Some("A"), mods(true, false, false), flags),
            bytes("\x1b[97;2;65u")
        );
        // Ctrl produces no text.
        assert_eq!(
            enc(ch("a"), Some("\x01"), mods(false, false, true), flags),
            bytes("\x1b[97;5u")
        );
        // Releases carry no text.
        let input = KeyInput {
            key: &ch("a"),
            text: Some("a"),
            physical: None,
            key_without_mods: None,
            location: KeyLocation::Standard,
            mods: Mods::default(),
            state: KeyState::Release,
        };
        assert_eq!(
            encode_with(&input, KittyFlags(1 | 2 | 8 | 16), true),
            bytes("\x1b[97;1:3u")
        );
        // AltGr text is carried as the composed character.
        let altgr = Mods {
            lctrl: true,
            ralt: true,
            ..Mods::default()
        };
        assert_eq!(
            enc(ch("2"), Some("@"), altgr, flags),
            bytes("\x1b[64;1;64u")
        );
    }

    #[test]
    fn crossterm_flags_ctrl_c() {
        // crossterm (Codex CLI) pushes 1|2|4|8.
        let flags = KittyFlags(1 | 2 | 4 | 8);
        let (key, raw) = (ch("c"), ch("c"));
        let input = alt_input(
            &key,
            &raw,
            Some("\x03"),
            KeyCode::KeyC,
            mods(false, false, true),
        );
        assert_eq!(encode_with(&input, flags, true), bytes("\x1b[99;5u"));
    }
}
