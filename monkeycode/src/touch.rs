use std::collections::HashMap;
use std::time::{Duration, Instant};

pub(crate) const LONG_PRESS_DURATION: Duration = Duration::from_millis(500);
pub(crate) const LONG_PRESS_MAX_DRIFT_PX: f64 = 12.0;

#[derive(Debug, Clone, Copy)]
struct Finger {
    start_time: Instant,
    start: (f64, f64),
    last: (f64, f64),
}

#[derive(Debug, Default)]
pub(crate) struct TouchTracker {
    fingers: HashMap<u64, Finger>,
    long_press_fired: bool,
}

impl TouchTracker {
    pub(crate) fn finger_count(&self) -> usize {
        self.fingers.len()
    }

    pub(crate) fn begin(&mut self, id: u64, pos: (f64, f64), now: Instant) {
        if self.fingers.is_empty() {
            self.long_press_fired = false;
        }
        self.fingers.insert(id, Finger { start_time: now, start: pos, last: pos });
    }

    pub(crate) fn moved(&mut self, id: u64, pos: (f64, f64)) -> f64 {
        let Some(finger) = self.fingers.get_mut(&id) else {
            return 0.0;
        };
        let dy = pos.1 - finger.last.1;
        finger.last = pos;
        dy
    }

    pub(crate) fn end(&mut self, id: u64) {
        self.fingers.remove(&id);
        if self.fingers.is_empty() {
            self.long_press_fired = false;
        }
    }

    pub(crate) fn take_long_press(&mut self, now: Instant) -> Option<(f64, f64)> {
        if self.long_press_fired || self.fingers.len() != 1 {
            return None;
        }
        let finger = self.fingers.values().next()?;
        let drift = ((finger.last.0 - finger.start.0).powi(2) + (finger.last.1 - finger.start.1).powi(2)).sqrt();
        if drift > LONG_PRESS_MAX_DRIFT_PX
            || now.saturating_duration_since(finger.start_time) < LONG_PRESS_DURATION
        {
            return None;
        }
        self.long_press_fired = true;
        Some(finger.last)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_still_finger_held_long_enough_triggers_exactly_one_long_press() {
        let mut tracker = TouchTracker::default();
        let t0 = Instant::now();
        tracker.begin(1, (10.0, 20.0), t0);

        assert_eq!(tracker.take_long_press(t0 + Duration::from_millis(100)), None);
        assert_eq!(tracker.take_long_press(t0 + LONG_PRESS_DURATION), Some((10.0, 20.0)));
        assert_eq!(tracker.take_long_press(t0 + LONG_PRESS_DURATION * 2), None);
    }

    #[test]
    fn a_finger_that_drifts_never_counts_as_a_long_press() {
        let mut tracker = TouchTracker::default();
        let t0 = Instant::now();
        tracker.begin(1, (0.0, 0.0), t0);
        tracker.moved(1, (0.0, LONG_PRESS_MAX_DRIFT_PX + 1.0));

        assert_eq!(tracker.take_long_press(t0 + LONG_PRESS_DURATION * 4), None);
    }

    #[test]
    fn a_second_finger_cancels_the_long_press() {
        let mut tracker = TouchTracker::default();
        let t0 = Instant::now();
        tracker.begin(1, (0.0, 0.0), t0);
        tracker.begin(2, (50.0, 0.0), t0);

        assert_eq!(tracker.finger_count(), 2);
        assert_eq!(tracker.take_long_press(t0 + LONG_PRESS_DURATION * 2), None);
    }

    #[test]
    fn moved_reports_the_vertical_delta_since_the_last_move() {
        let mut tracker = TouchTracker::default();
        tracker.begin(1, (0.0, 100.0), Instant::now());

        assert_eq!(tracker.moved(1, (0.0, 90.0)), -10.0);
        assert_eq!(tracker.moved(1, (0.0, 95.0)), 5.0);
        assert_eq!(tracker.moved(99, (0.0, 0.0)), 0.0);
    }

    #[test]
    fn lifting_every_finger_rearms_the_long_press_for_the_next_touch() {
        let mut tracker = TouchTracker::default();
        let t0 = Instant::now();
        tracker.begin(1, (1.0, 1.0), t0);
        assert!(tracker.take_long_press(t0 + LONG_PRESS_DURATION).is_some());
        tracker.end(1);

        let t1 = t0 + Duration::from_secs(5);
        tracker.begin(2, (3.0, 3.0), t1);
        assert_eq!(tracker.take_long_press(t1 + LONG_PRESS_DURATION), Some((3.0, 3.0)));
    }
}
