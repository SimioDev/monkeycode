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
    last_pinch_distance: Option<f64>,
}

pub(crate) const PINCH_PX_PER_ZOOM_STEP: f64 = 24.0;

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

    pub(crate) fn pinch_distance_delta(&mut self) -> f64 {
        if self.fingers.len() != 2 {
            self.last_pinch_distance = None;
            return 0.0;
        }
        let mut points = self.fingers.values().map(|f| f.last);
        let (a, b) = (points.next().unwrap_or_default(), points.next().unwrap_or_default());
        let distance = ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt();
        let delta = self.last_pinch_distance.map_or(0.0, |previous| distance - previous);
        self.last_pinch_distance = Some(distance);
        delta
    }

    pub(crate) fn midpoint(&self) -> Option<(f64, f64)> {
        if self.fingers.is_empty() {
            return None;
        }
        let count = self.fingers.len() as f64;
        let (sx, sy) = self.fingers.values().fold((0.0, 0.0), |acc, f| (acc.0 + f.last.0, acc.1 + f.last.1));
        Some((sx / count, sy / count))
    }

    pub(crate) fn end(&mut self, id: u64) {
        self.last_pinch_distance = None;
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
    fn spreading_two_fingers_reports_a_positive_pinch_delta_and_pinching_a_negative_one() {
        let mut tracker = TouchTracker::default();
        let t0 = Instant::now();
        tracker.begin(1, (100.0, 100.0), t0);
        tracker.begin(2, (200.0, 100.0), t0);
        assert_eq!(tracker.pinch_distance_delta(), 0.0);

        tracker.moved(2, (240.0, 100.0));
        assert_eq!(tracker.pinch_distance_delta(), 40.0);

        tracker.moved(2, (210.0, 100.0));
        assert_eq!(tracker.pinch_distance_delta(), -30.0);
    }

    #[test]
    fn pinch_delta_is_zero_unless_exactly_two_fingers_are_down() {
        let mut tracker = TouchTracker::default();
        tracker.begin(1, (0.0, 0.0), Instant::now());
        assert_eq!(tracker.pinch_distance_delta(), 0.0);
    }

    #[test]
    fn midpoint_is_the_average_of_the_fingers() {
        let mut tracker = TouchTracker::default();
        let t0 = Instant::now();
        assert_eq!(tracker.midpoint(), None);
        tracker.begin(1, (0.0, 0.0), t0);
        tracker.begin(2, (100.0, 50.0), t0);
        assert_eq!(tracker.midpoint(), Some((50.0, 25.0)));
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
