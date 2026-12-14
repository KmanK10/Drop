//! When the UI thread should ask to be woken.
//!
//! Tray clicks and worker results call `request_repaint` themselves. The only
//! timer is a PIN that has been typed and is waiting out its debounce. A
//! window with nothing pending, including one hidden to the notification area,
//! sleeps instead of polling.

use std::time::Duration;

/// Delay until the next requested repaint, if any.
///
/// `None` means sleep until an external event wakes the UI. A zero delay is
/// treated the same way so a timer cannot busy-loop.
pub fn next_repaint(pin_wait: Option<Duration>) -> Option<Duration> {
    match pin_wait {
        Some(delay) if !delay.is_zero() => Some(delay),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_window_is_not_woken() {
        assert_eq!(next_repaint(None), None);
    }

    #[test]
    fn pin_debounce_schedules_one_wakeup() {
        let delay = Duration::from_millis(350);
        assert_eq!(next_repaint(Some(delay)), Some(delay));
    }

    #[test]
    fn zero_delay_does_not_spin() {
        assert_eq!(next_repaint(Some(Duration::ZERO)), None);
    }
}
