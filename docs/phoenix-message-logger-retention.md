# Message Logger external-catalog retention repair (review-only patch)

This source patch targets **sunbird-tools/plugins commit
`ef57c7f7744c637b976e58d0d855158c0d5931a9`** (Message Logger 0.6.0,
EUPL-1.2, author amaanq as declared in the source; no upstream source
publication or catalog pointer change). Follow-up to external catalog PR #10.
It does not change message collection, access control, sender behavior, the
plugin defaults, the client loader, installers or any release path.

## Failure being repaired

The pinned SQLite history implementation takes commands from the queue before
the asynchronous atomic transaction reports success. An error loses the
taken commands, and the flush resets its running flag without scheduling a
retry. That means an explicit clear or disabling saved history can leave
previously saved data on disk. The read generation alone also does not
prevent a read begun after a clear is queued but before the deletion commits.

## Source-only repair

- An ordered, bounded journal retains each accepted operation until the host
  reports successful SQLite commit; a failed transaction leaves the original
  batch intact. Retry uses 1-second exponential backoff capped at 60 seconds.
  No concurrent writer is started while backoff is in progress. A failed
  batch retries one indivisible operation at a time, preserving ordering
  and all tombstones; no optional operation is silently discarded based on
  an ambiguous host error.
- Clear-all supersedes earlier queued work through a separate epoch; completion
  of an older in-flight transaction cannot consume the replacement deletion.
  Account switches invalidate pending reads, not the already account-keyed
  accepted SQL operations. Pending privacy deletions block reads before and
  after query completion; new persistence pauses if a requested deletion cannot
  be queued. An explicit failure toast says the deletion has not completed,
  and a repeated matching deletion can resolve the rejected request. Only
  an explicit global clear can supersede the entire journal; no pressure-triggered
  global purge is performed.
- Reserved deletion capacity (up to 512 operations/8 MiB total; optional
  writes cap at 256 operations/4 MiB), batches of at most 16 groups, bounded
  pending read/dirty IDs and rejected keys, and adjacent-only coalescing of
  equal deletions. Optional history captures may be refused with a visible
  warning under storage pressure. If rejected-key tracking itself fills, a
  sticky fail-closed pause requires explicit clear resolution. Rejected
  implicit per-message and age-cutoff deletions retry when journal space
  becomes available, even if the current retention setting is relaxed.
- An explicit message/chat clear is accepted into the ordered journal before
  removing the memory representation, including history hidden by ignore
  settings. Retention shortening immediately forgets existing captures older
  than the effective cutoff and invalidates their dirty and pending read IDs;
  later widening or indefinite retention cannot resurrect them. This is not
  a permanent age restriction on newly captured history. Legacy migration checks committed
  SQLite markers for successful imports, global/message/chat clears and
  previous retention cutoffs, inside the import SQL transaction. Erasing
  all history also erases its per-account/per-message/per-chat markers and
  leaves only the non-identifying global legacy marker. No new legacy
  data is migrated after that explicit erasure. Normal newly opted-in
  history is not blocked by migration-only markers.
- Async callbacks capture both account and privacy generation before awaiting;
  each continuation validates the actual host-reported user and captured
  generation before restoring memory, showing history or applying a stale
  delete confirmation. Logout (None) invalidates state. Reads select one
  row per SQLite request, keeping legal 4 MiB rows safely within the 8 MiB
  host result cap; deleted-message history uses bounded keyset paging (at
  most the previous 100 rows), and persistence reads one ID at a time.
- Saves remain opt-in (`keep_across_restarts=false` by default); the existing
  30-day default and explicit indefinite option are unchanged. No new
  network calls, data grants, or message-retention features.

## Verification (public source and synthetic fixtures only)

The unified diff at `scripts/message-logger-retention.patch` applies to the
exact external revision above. No catalog pointer is moved by this PR.

```sh
# Supply an isolated authorized checkout at the exact public upstream commit.
bash scripts/check-message-logger-retention.sh /path/to/plugins
```

The script verifies the checkout's HEAD, archives the exact commit into a
temporary directory (not its live working tree), performs `git apply --check`,
applies the patch only in the temporary archive, runs eight direct Rust journal tests, seven in-memory SQLite tests extracting
statements from actual patched source, and three Rust runtime-helper tests
compiled from the exact patched source with synthetic host/UI stubs. All
**18 unique cases passed locally** (the extracted helper test binary also
reruns the journal tests). SQLite fixtures are solely synthetic and
include transaction rollback/retry, per-account message/chat clear, stale legacy
replay, completed migration marker, monotonic prune watermark, legal near-4 MiB
rows across the single-row keyset pages, and no per-account identifiers after
global clear. The extracted production helpers exercise hidden-row chat
erasure, shorten-then-widen retention including pending dirty IDs and a stale
callback, plus front-account switch before READY and logout. These tests do
not launch Phoenix or access its data.

The patched message-logger crate also passed `cargo +stable check --locked
--target wasm32-unknown-unknown -p message-logger` against the exact locked
SDK revision `cdec3eb97afc9db66ec8cce32b023ae900bc2626` (Rust 1.101.0;
`RUSTFLAGS=-Cpanic=abort` overrides the external workspace's nightly-only
panic strategy for this source type-check). No client, plugin packaging,
runtime launch, real account data or distribution was used.

## Honest limitations

The host's SQLite transaction rolls back on failure; the fix makes success
depend on confirmation of that commit and retries while the plugin remains
running. The separate host JSON `storage.delete` interface returns no durable
acknowledgement and uses asynchronous write-behind. A successful SQLite
tombstone commit prevents old JSON data from being imported again, but does
not prove physical removal of that legacy file. If the process or plugin
stops while SQLite is inaccessible, a queued clear cannot be guaranteed
across that stop; the user gets explicit failure feedback and saved history
is not read or claimed erased while retrying. With the opt-in setting saved
as false, the next startup again attempts the purge before enabling
persistent history. An explicit clear while opt-in remains true cannot
guarantee durable intent if both storage and process fail before a commit;
this is a host durability limitation, not an assertion of success.

A persistently failing optional write can still hold later operations until
the DB accepts it or the user explicitly clears all saved history. The host
provides error strings, not a typed, reliable distinction between poison
data and transient database failure; refusing to guess avoids silent loss.
The single-operation retry isolates aggregate size/time failures, and the
optional byte cap rejects oversized captures before enqueueing. The host
current-user API returns the platform's known foreground user immediately,
but falls back to its cached store identity on NotReady/Untracked platforms.
The plugin cannot independently identify an unreported switch/logout or a
switch away and back between checks. Revalidation uses the freshest identity
the SDK exposes; no claim of stronger account detection is made.

This is a review artifact, not a built catalog update. The external source
must be pinned and the patch deliberately integrated and independently
reviewed before any catalog upgrade. The separate shader/native-layout
changes in #10 remain independent and require their own live validation.
