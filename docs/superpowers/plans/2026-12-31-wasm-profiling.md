# Implementation
1. Test fixed-size counters for CPU availability, phase separation, saturation, and request/failure ambiguity. Implement pure statistics.
2. Test Wasmtime adapter with two real memories and rejected growth; the observer always permits requests and retains default object-count limits.
3. Wire optional per-Guest profile into boot, blocking and async poll boundaries, reuse existing CPU samples; snapshot only with try_lock.
4. Add persisted default-off desktop toggle, startup initialization and explicit local copy action, preserving current runtime on toggle until restart.
5. Run pure and integrated source tests. Review privacy, lock ordering, and disabled overhead. Open independent draft PR and run source-only Windows CI.
