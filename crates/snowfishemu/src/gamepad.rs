//! Physical gamepad-to-guest-key mapping via gilrs.
//!
//! The layout mirrors the libretro core's RetroPad mapping one-to-one: D-pad
//! and sticks move, South/East/Start confirm, North plus the left shoulder is
//! the left soft key, West plus the right shoulder is the right soft key, L2
//! sends `*`, R2 sends `#`, L3 opens Menu, and holding Select engages the
//! number layer.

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

    // Number layer: directions are 1-4 (up, down, left, right), face buttons
    // are 5-8 (East, South, North, West), Start is 9, and either shoulder is
    // 0. Select suppresses normal keys while held and sends nothing alone.
    if is_pressed(Button::Select) {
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
        push(is_pressed(Button::East), 5);
        push(is_pressed(Button::South), 6);
        push(is_pressed(Button::North), 7);
        push(is_pressed(Button::West), 8);
        push(is_pressed(Button::Start), 9);
        push(
            is_pressed(Button::LeftTrigger) || is_pressed(Button::RightTrigger),
            0,
        );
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
    // A/B/Start all confirm.
    if is_pressed(Button::South) || is_pressed(Button::East) || is_pressed(Button::Start) {
        keys.push(keys::OK);
    }
    // X plus the left shoulder duplicate the left soft key.
    if is_pressed(Button::North) || is_pressed(Button::LeftTrigger) {
        keys.push(keys::SOFT_L);
    }
    // Y plus the right shoulder duplicate the right soft key.
    if is_pressed(Button::West) || is_pressed(Button::RightTrigger) {
        keys.push(keys::SOFT_R);
    }
    // L2 sends `*`, R2 sends `#`; L3 (left stick click) opens Menu.
    if is_pressed(Button::LeftTrigger2) {
        keys.push(keys::STAR);
    }
    if is_pressed(Button::RightTrigger2) {
        keys.push(keys::HASH);
    }
    if is_pressed(Button::LeftThumb) {
        keys.push(keys::MENU);
    }
    keys
}

#[cfg(test)]
mod tests {
    use super::*;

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
            [keys::OK]
        );
        assert_eq!(map_guest_keys(|b| b == Button::East, zero_axis), [keys::OK]);
        assert_eq!(
            map_guest_keys(|b| b == Button::Start, zero_axis),
            [keys::OK]
        );
        assert_eq!(
            map_guest_keys(|b| b == Button::North, zero_axis),
            [keys::SOFT_L]
        );
        assert_eq!(
            map_guest_keys(|b| b == Button::West, zero_axis),
            [keys::SOFT_R]
        );
    }

    #[test]
    fn shoulders_duplicate_soft_keys() {
        assert_eq!(
            map_guest_keys(|b| b == Button::LeftTrigger, zero_axis),
            [keys::SOFT_L]
        );
        assert_eq!(
            map_guest_keys(|b| b == Button::RightTrigger, zero_axis),
            [keys::SOFT_R]
        );
    }

    #[test]
    fn triggers_map_to_star_hash_and_menu() {
        assert_eq!(
            map_guest_keys(|b| b == Button::LeftTrigger2, zero_axis),
            [keys::STAR]
        );
        assert_eq!(
            map_guest_keys(|b| b == Button::RightTrigger2, zero_axis),
            [keys::HASH]
        );
        assert_eq!(
            map_guest_keys(|b| b == Button::LeftThumb, zero_axis),
            [keys::MENU]
        );
    }

    #[test]
    fn number_layer_maps_digit_slots() {
        for (button, slot) in [
            (Button::DPadUp, 0),
            (Button::DPadDown, 1),
            (Button::DPadLeft, 2),
            (Button::DPadRight, 3),
            (Button::East, 4),
            (Button::South, 5),
            (Button::North, 6),
            (Button::West, 7),
            (Button::Start, 8),
            (Button::LeftTrigger, 9),
        ] {
            assert_eq!(
                map_guest_keys(|b| b == Button::Select || b == button, zero_axis),
                [slot],
                "{button:?} should map to slot {slot}"
            );
        }
        assert_eq!(
            map_guest_keys(
                |b| b == Button::Select || b == Button::RightTrigger,
                zero_axis
            ),
            [9]
        );
    }

    #[test]
    fn number_layer_suppresses_normal_keys_and_select_is_pure_modifier() {
        assert_eq!(
            map_guest_keys(|b| b == Button::Select || b == Button::North, zero_axis),
            [6]
        );
        assert!(map_guest_keys(|b| b == Button::Select, zero_axis).is_empty());
    }

    #[test]
    fn number_layer_directions_accept_the_sticks() {
        assert_eq!(
            map_guest_keys(
                |b| b == Button::Select,
                |axis| if axis == Axis::LeftStickY { 0.8 } else { 0.0 }
            ),
            [0]
        );
    }

    #[test]
    fn every_exposed_guest_key_is_reachable_from_the_pad() {
        let buttons = [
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
        let mut reached = [false; 32];
        for button in buttons {
            let keys = map_guest_keys(|b| b == button, zero_axis);
            for key in keys {
                reached[key as usize] = true;
            }
        }
        let exposed = [
            keys::UP,
            keys::DOWN,
            keys::LEFT,
            keys::RIGHT,
            keys::OK,
            keys::SOFT_L,
            keys::SOFT_R,
            keys::MENU,
            keys::HASH,
            keys::STAR,
        ];
        for index in exposed {
            assert!(reached[index as usize], "slot {index} not reachable");
        }
        // Digit slots 0-9 (except 5, already OK) are part of the number layer.
        for slot in 0..10u8 {
            let reached = buttons.iter().copied().any(|button| {
                map_guest_keys(|b| b == Button::Select || b == button, zero_axis).contains(&slot)
            });
            assert!(reached, "digit slot {slot} not reachable");
        }
    }
}
