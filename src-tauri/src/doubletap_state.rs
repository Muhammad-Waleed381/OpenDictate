use std::time::{Duration, Instant};

const MAX_TAP_HOLD: Duration = Duration::from_millis(300);
const MAX_TAP_GAP: Duration = Duration::from_millis(450);

pub(crate) struct TapState {
    pressed_at: Option<Instant>,
    poisoned: bool,
    last_tap_at: Option<Instant>,
}

impl TapState {
    pub(crate) const fn new() -> Self {
        Self {
            pressed_at: None,
            poisoned: false,
            last_tap_at: None,
        }
    }

    /// A key or mouse press breaks the sequence, including between taps.
    pub(crate) fn interrupt(&mut self) {
        self.poisoned = true;
        self.last_tap_at = None;
    }

    pub(crate) fn modifier_changed(&mut self, held: bool, other_held: bool, now: Instant) -> bool {
        if held {
            if self.pressed_at.is_none() {
                self.pressed_at = Some(now);
                self.poisoned = false;
            }
            if other_held {
                self.interrupt();
            }
            return false;
        }

        let Some(started) = self.pressed_at.take() else {
            if other_held {
                self.interrupt();
            }
            return false;
        };
        let was_tap = !self.poisoned && !other_held && now.duration_since(started) <= MAX_TAP_HOLD;
        self.poisoned = false;
        let previous_tap = self.last_tap_at.take();
        if !was_tap {
            return false;
        }
        if previous_tap.is_some_and(|previous| now.duration_since(previous) <= MAX_TAP_GAP) {
            return true;
        }
        self.last_tap_at = Some(now);
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_double_tap_fires() {
        let mut state = TapState::new();
        let start = Instant::now();
        let mut change =
            |ms, held| state.modifier_changed(held, false, start + Duration::from_millis(ms));
        assert!(!change(0, true));
        assert!(!change(50, false));
        assert!(!change(150, true));
        assert!(change(200, false));
    }

    #[test]
    fn modifier_joining_mid_press_breaks_the_tap_in_either_release_order() {
        for target_released_first in [false, true] {
            let mut state = TapState::new();
            let start = Instant::now();
            let mut change = |ms, held, other| {
                state.modifier_changed(held, other, start + Duration::from_millis(ms))
            };
            assert!(!change(0, true, false));
            assert!(!change(25, true, true));
            assert!(!change(50, !target_released_first, target_released_first));
            assert!(!change(75, false, false));
            assert!(!change(150, true, false));
            assert!(!change(200, false, false));
        }
    }

    #[test]
    fn key_and_mouse_presses_break_the_sequence() {
        for interrupt_while_held in [false, true] {
            let mut state = TapState::new();
            let start = Instant::now();
            assert!(!state.modifier_changed(true, false, start));
            if interrupt_while_held {
                state.interrupt();
            }
            assert!(!state.modifier_changed(false, false, start + Duration::from_millis(50)));
            if !interrupt_while_held {
                state.interrupt();
            }
            assert!(!state.modifier_changed(true, false, start + Duration::from_millis(150)));
            assert!(!state.modifier_changed(false, false, start + Duration::from_millis(200)));
        }
    }
}
