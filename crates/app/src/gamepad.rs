//! Pure keyboard and Linux gamepad navigation model for `flat3d-app`.
//!
//! Provides focus-ring index arithmetic ([`FocusState`]) and a zero-I/O parser
//! ([`map_linux_js_event`]) translating Linux joystick API (`js_event`) records into
//! high-level [`NavAction`] values.

/// High-level navigation action produced by keyboard shortcuts or gamepad inputs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavAction {
    /// Move focus upward or increment a vertical control.
    Up,
    /// Move focus downward or decrement a vertical control.
    Down,
    /// Move focus left or decrement a horizontal control.
    Left,
    /// Move focus right or increment a horizontal control.
    Right,
    /// Activate or toggle the focused item (gamepad A / Enter).
    Confirm,
    /// Dismiss or return from the current view (gamepad B / Escape).
    Back,
    /// Switch to the previous top-level tab (gamepad LB).
    PrevTab,
    /// Switch to the next top-level tab (gamepad RB).
    NextTab,
    /// Toggle side-by-side stereo preview or mode (gamepad Select / View).
    ToggleSbs,
}

/// Linear focus cursor for navigable lists and grids.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct FocusState {
    /// Zero-based index of the currently focused item.
    pub item_index: usize,
}

impl FocusState {
    /// Moves focus backward by one slot, wrapping from `0` to `len - 1`.
    ///
    /// Resets `item_index` to `0` when `len == 0`.
    pub fn move_prev(&mut self, len: usize) {
        if len == 0 {
            self.item_index = 0;
            return;
        }
        if self.item_index == 0 || self.item_index >= len {
            self.item_index = len - 1;
        } else {
            self.item_index -= 1;
        }
    }

    /// Moves focus forward by one slot, wrapping from `len - 1` back to `0`.
    ///
    /// Resets `item_index` to `0` when `len == 0`.
    pub fn move_next(&mut self, len: usize) {
        if len == 0 {
            self.item_index = 0;
            return;
        }
        if self.item_index + 1 >= len {
            self.item_index = 0;
        } else {
            self.item_index += 1;
        }
    }

    /// Clamps `item_index` so it remains in bounds for a collection of length `len`.
    ///
    /// Resets `item_index` to `0` when `len == 0`.
    pub fn clamp(&mut self, len: usize) {
        if len == 0 {
            self.item_index = 0;
        } else if self.item_index >= len {
            self.item_index = len - 1;
        }
    }

    /// Resets focus back to the first item (`0`).
    pub fn reset(&mut self) {
        self.item_index = 0;
    }
}

/// Linux `js_event` type for button presses/releases.
const JS_EVENT_BUTTON: u8 = 1;
/// Linux `js_event` type for analog stick / D-pad axis updates.
const JS_EVENT_AXIS: u8 = 2;
/// Axis magnitude threshold required to emit a directional [`NavAction`].
const AXIS_DEADZONE: i16 = 16_000;

/// Translates a raw Linux joystick API `js_event` tuple `(event_type, number, value)` into an
/// optional [`NavAction`].
///
/// - Button events (`event_type == 1`, `value == 1`):
///   - `0` (A) -> [`NavAction::Confirm`]
///   - `1` (B) -> [`NavAction::Back`]
///   - `4` (LB) -> [`NavAction::PrevTab`]
///   - `5` (RB) -> [`NavAction::NextTab`]
///   - `6` (Select/View) -> [`NavAction::ToggleSbs`]
/// - Axis events (`event_type == 2`, `|value| >= 16000`):
///   - `0` or `6` (left stick X / D-pad X) -> [`NavAction::Left`] / [`NavAction::Right`]
///   - `1` or `7` (left stick Y / D-pad Y) -> [`NavAction::Up`] / [`NavAction::Down`]
///
/// Button releases (`value == 0`), synthetic init events (`event_type & 0x80 != 0`), unmapped
/// controls, and axis values within the deadzone return `None`.
pub fn map_linux_js_event(event_type: u8, number: u8, value: i16) -> Option<NavAction> {
    match event_type {
        JS_EVENT_BUTTON if value == 1 => match number {
            0 => Some(NavAction::Confirm),
            1 => Some(NavAction::Back),
            4 => Some(NavAction::PrevTab),
            5 => Some(NavAction::NextTab),
            6 => Some(NavAction::ToggleSbs),
            _ => None,
        },
        JS_EVENT_AXIS => match number {
            0 | 6 if value <= -AXIS_DEADZONE => Some(NavAction::Left),
            0 | 6 if value >= AXIS_DEADZONE => Some(NavAction::Right),
            1 | 7 if value <= -AXIS_DEADZONE => Some(NavAction::Up),
            1 | 7 if value >= AXIS_DEADZONE => Some(NavAction::Down),
            _ => None,
        },
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focus_state_wraps_forward_and_backward() {
        let mut focus = FocusState::default();
        assert_eq!(focus.item_index, 0);

        focus.move_prev(3);
        assert_eq!(focus.item_index, 2);

        focus.move_prev(3);
        assert_eq!(focus.item_index, 1);

        focus.move_next(3);
        assert_eq!(focus.item_index, 2);

        focus.move_next(3);
        assert_eq!(focus.item_index, 0);
    }

    #[test]
    fn focus_state_clamps_and_handles_empty_lists() {
        let mut focus = FocusState { item_index: 5 };
        focus.clamp(3);
        assert_eq!(focus.item_index, 2);

        focus.clamp(0);
        assert_eq!(focus.item_index, 0);

        focus.item_index = 4;
        focus.move_next(0);
        assert_eq!(focus.item_index, 0);

        focus.item_index = 4;
        focus.move_prev(0);
        assert_eq!(focus.item_index, 0);

        focus.item_index = 2;
        focus.reset();
        assert_eq!(focus.item_index, 0);
    }

    #[test]
    fn map_linux_js_event_maps_all_buttons_and_ignores_releases() {
        assert_eq!(map_linux_js_event(1, 0, 1), Some(NavAction::Confirm));
        assert_eq!(map_linux_js_event(1, 1, 1), Some(NavAction::Back));
        assert_eq!(map_linux_js_event(1, 4, 1), Some(NavAction::PrevTab));
        assert_eq!(map_linux_js_event(1, 5, 1), Some(NavAction::NextTab));
        assert_eq!(map_linux_js_event(1, 6, 1), Some(NavAction::ToggleSbs));

        // Button releases and unmapped buttons produce None.
        assert_eq!(map_linux_js_event(1, 0, 0), None);
        assert_eq!(map_linux_js_event(1, 2, 1), None);
        // Synthetic JS_EVENT_INIT flag (0x80) is ignored.
        assert_eq!(map_linux_js_event(0x81, 0, 1), None);
    }

    #[test]
    fn map_linux_js_event_maps_stick_and_dpad_axes_with_deadzone() {
        for axis_x in [0u8, 6u8] {
            assert_eq!(
                map_linux_js_event(2, axis_x, -16_000),
                Some(NavAction::Left)
            );
            assert_eq!(
                map_linux_js_event(2, axis_x, 16_000),
                Some(NavAction::Right)
            );
            assert_eq!(map_linux_js_event(2, axis_x, -15_999), None);
            assert_eq!(map_linux_js_event(2, axis_x, 15_999), None);
            assert_eq!(map_linux_js_event(2, axis_x, 0), None);
        }

        for axis_y in [1u8, 7u8] {
            assert_eq!(map_linux_js_event(2, axis_y, -32_767), Some(NavAction::Up));
            assert_eq!(map_linux_js_event(2, axis_y, 32_767), Some(NavAction::Down));
            assert_eq!(map_linux_js_event(2, axis_y, -15_999), None);
            assert_eq!(map_linux_js_event(2, axis_y, 15_999), None);
        }

        assert_eq!(map_linux_js_event(2, 2, 32_767), None);
        assert_eq!(map_linux_js_event(0x82, 0, 32_767), None);
    }
}
