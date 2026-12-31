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
  No concurrent writer is started while backoff is in progress.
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
  sticky fail-closed pause requires explicit clear resolution.
- An explicit message/chat clear is accepted into the ordered journal before
  removing the memory representation. Legacy migration checks committed
  SQLite markers for successful imports, global/message/chat clears and
  previous retention cutoffs, inside the import SQL transaction. Erasing
  all history also erases its per-account/per-message/per-chat markers and
  leaves only the non-identifying global legacy marker. No new legacy
  data is migrated after that explicit erasure. Normal newly opted-in
  history is not blocked by migration-only markers.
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
applies the patch only in the temporary archive, runs six direct Rust journal
tests and six in-memory SQLite tests extracting statements from actual patched
source. All **12/12** passed locally. SQLite fixtures are solely synthetic and
include transaction rollback/retry, per-account message/chat clear, stale legacy
replay, completed migration marker, monotonic prune watermark and no
per-account identifiers after global clear.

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

This is a review artifact, not a built catalog update. The external source
must be pinned and the patch deliberately integrated and independently
reviewed before any catalog upgrade. The separate shader/native-layout
changes in #10 remain independent and require their own live validation.
