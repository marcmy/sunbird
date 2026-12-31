//! Opt-in WASM store diagnostics. No tracing, payloads, or background sampling.

mod stats;

use stats::Timing;
pub(super) use stats::{Phase, Profile};
use std::fmt::Write as _;
use wasmtime::ResourceLimiter;

impl ResourceLimiter for Profile {
   fn memory_growing(
      &mut self,
      current: usize,
      desired: usize,
      maximum: Option<usize>,
   ) -> wasmtime::Result<bool> {
      self.memory_request(current, desired, maximum);
      Ok(true)
   }

   fn memory_grow_failed(&mut self, _error: wasmtime::Error) -> wasmtime::Result<()> {
      self.memory_failure();
      Ok(())
   }

   fn table_growing(
      &mut self,
      _current: usize,
      _desired: usize,
      _maximum: Option<usize>,
   ) -> wasmtime::Result<bool> {
      Ok(true)
   }
}

/// Only invoked on an explicit local copy request, not on the hot path.
pub(super) fn format_report(mut profiles: Vec<(String, Profile)>, skipped: usize) -> String {
   let cpu_total = |p: &Profile| {
      p.instantiation
         .cpu_total
         .saturating_add(p.blocking.cpu_total)
         .saturating_add(p.async_poll.cpu_total)
   };
   profiles.sort_by(|(a, p), (b, q)| cpu_total(q).cmp(&cpu_total(p)).then_with(|| a.cmp(b)));
   let mut out = format!(
      "Sunbird WASM profile (current stores, cumulative; {skipped} busy/unavailable skipped)\n\
       CPU includes host work on the executing thread; async polls may run multiple callbacks.\n\
       Memory values are eligible unshared growth requests and largest observed existing memory, not RSS/VRAM or exact allocations.\n\
       Shared memory, host allocations and QuickJS are not measured.\n"
   );
   for (name, p) in profiles {
      let _ = writeln!(
         out,
         "\n{name:?}: sampled CPU {:?}; eligible growth {} bytes; largest existing memory {} bytes; requests {}; failures {}",
         cpu_total(&p),
         p.eligible_growth_bytes,
         p.largest_existing_bytes,
         p.memory_requests,
         p.memory_failures
      );
      for (label, t) in [
         ("instantiate", &p.instantiation),
         ("blocking", &p.blocking),
         ("executor polls", &p.async_poll),
      ] {
         timing_line(&mut out, label, t);
      }
   }
   out
}

fn timing_line(out: &mut String, label: &str, t: &Timing) {
   let _ = writeln!(
      out,
      "  {label}: {} slices, CPU {:?} ({} sampled, max {:?}), wall {:?} (max {:?})",
      t.count, t.cpu_total, t.cpu_samples, t.cpu_max, t.wall_total, t.wall_max
   );
}

#[cfg(test)]
mod tests {
   use super::*;
   use wasmtime::{Engine, Memory, MemoryType, Store};

   #[test]
   fn real_memory_observer_preserves_growth_behavior() {
      let engine = Engine::default();
      let mut store = Store::new(&engine, Profile::default());
      store.limiter(|profile| profile);
      let mut control = Store::new(&engine, ());
      let ty = MemoryType::new(1, Some(3)).unwrap();
      let first = Memory::new(&mut store, ty.clone()).unwrap();
      let baseline = Memory::new(&mut control, ty).unwrap();
      let second = Memory::new(&mut store, MemoryType::new(2, Some(2)).unwrap()).unwrap();
      assert_eq!(
         first.grow(&mut store, 1).unwrap(),
         baseline.grow(&mut control, 1).unwrap()
      );
      assert!(first.grow(&mut store, 2).is_err());
      assert!(baseline.grow(&mut control, 2).is_err());
      assert!(second.grow(&mut store, u64::MAX).is_err());
      assert_eq!(first.data_size(&store), 2 * 65536);
      assert_eq!(second.data_size(&store), 2 * 65536);
      assert_eq!(store.data().eligible_growth_bytes, 4 * 65536);
      assert_eq!(store.data().memory_failures, 2);
   }

   #[test]
   fn report_marks_scope_and_sorts_by_sampled_cpu() {
      let mut slow = Profile::default();
      slow.begin_cpu(Some(std::time::Duration::ZERO));
      slow.record(
         Phase::Blocking,
         std::time::Duration::from_millis(5),
         Some(std::time::Duration::from_millis(4)),
      );
      let report = format_report(
         vec![("idle".into(), Profile::default()), ("busy".into(), slow)],
         2,
      );
      assert!(report.find("\"busy\"").unwrap() < report.find("\"idle\"").unwrap());
      assert!(report.contains("2 busy/unavailable skipped"));
      assert!(report.contains("not RSS/VRAM or exact allocations"));
   }
}
