//! Opt-in Windows UI compositor pacing. Inspired by Velacord's frame limiter
//! (EUPL-1.2, xMitzux/velacord@388c0b1762fd1d482cb493085f0d8383276f1d56).
//! https://github.com/xMitzux/velacord/blob/388c0b1762fd1d482cb493085f0d8383276f1d56/crates/runtime-desktop/src/frame_limit.rs
//!
//! Only the named GPUI VSync provider is affected. The original wait is
//! called once with unchanged arguments and its result is returned unchanged.
//! No extra waits on caller events or finite deadlines, and no hook when off.

mod policy;

use phoenix_hook::Inline;
use policy::Pacer;
use std::{
   cell::{Cell, RefCell},
   ffi::{CStr, c_void},
   path::Path,
   ptr::{NonNull, null_mut},
   sync::{
      OnceLock,
      atomic::{AtomicPtr, Ordering},
   },
   time::Instant,
};

const THREAD_NAME: &str = "VSyncProvider";
type Flush = unsafe extern "system" fn() -> i32;
type ClockWait = unsafe extern "system" fn(u32, *const isize, u32) -> u32;
static LIMITS: OnceLock<(bool, bool)> = OnceLock::new();
static EPOCH: OnceLock<Instant> = OnceLock::new();
static FLUSH: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
static CLOCK: AtomicPtr<c_void> = AtomicPtr::new(null_mut());

thread_local! {
   static PACING_THREAD: Cell<Option<bool>> = const { Cell::new(None) };
   static PACER: RefCell<Pacer> = RefCell::new(Pacer::default());
}

#[link(name = "kernel32")]
unsafe extern "system" {
   fn GetModuleHandleW(name: *const u16) -> *mut c_void;
   fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
   fn GetCurrentThread() -> isize;
   fn GetThreadDescription(thread: isize, name: *mut *mut u16) -> i32;
   fn LocalFree(memory: *mut c_void) -> *mut c_void;
}
#[link(name = "user32")]
unsafe extern "system" {
   fn GetForegroundWindow() -> isize;
   fn GetWindowThreadProcessId(window: isize, pid: *mut u32) -> u32;
}

pub fn install(home: &Path) {
   let Some(config) = crate::config::read(home) else {
      return;
   };
   let limits = (config.limit_foreground_fps, config.limit_background_fps);
   let enabled = limits.0 || limits.1;
   if !enabled || crate::safe_mode::recovery_pending(home) || LIMITS.set(limits).is_err() {
      return;
   }
   let flush = hook("dwmapi.dll", c"DwmFlush", flush as *const (), &FLUSH);
   let clock = hook(
      "dcomp.dll",
      c"DCompositionWaitForCompositorClock",
      clock as *const (),
      &CLOCK,
   );
   if !flush && !clock {
      log::warn!("frame pacing: no supported compositor wait found; inactive");
   } else {
      log::info!("frame pacing: optional UI limits enabled (DWM={flush}, DComp={clock})");
   }
}

fn hook(library: &str, symbol: &CStr, detour: *const (), slot: &'static AtomicPtr<c_void>) -> bool {
   // Do not load a new library or alter its lifetime. An unavailable API is
   // simply unsupported on this process/start.
   let wide: Vec<u16> = library.encode_utf16().chain([0]).collect();
   // SAFETY: NUL-terminated library name.
   let module = unsafe { GetModuleHandleW(wide.as_ptr()) };
   if module.is_null() {
      return false;
   }
   // SAFETY: module is already mapped and symbol is NUL-terminated.
   let target = NonNull::new(unsafe { GetProcAddress(module, symbol.as_ptr().cast()) });
   let detour = NonNull::new(detour.cast_mut().cast());
   let (Some(target), Some(detour)) = (target, detour) else {
      return false;
   };
   // SAFETY: called from prepare before Discord's threads run. The two
   // detours have their respective system ABIs. Sunhook fills the slot before
   // publishing the jump.
   match unsafe { Inline::attach_into(target, detour, slot) } {
      Ok(_) => true,
      Err(err) => {
         log::warn!("frame pacing: {}: {err}", symbol.to_string_lossy());
         false
      },
   }
}

fn focused() -> Option<bool> {
   // SAFETY: queries window state and writes one local DWORD.
   let window = unsafe { GetForegroundWindow() };
   let mut pid = 0;
   if window == 0 || unsafe { GetWindowThreadProcessId(window, &raw mut pid) } == 0 || pid == 0 {
      return None;
   }
   Some(pid == std::process::id())
}

fn named_pacing_thread() -> bool {
   PACING_THREAD
      .try_with(|cached| {
         if let Some(value) = cached.get() {
            return value;
         }
         let mut name = null_mut::<u16>();
         // SAFETY: GetThreadDescription returns a NUL-terminated allocation
         // from LocalAlloc. Compare only through the expected name or its first
         // mismatch, then release the buffer.
         if unsafe { GetThreadDescription(GetCurrentThread(), &raw mut name) } < 0 || name.is_null()
         {
            return false;
         }
         let first = unsafe { *name };
         let matches = THREAD_NAME
            .encode_utf16()
            .chain([0])
            .enumerate()
            .all(|(index, expected)| unsafe { *name.add(index) } == expected);
         unsafe { LocalFree(name.cast()) };
         if first != 0 {
            cached.set(Some(matches));
         }
         matches
      })
      .unwrap_or(false)
}

fn pace(eligible: bool) {
   // A failure here must not unwind through an external system ABI.
   let _ = std::panic::catch_unwind(|| {
      if !named_pacing_thread() {
         return;
      }
      let (front, back) = LIMITS.get().copied().unwrap_or_default();
      let fps = if eligible {
         policy::limit(front, back, focused(), true)
      } else {
         0
      };
      let epoch = EPOCH.get_or_init(Instant::now);
      let _ = PACER.try_with(|state| {
         if let Ok(mut pacer) = state.try_borrow_mut() {
            let delay = pacer.delay(epoch.elapsed(), fps);
            if !delay.is_zero() {
               std::thread::sleep(delay);
            }
            pacer.completed(epoch.elapsed(), fps);
         }
      });
   });
}

unsafe extern "system" fn flush() -> i32 {
   // SAFETY: Sunhook installs the trampoline before the detour can run.
   let original =
      unsafe { std::mem::transmute::<*mut c_void, Flush>(FLUSH.load(Ordering::Acquire)) };
   let result = unsafe { original() };
   pace(result >= 0);
   result
}

unsafe extern "system" fn clock(count: u32, handles: *const isize, timeout: u32) -> u32 {
   // SAFETY: the original trampoline and caller's exact arguments.
   let original =
      unsafe { std::mem::transmute::<*mut c_void, ClockWait>(CLOCK.load(Ordering::Acquire)) };
   let result = unsafe { original(count, handles, timeout) };
   pace(policy::clock_wait_eligible(count, timeout, result));
   result
}
