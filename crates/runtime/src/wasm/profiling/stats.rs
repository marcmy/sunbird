//! Fixed-size, payload-free per-store counters.

use std::time::Duration;

#[derive(Clone, Copy, Debug)]
pub(crate) enum Phase {
   Instantiate,
   Blocking,
   Async,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Timing {
   pub(crate) count: u64,
   pub(crate) cpu_samples: u64,
   pub(crate) cpu_total: Duration,
   pub(crate) cpu_max: Duration,
   pub(crate) wall_total: Duration,
   pub(crate) wall_max: Duration,
}

impl Timing {
   fn record(&mut self, wall: Duration, cpu: Option<Duration>) {
      self.count = self.count.saturating_add(1);
      self.wall_total = self.wall_total.saturating_add(wall);
      self.wall_max = self.wall_max.max(wall);
      if let Some(cpu) = cpu {
         self.cpu_samples = self.cpu_samples.saturating_add(1);
         self.cpu_total = self.cpu_total.saturating_add(cpu);
         self.cpu_max = self.cpu_max.max(cpu);
      }
   }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Profile {
   pub(crate) instantiation: Timing,
   pub(crate) blocking: Timing,
   pub(crate) async_poll: Timing,
   cpu_start: Option<Duration>,
   pub(crate) eligible_growth_bytes: u64,
   pub(crate) memory_requests: u64,
   pub(crate) memory_failures: u64,
   pub(crate) largest_existing_bytes: u64,
}

impl Profile {
   pub(crate) fn begin_cpu(&mut self, reading: Option<Duration>) {
      self.cpu_start = reading;
   }

   pub(crate) fn record(&mut self, phase: Phase, wall: Duration, reading: Option<Duration>) {
      let cpu = self
         .cpu_start
         .take()
         .and_then(|start| reading?.checked_sub(start));
      let timing = match phase {
         Phase::Instantiate => &mut self.instantiation,
         Phase::Blocking => &mut self.blocking,
         Phase::Async => &mut self.async_poll,
      };
      timing.record(wall, cpu);
   }

   // A request is not a successful allocation. Never roll back a previous
   // request on a failure notification: Wasmtime can report unmatched failures.
   pub(crate) fn memory_request(&mut self, current: usize, desired: usize, maximum: Option<usize>) {
      self.memory_requests = self.memory_requests.saturating_add(1);
      self.largest_existing_bytes = self.largest_existing_bytes.max(current as u64);
      if maximum.is_none_or(|max| desired <= max) {
         self.eligible_growth_bytes = self
            .eligible_growth_bytes
            .saturating_add(desired.saturating_sub(current) as u64);
      }
   }

   pub(crate) fn memory_failure(&mut self) {
      self.memory_failures = self.memory_failures.saturating_add(1);
   }
}

#[cfg(test)]
mod tests {
   use super::*;
   use std::time::Duration;

   #[test]
   fn phases_and_missing_cpu_are_distinct() {
      let mut p = Profile::default();
      p.begin_cpu(Some(Duration::from_millis(10)));
      p.record(
         Phase::Blocking,
         Duration::from_millis(12),
         Some(Duration::from_millis(14)),
      );
      p.begin_cpu(None);
      p.record(
         Phase::Blocking,
         Duration::from_millis(20),
         Some(Duration::from_millis(40)),
      );
      p.begin_cpu(Some(Duration::from_millis(50)));
      p.record(
         Phase::Async,
         Duration::from_millis(9),
         Some(Duration::from_millis(53)),
      );
      p.begin_cpu(Some(Duration::from_millis(100)));
      p.record(
         Phase::Instantiate,
         Duration::from_millis(25),
         Some(Duration::from_millis(99)),
      );
      assert_eq!(p.blocking.count, 2);
      assert_eq!(p.blocking.cpu_samples, 1);
      assert_eq!(p.blocking.cpu_total, Duration::from_millis(4));
      assert_eq!(p.blocking.wall_total, Duration::from_millis(32));
      assert_eq!(p.blocking.wall_max, Duration::from_millis(20));
      assert_eq!(p.async_poll.cpu_total, Duration::from_millis(3));
      assert_eq!(p.instantiation.cpu_samples, 0);
   }

   #[test]
   fn requests_and_unmatched_failures_dont_claim_allocations() {
      let mut p = Profile::default();
      p.memory_request(0, 65536, None);
      p.memory_request(0, 131072, Some(131072));
      p.memory_request(65536, 131072, Some(196608));
      p.memory_request(131072, 262144, Some(131072));
      p.memory_failure();
      p.memory_failure(); // Wasmtime may signal a failure without a prior request.
      assert_eq!(p.eligible_growth_bytes, 262144);
      assert_eq!(p.memory_requests, 4);
      assert_eq!(p.memory_failures, 2);
      assert_eq!(p.largest_existing_bytes, 131072);
   }

   #[test]
   fn counters_saturate_and_invalid_delta_is_ignored() {
      let mut p = Profile::default();
      p.eligible_growth_bytes = u64::MAX - 1;
      p.memory_requests = u64::MAX;
      p.memory_failures = u64::MAX;
      p.memory_request(0, 65536, None);
      p.memory_request(5, 1, None);
      p.memory_failure();
      assert_eq!(p.eligible_growth_bytes, u64::MAX);
      assert_eq!(p.memory_requests, u64::MAX);
      assert_eq!(p.memory_failures, u64::MAX);
      p.blocking.wall_total = Duration::MAX;
      p.blocking.count = u64::MAX;
      p.record(Phase::Blocking, Duration::from_secs(1), None);
      assert_eq!(p.blocking.wall_total, Duration::MAX);
      assert_eq!(p.blocking.count, u64::MAX);
   }
}
