# Authenticated artifact verification and rollback (staged foundation)

This independent Rust crate is a **source-only, offline-tested foundation**. It
does not modify the running client, the existing updater, release assets,
distribution endpoints, installer or any access-control logic. There is no
production signing key, signer, network request, or executable launch here.

## Why

The current updater uses CRC-32 to detect accidental changes and checks format
magic/version markers. These are useful integrity checks but cannot establish
publisher authenticity: someone able to replace both a manifest and artifact
can recompute both. A signature over authenticated metadata must instead be
verified using a public key provisioned independently of the download.

The crate uses deterministic, standard Ed25519 verification
(`ed25519-dalek::VerifyingKey::verify_strict`) and SHA-256. There is no
unsigned fallback. The only signing key in this crate is an RFC 8032 public
**test vector**, in the synthetic tests; it is unsuitable for real releases.

## Manifest v1 contract

A signer produces a UTF-8 JSON object and signs its **exact bytes**, including
any whitespace, with Ed25519. Transport the raw 64-byte detached signature
separately. The verifier authenticates the bytes before parsing. No
re-serialization, pre-hashed signing variant or key obtained from that
manifest is permitted.

Illustrative data (hash below is for the inert UTF-8 bytes `abc`; no client
artifact is used):

```json
{
  "schema": 1,
  "channel": "stable",
  "target": "fixture-target",
  "sequence": 1,
  "version": "fixture-1",
  "artifacts": [
    {
      "name": "fixture.txt",
      "size": 3,
      "sha256": "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    }
  ]
}
```

- Expected signing public key, channel, target, and security floor are configured
  independently in `Policy`; no remote metadata may supply or change them.
- Sequence is a positive monotonically increasing integer (maximum
  2^53-1, allowing interoperability with existing JSON tooling). It is separate
  from display version. A fresh store rejects values below the trusted floor;
  subsequent activation requires a sequence greater than its local watermark.
- Reject unknown/duplicate schema fields, unsafe artifact names, duplicates
  including case collisions, invalid hash encoding, missing/extra payloads,
  wrong lengths, empty values, and mismatched digests.
- Artifact IDs are one portable filename token, not a pathname. The crate does
  not unpack archives or map them to executable paths. A caller must separately
  ensure its required target-specific artifact set is complete and compatible.
- Limits: 256 KiB manifest, 256 listed artifacts, 64 MiB individually, 128 MiB
  combined, 384 MiB persisted state. These are bounds of this reference
  implementation, not claims about actual release size. A larger production
  release requires a streaming, disk-backed implementation rather than
  raising unbounded allocations.

## Transaction model

`UpdateStore` expects a pre-existing, application-private, same-filesystem
local directory. It stores an entire active generation, the preceding
generation, and the high-watermark in one state record. It never extracts
or runs those bytes.

- A new package is authenticated and its exact set fully verified before writing
  the record. The previous generation is eligible only if it also verifies and
  meets the current security floor.
- The replacement is written to a unique same-directory file using exclusive
  creation, then synced, closed, and renamed. Unix also syncs the containing
  directory. Failed pre-commit operations leave the old record untouched.
  A post-rename directory sync error is explicitly reported as committed but
  durability uncertain: reread before retrying.
- Writer concurrency is rejected using a directory lock. Crash leftovers are
  never selected. A stale lock is not automatically removed: an operator
  must establish that the process is gone before safely removing it.
- Current and rollback reads re-authenticate the stored bytes. Rollback is
  explicit and selects only the previous verified, non-revoked generation.
  It consumes the prior slot, preserves the watermark, and cannot authorize
  another install of the failed or older sequence.
- If the active payload is damaged but the prior record is intact, explicit
  rollback can recover. If the state record itself is unparseable, fail closed:
  do not silently bootstrap an empty store. A raised policy floor may replace
  an authenticated revoked generation, but may not keep it for rollback.

## Trust boundaries and remaining integration

The application-private store, trusted public key provisioning, policy floor
and process are trusted; this does not defend against same-user arbitrary code
execution, a malicious local administrator, local state deletion/restoration,
or a compromised signing key. The watermark blocks replay relative to intact
local state, not indefinite withholding or freeze attacks. Key rotation,
revocation and signed expiry/trusted-time policy require an explicit trusted
design and must never accept an untrusted key from the manifest.

Before production use, the maintainers must provision independently managed
release signing keys and trusted bootstrap pins, specify threshold/rotation/
revocation handling, assign monotonic channel/target sequences, sign actual
authorized releases in a protected process, verify the publisher signature
before any runtime/launcher loads an artifact, remove unsigned fallback paths
from the opt-in signed policy, and test power-loss/rename behavior on every
supported OS. The existing APK/platform code signatures and package permissions
remain distinct requirements. No existing distribution or access policy changes
are authorized by this crate. A runtime integration must also preserve existing
compatibility/policy checks and validate startup health before committing a
candidate to its last-known-good state.

Directory sync is implemented on Unix. This scratch run only verified Linux;
Windows crash durability, local client integration, large artifact streaming,
startup health acknowledgement and release signing/publishing are explicitly
not verified.

## Reproduce tests

```sh
cargo test --locked --manifest-path tools/update-core/Cargo.toml
```

With the locked dependencies already cached, add `--offline`. The tests use
only inert text payloads and temporary directories. No client executable,
release artifact, real account, network update, or actual signing credential is
required.

