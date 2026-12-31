# Opt-in WASM plugin profiling

Measure before imposing resource limits. Keep this independent of frame pacing. Each live WASM store optionally owns one fixed-size profile. Use existing CPU budget samples; distinguish instantiation, blocking dispatches and executor poll slices. CPU includes host work on that thread; async slices can run multiple callbacks; no promise of exclusive guest time. Store totals, counts, maxima and availability, not messages, hook names, arguments, credentials or traces.

**Approaches.** An always-on trace or an automatic working-set trim can introduce latency and misrepresent memory. Prefer opt-in store-local counters and on-demand snapshots; no background sampling or logging. Desktop General offers an off-by-default restart-required switch and a local Copy WASM profile action. Never block on a busy plugin; report skipped snapshots. No persistent or network telemetry.

Wasmtime 51.0.2's ResourceLimiter is not an allocation-completion API: memory_grow_failed can occur without memory_growing and has no memory identity, and shared memory is not observed. Track cumulative eligible unshared linear-memory growth requests, largest observed existing memory, and failures separately, never call this RSS or exact allocated bytes. Record a conservative request total rather than subtracting the wrong allocation. Default Wasmtime object-count limits, growth behavior and existing CPU budgets remain unchanged. No new memory cap until measurements justify it.

Verify pure counters and real Wasmtime memory requests (two memories, successful and failed grows), default-off config round-trip, integrated Windows compilation and targeted tests. No live Discord or release/installer, no access-control changes.
