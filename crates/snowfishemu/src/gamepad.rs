//! Physical gamepad-to-guest-key mapping via gilrs.
//!
//! The layout mirrors the libretro core's RetroPad mapping one-to-one:
//! D-pad and sticks move, South is the left soft key, East the right soft
//! key, North `*`, West `#`, and the left shoulder opens Menu. Holding the
//! left thumb stick (L3) engages the number layer: directions are 1-4, face
//! buttons are 5-8 (East is the shared OK/6 slot), Start is 9, and the left
//! shoulder is 0. L3 alone sends nothing; R, Select, L2, R2 and R3 are
//! unused.

use gilrs::{Axis, Button, EventType, Gilrs};

use crate::keys;

const STICK_DEADZONE: f32 = 0.5;

/// Polls the first connected physical gamepad and maps it onto guest keys.
pub(crate) struct GamepadMapper {
    gilrs: Option<Gilrs>,
}

impl GamepadMapper {
    pub(crate) fn new() -> Self {
        let gilrs = match Gilrs::new() {
            Ok(gilrs) => {
                log::info!("Gamepad support enabled");
                Some(gilrs)
            }
            Err(error) => {
                log::warn!("Gamepad support unavailable: {error}");
                None
            }
        };
        Self { gilrs }
    }

    /// Logical guest key indices currently held on the first connected pad.
    pub(crate) fn pressed_keys(&mut self) -> Vec<u8> {
        let Some(gilrs) = self.gilrs.as_mut() else {
            return Vec::new();
        };

        while let Some(event) = gilrs.next_event() {
            match event.event {
                EventType::Connected => {
                    log::info!("Gamepad connected: {}", gilrs.gamepad(event.id).name());
                }
                EventType::Disconnected => {
                    log::info!("Gamepad disconnected: {}", event.id);
                }
                _ => {}
            }
        }

        for (_id, gamepad) in gilrs.gamepads() {
            if !gamepad.is_connected() {
                continue;
            }
            return map_guest_keys(
                |button| gamepad.is_pressed(button),
                |axis| gamepad.value(axis),
            );
        }
        Vec::new()
    }
}

/// Maps a digit 0-9 onto its guest key index (slots 0-9 hold digits 1-9, 0).
const fn digit_index(digit: u8) -> u8 {
    if digit == 0 {
        9
    } else {
        digit - 1
    }
}

/// Maps pad buttons and axes onto guest key indices.
fn map_guest_keys(is_pressed: impl Fn(Button) -> bool, axis: impl Fn(Axis) -> f32) -> Vec<u8> {
    let stick_up =
        axis(Axis::LeftStickY) > STICK_DEADZONE || axis(Axis::RightStickY) > STICK_DEADZONE;
    let stick_down =
        axis(Axis::LeftStickY) < -STICK_DEADZONE || axis(Axis::RightStickY) < -STICK_DEADZONE;
    let stick_left =
        axis(Axis::LeftStickX) < -STICK_DEADZONE || axis(Axis::RightStickX) < -STICK_DEADZONE;
    let stick_right =
        axis(Axis::LeftStickX) > STICK_DEADZONE || axis(Axis::RightStickX) > STICK_DEADZONE;

    let up = is_pressed(Button::DPadUp) || stick_up;
    let down = is_pressed(Button::DPadDown) || stick_down;
    let left = is_pressed(Button::DPadLeft) || stick_left;
    let right = is_pressed(Button::DPadRight) || stick_right;

    // Number layer: holding L3 suppresses the base keys and turns the pad
    // into a numeric keypad. Directions are 1-4 (up, down, left, right), face
    // buttons are 5-8 (South=5, East=6/OK, North=7, West=8), Start is 9, and
    // the left shoulder is 0. L3 itself sends nothing.
    if is_pressed(Button::LeftThumb) {
        let mut digits = Vec::new();
        let mut push = |pressed: bool, digit: u8| {
            if pressed {
                digits.push(digit_index(digit));
            }
        };
        push(up, 1);
        push(down, 2);
        push(left, 3);
        push(right, 4);
        push(is_pressed(Button::South), 5);
        push(is_pressed(Button::East), 6);
        push(is_pressed(Button::North), 7);
        push(is_pressed(Button::West), 8);
        push(is_pressed(Button::Start), 9);
        push(is_pressed(Button::LeftTrigger), 0);
        digits.sort_unstable();
        digits.dedup();
        return digits;
    }

    let mut keys = Vec::new();
    if up {
        keys.push(keys::UP);
    }
    if down {
        keys.push(keys::DOWN);
    }
    if left {
        keys.push(keys::LEFT);
    }
    if right {
        keys.push(keys::RIGHT);
    }
    // RetroPad face layout: South (A) left soft, East (B) right soft,
    // North (X) `*`, West (Y) `#`, left shoulder (L) Menu.
    if is_pressed(Button::South) {
        keys.push(keys::SOFT_L);
    }
    if is_pressed(Button::East) {
        keys.push(keys::SOFT_R);
    }
    if is_pressed(Button::North) {
        keys.push(keys::STAR);
    }
    if is_pressed(Button::West) {
        keys.push(keys::HASH);
    }
    if is_pressed(Button::LeftTrigger) {
        keys.push(keys::MENU);
    }
    keys
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL_GUEST_KEYS: [u8; 19] = [
        0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 14, 15, 16, 18, 20, 25,
    ];
    const PAD_BUTTONS: [Button; 15] = [
        Button::DPadUp,
        Button::DPadDown,
        Button::DPadLeft,
        Button::DPadRight,
        Button::South,
        Button::East,
        Button::North,
        Button::West,
        Button::Start,
        Button::Select,
        Button::LeftTrigger,
        Button::RightTrigger,
        Button::LeftTrigger2,
        Button::RightTrigger2,
        Button::LeftThumb,
    ];
    const UNUSED_BUTTONS: [Button; 6] = [
        Button::Start,
        Button::Select,
        Button::RightTrigger,
        Button::LeftTrigger2,
        Button::RightTrigger2,
        Button::RightThumb,
    ];

    fn none_pressed(_button: Button) -> bool {
        false
    }

    fn zero_axis(_axis: Axis) -> f32 {
        0.0
    }

    #[test]
    fn idle_pad_reports_no_keys() {
        assert!(map_guest_keys(none_pressed, zero_axis).is_empty());
    }

    #[test]
    fn sticks_past_deadzone_map_to_directions() {
        let keys = map_guest_keys(none_pressed, |axis| match axis {
            Axis::LeftStickY => 0.8,
            Axis::LeftStickX => -0.9,
            _ => 0.0,
        });
        assert_eq!(keys, [keys::UP, keys::LEFT]);
    }

    #[test]
    fn sticks_inside_deadzone_are_ignored() {
        let keys = map_guest_keys(none_pressed, |axis| match axis {
            Axis::LeftStickY => 0.4,
            Axis::RightStickX => -0.49,
            _ => 0.0,
        });
        assert!(keys.is_empty());
    }

    #[test]
    fn face_buttons_follow_retropad_layout() {
        assert_eq!(
            map_guest_keys(|b| b == Button::South, zero_axis),
            [keys::SOFT_L]
        );
        assert_eq!(
            map_guest_keys(|b| b == Button::East, zero_axis),
            [keys::SOFT_R]
        );
        assert_eq!(
            map_guest_keys(|b| b == Button::North, zero_axis),
            [keys::STAR]
        );
        assert_eq!(
            map_guest_keys(|b| b == Button::West, zero_axis),
            [keys::HASH]
        );
    }

    #[test]
    fn left_shoulder_maps_to_menu() {
        assert_eq!(
            map_guest_keys(|b| b == Button::LeftTrigger, zero_axis),
            [keys::MENU]
        );
    }

    #[test]
    fn unused_buttons_and_l3_alone_report_nothing() {
        for button in UNUSED_BUTTONS {
            assert!(
                map_guest_keys(|b| b == button, zero_axis).is_empty(),
                "{button:?} must not be mapped"
            );
        }
        assert!(map_guest_keys(|b| b == Button::LeftThumb, zero_axis).is_empty());
    }

    #[test]
    fn number_layer_maps_digit_slots() {
        for (button, slot) in [
            (Button::DPadUp, 0),
            (Button::DPadDown, 1),
            (Button::DPadLeft, 2),
            (Button::DPadRight, 3),
            (Button::South, 4),
            (Button::East, 5),
            (Button::North, 6),
            (Button::West, 7),
            (Button::Start, 8),
            (Button::LeftTrigger, 9),
        ] {
            assert_eq!(
                map_guest_keys(|b| b == Button::LeftThumb || b == button, zero_axis),
                [slot],
                "{button:?} should map to slot {slot}"
            );
        }
    }

    #[test]
    fn number_layer_suppresses_base_keys() {
        // L3 + East is digit 6 (the shared OK/6 slot), not the right soft key.
        assert_eq!(
            map_guest_keys(|b| b == Button::LeftThumb || b == Button::East, zero_axis),
            [keys::OK]
        );
        // L3 + North is digit 7, not the `*` key.
        assert_eq!(
            map_guest_keys(|b| b == Button::LeftThumb || b == Button::North, zero_axis),
            [6]
        );
        assert_eq!(
            map_guest_keys(
                |b| b == Button::LeftThumb || b == Button::LeftTrigger,
                zero_axis
            ),
            [9]
        );
    }

    #[test]
    fn number_layer_ignores_unused_buttons() {
        for button in UNUSED_BUTTONS.into_iter().filter(|b| *b != Button::Start) {
            assert!(
                map_guest_keys(|b| b == Button::LeftThumb || b == button, zero_axis).is_empty(),
                "{button:?} must not be mapped in the number layer"
            );
        }
    }

    #[test]
    fn number_layer_directions_accept_the_sticks() {
        assert_eq!(
            map_guest_keys(
                |b| b == Button::LeftThumb,
                |axis| if axis == Axis::LeftStickY { 0.8 } else { 0.0 }
            ),
            [0]
        );
    }

    #[test]
    fn pad_has_exactly_one_entry_for_every_guest_key() {
        let mut counts = [0usize; 32];
        let base_buttons = PAD_BUTTONS
            .into_iter()
            .filter(|b| !matches!(b, Button::LeftThumb | Button::Start));
        for button in base_buttons {
            for slot in map_guest_keys(|b| b == button, zero_axis) {
                counts[slot as usize] += 1;
            }
        }
        for button in PAD_BUTTONS
            .into_iter()
            .filter(|b| !matches!(b, Button::LeftThumb))
        {
            for slot in map_guest_keys(|b| b == Button::LeftThumb || b == button, zero_axis) {
                counts[slot as usize] += 1;
            }
        }
        for slot in ALL_GUEST_KEYS {
            assert_eq!(counts[slot as usize], 1, "guest slot {slot}");
        }
        let reached = counts
            .iter()
            .enumerate()
            .filter_map(|(slot, &count)| (count > 0).then_some(slot as u8))
            .collect::<Vec<_>>();
        assert_eq!(reached, ALL_GUEST_KEYS);
    }
}
