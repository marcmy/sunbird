//! Pure pacing policy. Time is monotonic and supplied by the caller.

use std::time::Duration;

/// The two opt-in presets are independent; uncertain focus is never throttled.
pub(crate) const fn limit(
   front: bool,
   back: bool,
   focused: Option<bool>,
   pacing_thread: bool,
) -> u32 {
   if !pacing_thread {
      return 0;
   }
   match focused {
      Some(true) if front => 60,
      Some(false) if back => 30,
      _ => 0,
   }
}

/// A clock-only infinite wait has no caller event or deadline to delay.
/// Do not interpret other statuses (including timeout) as a compositor tick.
pub(crate) const fn clock_wait_eligible(count: u32, timeout: u32, result: u32) -> bool {
   count == 0 && timeout == u32::MAX && result == 0
}

#[derive(Default)]
pub(crate) struct Pacer {
   last: Option<(Duration, u32)>,
}

impl Pacer {
   /// A changed setting/focus is a fresh frame, and never exceeds one period.
   pub(crate) fn delay(&self, now: Duration, fps: u32) -> Duration {
      let Some((last, previous)) = self.last else {
         return Duration::ZERO;
      };
      if fps == 0 || previous != fps {
         return Duration::ZERO;
      }
      (Duration::from_secs(1) / fps).saturating_sub(now.saturating_sub(last))
   }

   pub(crate) fn completed(&mut self, now: Duration, fps: u32) {
      self.last = (fps != 0).then_some((now, fps));
   }
}

#[cfg(test)]
mod tests {
   use std::time::Duration;

   use super::*;

   #[test]
   fn only_known_focus_on_pacing_thread_is_limited() {
      assert_eq!(limit(true, true, Some(true), true), 60);
      assert_eq!(limit(true, true, Some(false), true), 30);
      assert_eq!(limit(true, true, None, true), 0);
      assert_eq!(limit(true, true, Some(false), false), 0);
      assert_eq!(limit(false, true, Some(true), true), 0);
      assert_eq!(limit(true, false, Some(false), true), 0);
      assert_eq!(limit(false, false, Some(false), true), 0);
   }

   #[test]
   fn only_unbounded_clock_only_waits_are_eligible() {
      assert!(clock_wait_eligible(0, u32::MAX, 0));
      assert!(!clock_wait_eligible(1, u32::MAX, 1));
      assert!(!clock_wait_eligible(0, 10, 0));
      assert!(!clock_wait_eligible(0, u32::MAX, 258));
   }

   #[test]
   fn bounded_delay_and_first_tick_after_rate_change() {
      let mut pacing = Pacer::default();
      let zero = Duration::ZERO;
      assert_eq!(pacing.delay(zero, 30), zero);
      pacing.completed(zero, 30);
      let delay = pacing.delay(Duration::from_millis(8), 30);
      assert!(delay >= Duration::from_millis(25));
      assert!(delay < Duration::from_millis(26));
      assert_eq!(pacing.delay(Duration::from_millis(8), 60), zero);
      assert_eq!(pacing.delay(Duration::from_millis(8), 0), zero);
      assert_eq!(pacing.delay(Duration::from_secs(1), 30), zero);
      assert_eq!(pacing.delay(zero, 30), Duration::from_secs(1) / 30);
   }

   #[test]
   fn background_pacing_bounds_delivery_at_common_refresh_rates() {
      for refresh in [60, 75, 120, 144, 165, 240] {
         let mut p = Pacer::default();
         let step = Duration::from_secs(1) / refresh;
         let mut now = Duration::ZERO;
         let mut frames = 0;
         while now < Duration::from_secs(10) {
            now += step;
            now += p.delay(now, 30);
            p.completed(now, 30);
            frames += 1;
         }
         assert!((299..=303).contains(&frames), "{refresh}Hz: {frames}");
      }
   }
}
