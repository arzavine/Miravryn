use std::time::{Duration, Instant};

/// Maps media timestamps to their earliest observed local arrival. A late burst
/// must not move the clock forward and turn transport jitter into lasting delay.
#[derive(Debug, Default)]
pub(crate) struct ArrivalClock(Option<ArrivalWindow>);

#[derive(Debug)]
struct ArrivalWindow {
    anchor: (i64, Instant),
    recent: (i64, Instant),
    refresh_at: Instant,
}

fn at_pts((base_pts, base_arrival): (i64, Instant), pts: i64) -> Option<Instant> {
    let offset = u64::try_from(pts.checked_sub(base_pts)?).ok()?;
    base_arrival.checked_add(Duration::from_micros(offset))
}

impl ArrivalClock {
    pub(crate) fn observe(&mut self, pts: i64, arrival: Instant) -> Instant {
        let sample = (pts, arrival);
        let window = self.0.get_or_insert_with(|| ArrivalWindow {
            anchor: sample,
            recent: sample,
            refresh_at: arrival + Duration::from_secs(1),
        });
        // Forget old minima so clock drift or a lasting change in transit time
        // cannot cause fresh media to be treated as late indefinitely.
        if arrival >= window.refresh_at {
            window.anchor = window.recent;
            window.recent = sample;
            window.refresh_at = arrival + Duration::from_secs(1);
        }
        if at_pts(window.recent, pts).is_none_or(|time| arrival < time) {
            window.recent = sample;
        }
        if let Some(predicted) = at_pts(window.anchor, pts).filter(|&time| time <= arrival) {
            return predicted;
        }
        window.anchor = sample;
        arrival
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrival_clock_ignores_late_bursts_and_resets_on_earlier_arrival() {
        let start = Instant::now();
        let mut clock = ArrivalClock::default();
        assert_eq!(clock.observe(1_000, start), start);
        assert_eq!(
            clock.observe(21_000, start + Duration::from_millis(150)),
            start + Duration::from_millis(20)
        );
        let early = start + Duration::from_millis(35);
        assert_eq!(clock.observe(41_000, early), early);
        assert_eq!(
            clock.observe(61_000, start + Duration::from_millis(100)),
            early + Duration::from_millis(20)
        );
        let reset = start + Duration::from_millis(110);
        assert_eq!(clock.observe(0, reset), reset);
    }

    #[test]
    fn arrival_clock_accepts_a_sustained_shift_after_its_recent_window() {
        let start = Instant::now();
        let mut clock = ArrivalClock::default();
        clock.observe(0, start);
        clock.observe(900_000, start + Duration::from_millis(1_100));
        clock.observe(1_200_000, start + Duration::from_millis(1_400));
        let arrival = start + Duration::from_millis(2_200);
        assert_eq!(clock.observe(2_000_000, arrival), arrival);
    }
}
