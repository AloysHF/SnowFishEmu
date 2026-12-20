//! Standalone keyboard-to-guest-key mapping.
//!
//! The layout matches the libretro core's `RETRO_DEVICE_KEYBOARD` table
//! one-to-one: arrows move, X/Z are the soft keys, S is `*`, A is `#`, Q is
//! Menu, and the number row drives the digits. On this phone OK shares its
//! guest slot with digit 6, so the `6` key is the single keyboard entry for
//! both. Every guest slot has exactly one physical key; Enter, W and RShift
//! are unused.

use std::str::FromStr;

use minifb::Key;

use crate::keys;

const DEFAULT_KEY_MAP: &[(u8, &[Key])] = &[
    (keys::UP, &[Key::Up]),
    (keys::DOWN, &[Key::Down]),
    (keys::LEFT, &[Key::Left]),
    (keys::RIGHT, &[Key::Right]),
    (keys::SOFT_L, &[Key::X]),
    (keys::SOFT_R, &[Key::Z]),
    (keys::STAR, &[Key::S]),
    (keys::HASH, &[Key::A]),
    (keys::MENU, &[Key::Q]),
    // OK shares its guest slot with digit 6; the `6` key is the only entry.
    (keys::OK, &[Key::Key6]),
    (0, &[Key::Key1]),
    (1, &[Key::Key2]),
    (2, &[Key::Key3]),
    (3, &[Key::Key4]),
    (4, &[Key::Key5]),
    (6, &[Key::Key7]),
    (7, &[Key::Key8]),
    (8, &[Key::Key9]),
    (9, &[Key::Key0]),
];

/// One `--remap GUEST_KEY:KEY` entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RemapSpec {
    guest_key: u8,
    key: Key,
}

impl std::fmt::Display for RemapSpec {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "{}:{}",
            guest_key_name(self.guest_key),
            key_name(self.key)
        )
    }
}

impl FromStr for RemapSpec {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let (guest_key, key) = value
            .split_once(':')
            .ok_or_else(|| "expected GUEST_KEY:KEY, for example enter:space".to_string())?;
        let guest_key = parse_guest_key(guest_key.trim())?;
        let key = parse_key(key.trim())?;
        Ok(Self { guest_key, key })
    }
}

/// Maps host keyboard state onto guest key slots using the default table
/// plus any user-supplied remappings.
pub(crate) struct KeyboardMapper {
    mappings: Vec<(u8, Vec<Key>)>,
}

impl KeyboardMapper {
    pub(crate) fn new(remappings: &[RemapSpec]) -> Self {
        let mut mappings: Vec<(u8, Vec<Key>)> = DEFAULT_KEY_MAP
            .iter()
            .map(|&(guest_key, keys)| (guest_key, keys.to_vec()))
            .collect();
        for remapping in remappings {
            if let Some((_, keys)) = mappings
                .iter_mut()
                .find(|(guest_key, _)| *guest_key == remapping.guest_key)
            {
                keys.clear();
                keys.push(remapping.key);
            }
        }
        Self { mappings }
    }

    /// Guest key slots currently held on the host keyboard.
    pub(crate) fn pressed_slots(&self, is_key_down: impl Fn(Key) -> bool) -> [bool; 32] {
        let mut pressed = [false; 32];
        for &(slot, ref host_keys) in &self.mappings {
            if host_keys.iter().any(|&key| is_key_down(key)) {
                pressed[usize::from(slot)] = true;
            }
        }
        pressed
    }
}

fn parse_guest_key(name: &str) -> Result<u8, String> {
    match name.to_ascii_lowercase().as_str() {
        "0" => Ok(9),
        "1" => Ok(0),
        "2" => Ok(1),
        "3" => Ok(2),
        "4" => Ok(3),
        "5" => Ok(4),
        "6" => Ok(keys::OK),
        "7" => Ok(6),
        "8" => Ok(7),
        "9" => Ok(8),
        "q" => Ok(keys::SOFT_L),
        "e" => Ok(keys::SOFT_R),
        "enter" => Ok(keys::OK),
        "left" => Ok(keys::LEFT),
        "right" => Ok(keys::RIGHT),
        "up" => Ok(keys::UP),
        "down" => Ok(keys::DOWN),
        "n" => Ok(keys::STAR),
        "m" => Ok(keys::HASH),
        "menu" => Ok(keys::MENU),
        _ => Err(format!(
            "unknown guest key '{name}'; expected 0-9, q, e, enter, left, right, up, down, n, m, or menu"
        )),
    }
}

fn guest_key_name(guest_key: u8) -> &'static str {
    match guest_key {
        0 => "1",
        1 => "2",
        2 => "3",
        3 => "4",
        4 => "5",
        keys::OK => "enter",
        6 => "7",
        7 => "8",
        8 => "9",
        9 => "0",
        keys::SOFT_L => "q",
        keys::SOFT_R => "e",
        keys::LEFT => "left",
        keys::RIGHT => "right",
        keys::UP => "up",
        keys::DOWN => "down",
        keys::STAR => "n",
        keys::HASH => "m",
        keys::MENU => "menu",
        _ => "?",
    }
}

fn key_name(key: Key) -> &'static str {
    match key {
        Key::Key0 => "0",
        Key::Key1 => "1",
        Key::Key2 => "2",
        Key::Key3 => "3",
        Key::Key4 => "4",
        Key::Key5 => "5",
        Key::Key6 => "6",
        Key::Key7 => "7",
        Key::Key8 => "8",
        Key::Key9 => "9",
        Key::A => "a",
        Key::B => "b",
        Key::C => "c",
        Key::D => "d",
        Key::E => "e",
        Key::F => "f",
        Key::G => "g",
        Key::H => "h",
        Key::I => "i",
        Key::J => "j",
        Key::K => "k",
        Key::L => "l",
        Key::M => "m",
        Key::N => "n",
        Key::O => "o",
        Key::P => "p",
        Key::Q => "q",
        Key::R => "r",
        Key::S => "s",
        Key::T => "t",
        Key::U => "u",
        Key::V => "v",
        Key::W => "w",
        Key::X => "x",
        Key::Y => "y",
        Key::Z => "z",
        Key::F1 => "f1",
        Key::F2 => "f2",
        Key::F3 => "f3",
        Key::F4 => "f4",
        Key::F5 => "f5",
        Key::F6 => "f6",
        Key::F7 => "f7",
        Key::F8 => "f8",
        Key::F9 => "f9",
        Key::F10 => "f10",
        Key::F11 => "f11",
        Key::F12 => "f12",
        Key::Up => "up",
        Key::Down => "down",
        Key::Left => "left",
        Key::Right => "right",
        Key::Space => "space",
        Key::Enter => "enter",
        Key::Backspace => "backspace",
        Key::Tab => "tab",
        Key::Delete => "delete",
        Key::Home => "home",
        Key::End => "end",
        Key::PageUp => "pageup",
        Key::PageDown => "pagedown",
        Key::LeftShift => "leftshift",
        Key::RightShift => "rightshift",
        Key::LeftCtrl => "leftctrl",
        Key::RightCtrl => "rightctrl",
        Key::LeftAlt => "leftalt",
        Key::RightAlt => "rightalt",
        _ => "?",
    }
}

fn parse_key(name: &str) -> Result<Key, String> {
    let normalized = name.to_ascii_lowercase();
    let key = match normalized.as_str() {
        "a" => Key::A,
        "b" => Key::B,
        "c" => Key::C,
        "d" => Key::D,
        "e" => Key::E,
        "f" => Key::F,
        "g" => Key::G,
        "h" => Key::H,
        "i" => Key::I,
        "j" => Key::J,
        "k" => Key::K,
        "l" => Key::L,
        "m" => Key::M,
        "n" => Key::N,
        "o" => Key::O,
        "p" => Key::P,
        "q" => Key::Q,
        "r" => Key::R,
        "s" => Key::S,
        "t" => Key::T,
        "u" => Key::U,
        "v" => Key::V,
        "w" => Key::W,
        "x" => Key::X,
        "y" => Key::Y,
        "z" => Key::Z,
        "0" => Key::Key0,
        "1" => Key::Key1,
        "2" => Key::Key2,
        "3" => Key::Key3,
        "4" => Key::Key4,
        "5" => Key::Key5,
        "6" => Key::Key6,
        "7" => Key::Key7,
        "8" => Key::Key8,
        "9" => Key::Key9,
        "f1" => Key::F1,
        "f2" => Key::F2,
        "f3" => Key::F3,
        "f4" => Key::F4,
        "f5" => Key::F5,
        "f6" => Key::F6,
        "f7" => Key::F7,
        "f8" => Key::F8,
        "f9" => Key::F9,
        "f10" => Key::F10,
        "f11" => Key::F11,
        "f12" => Key::F12,
        "up" => Key::Up,
        "down" => Key::Down,
        "left" => Key::Left,
        "right" => Key::Right,
        "space" => Key::Space,
        "enter" | "return" => Key::Enter,
        "backspace" => Key::Backspace,
        "tab" => Key::Tab,
        "delete" => Key::Delete,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" => Key::PageUp,
        "pagedown" => Key::PageDown,
        "leftshift" => Key::LeftShift,
        "rightshift" => Key::RightShift,
        "leftctrl" => Key::LeftCtrl,
        "rightctrl" => Key::RightCtrl,
        "leftalt" => Key::LeftAlt,
        "rightalt" => Key::RightAlt,
        "escape" | "esc" => {
            return Err("escape is reserved for exiting the standalone emulator".to_string());
        }
        _ => return Err(format!("unknown key '{name}'")),
    };
    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL_GUEST_KEYS: [u8; 19] = [
        0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 14, 15, 16, 18, 20, 25,
    ];

    fn remap(value: &str) -> RemapSpec {
        value.parse().unwrap()
    }

    fn pressed_slots(mapper: &KeyboardMapper, is_key_down: impl Fn(Key) -> bool) -> Vec<u8> {
        mapper
            .pressed_slots(is_key_down)
            .iter()
            .enumerate()
            .filter_map(|(slot, &pressed)| pressed.then_some(slot as u8))
            .collect()
    }

    #[test]
    fn default_mapping_has_one_key_per_guest_key() {
        assert_eq!(DEFAULT_KEY_MAP.len(), ALL_GUEST_KEYS.len());
        let mut seen = [0usize; 32];
        let mut host_keys = Vec::new();
        for &(guest_key, keys) in DEFAULT_KEY_MAP {
            assert_eq!(
                keys.len(),
                1,
                "guest key {guest_key} must have one host key"
            );
            seen[usize::from(guest_key)] += 1;
            host_keys.push(keys[0]);
        }
        for slot in ALL_GUEST_KEYS {
            assert_eq!(
                seen[usize::from(slot)],
                1,
                "guest slot {slot} must be covered once"
            );
        }
        for (index, key) in host_keys.iter().enumerate() {
            for other in &host_keys[index + 1..] {
                assert_ne!(key, other, "host key {key:?} maps to more than one slot");
            }
        }
        let mapper = KeyboardMapper::new(&[]);
        assert_eq!(pressed_slots(&mapper, |_| true), ALL_GUEST_KEYS);
    }

    #[test]
    fn default_mapping_follows_the_shared_layout() {
        let mapper = KeyboardMapper::new(&[]);
        for (key, guest_key) in [
            (Key::Up, keys::UP),
            (Key::Down, keys::DOWN),
            (Key::Left, keys::LEFT),
            (Key::Right, keys::RIGHT),
            (Key::X, keys::SOFT_L),
            (Key::Z, keys::SOFT_R),
            (Key::S, keys::STAR),
            (Key::A, keys::HASH),
            (Key::Q, keys::MENU),
            (Key::Key1, 0),
            (Key::Key2, 1),
            (Key::Key3, 2),
            (Key::Key4, 3),
            (Key::Key5, 4),
            (Key::Key6, keys::OK),
            (Key::Key7, 6),
            (Key::Key8, 7),
            (Key::Key9, 8),
            (Key::Key0, 9),
        ] {
            assert_eq!(
                pressed_slots(&mapper, |down| down == key),
                [guest_key],
                "{key:?}"
            );
        }
    }

    #[test]
    fn unused_keys_and_enter_do_not_press_any_guest_key() {
        let mapper = KeyboardMapper::new(&[]);
        for key in [Key::Enter, Key::W, Key::RightShift, Key::M, Key::H] {
            assert!(
                pressed_slots(&mapper, |down| down == key).is_empty(),
                "{key:?} must not be mapped"
            );
        }
    }

    #[test]
    fn ok_and_digit_six_have_only_one_keyboard_entry() {
        let mapper = KeyboardMapper::new(&[]);
        assert_eq!(pressed_slots(&mapper, |key| key == Key::Key6), [keys::OK]);
        assert!(pressed_slots(&mapper, |key| key == Key::Enter).is_empty());
        assert_eq!(
            DEFAULT_KEY_MAP
                .iter()
                .filter(|&&(guest_key, _)| guest_key == keys::OK)
                .count(),
            1
        );
    }

    #[test]
    fn remapping_replaces_the_default_keys() {
        let mapper = KeyboardMapper::new(&[remap("6:space")]);
        assert_eq!(pressed_slots(&mapper, |key| key == Key::Space), [keys::OK]);
        assert!(pressed_slots(&mapper, |key| key == Key::Enter).is_empty());
        assert!(pressed_slots(&mapper, |key| key == Key::Key6).is_empty());
    }

    #[test]
    fn last_duplicate_remapping_wins() {
        let mapper = KeyboardMapper::new(&[remap("6:space"), remap("6:backspace")]);
        assert!(pressed_slots(&mapper, |key| key == Key::Space).is_empty());
        assert_eq!(
            pressed_slots(&mapper, |key| key == Key::Backspace),
            [keys::OK]
        );
    }

    #[test]
    fn parser_accepts_all_guest_key_names() {
        for name in [
            "0", "1", "9", "q", "e", "enter", "left", "right", "up", "down", "n", "m", "menu",
        ] {
            assert!(format!("{name}:space").parse::<RemapSpec>().is_ok());
        }
    }

    #[test]
    fn parser_rejects_invalid_specs_and_reserved_escape() {
        assert!("enter".parse::<RemapSpec>().is_err());
        assert!("a:space".parse::<RemapSpec>().is_err());
        assert!("enter:not-a-key".parse::<RemapSpec>().is_err());
        assert!("enter:escape".parse::<RemapSpec>().is_err());
        assert!("enter:esc".parse::<RemapSpec>().is_err());
    }
}
