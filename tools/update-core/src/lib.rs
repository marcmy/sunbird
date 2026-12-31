//! Independent, fail-closed artifact verification and local transactional selection.
//! This crate performs no networking, execution, installation or access-control changes.
#![forbid(unsafe_code)]

use base64::{Engine as _, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
   collections::{BTreeMap, BTreeSet},
   fs::{self, File, OpenOptions},
   io::{ErrorKind, Read as _, Write as _},
   path::{Path, PathBuf},
   sync::atomic::{AtomicU64, Ordering},
};

const MAX_MANIFEST: usize = 256 * 1024;
const MAX_ARTIFACT: usize = 64 * 1024 * 1024;
const MAX_TOTAL: usize = 128 * 1024 * 1024;
// Two base64-encoded generations plus metadata and manifest.
const MAX_STATE: usize = 384 * 1024 * 1024;
const MAX_SEQUENCE: u64 = 9_007_199_254_740_991;
const MAX_ARTIFACTS: usize = 256;

type UpdateResult<T> = Result<T, String>;

/// Trust is provisioned by the caller independently of the downloaded data.
/// A weak signing key, malformed channel or missing release floor is rejected.
#[derive(Clone)]
pub struct Policy {
   public_key: VerifyingKey,
   channel: String,
   target: String,
   minimum_sequence: u64,
}
impl Policy {
   pub fn new(public_key: VerifyingKey, channel: &str, target: &str, minimum_sequence: u64) -> UpdateResult<Self> {
      if public_key.is_weak() || !token(channel) || !token(target) || !(1..=MAX_SEQUENCE).contains(&minimum_sequence) {
         return Err("invalid update trust policy".into());
      }
      Ok(Self { public_key, channel: channel.into(), target: target.into(), minimum_sequence })
   }
}

/// Untrusted inputs: callers must not use these bytes until verification succeeds.
#[derive(Clone)]
pub struct Package {
   pub manifest: Vec<u8>,
   pub signature: Vec<u8>,
   pub artifacts: BTreeMap<String, Vec<u8>>,
}
impl Package {
   #[must_use]
   pub fn new(manifest: Vec<u8>, signature: Vec<u8>, artifacts: BTreeMap<String, Vec<u8>>) -> Self {
      Self { manifest, signature, artifacts }
   }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
   schema: u32,
   channel: String,
   target: String,
   sequence: u64,
   version: String,
   artifacts: Vec<Entry>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
   name: String,
   size: u64,
   sha256: String,
}

/// Owns a snapshot of the authenticated bytes; no mutable access to those bytes.
pub struct VerifiedPackage {
   verified: Manifest,
   package: Package,
}
impl VerifiedPackage {
   #[must_use]
   pub fn sequence(&self) -> u64 { self.verified.sequence }
   #[must_use]
   pub fn version(&self) -> &str { &self.verified.version }
   #[must_use]
   pub fn artifact(&self, name: &str) -> Option<&[u8]> {
      self.package.artifacts.get(name).map(Vec::as_slice)
   }
}

fn token(text: &str) -> bool {
   (1..=128).contains(&text.len())
      && text.as_bytes()[0].is_ascii_alphanumeric()
      && text.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
      && !text.ends_with('.')
}
fn artifact_name(name: &str) -> bool {
   if !token(name) { return false; }
   let stem = name.split('.').next().unwrap_or_default().to_ascii_uppercase();
   !matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
      && !(stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT"))
         && stem.as_bytes()[3].is_ascii_digit())
}

fn parse_manifest(package: &Package, policy: &Policy) -> UpdateResult<Manifest> {
   if package.manifest.is_empty() || package.manifest.len() > MAX_MANIFEST {
      return Err("manifest size exceeds limit or is empty".into());
   }
   let signature = Signature::from_slice(&package.signature)
      .map_err(|_| "missing or invalid Ed25519 signature length")?;
   policy.public_key.verify_strict(&package.manifest, &signature)
      .map_err(|_| "manifest signature not trusted")?;
   let manifest: Manifest = serde_json::from_slice(&package.manifest)
      .map_err(|e| format!("invalid signed manifest: {e}"))?;
   if manifest.schema != 1 || manifest.channel != policy.channel || manifest.target != policy.target
      || !token(&manifest.version)
      || !(policy.minimum_sequence..=MAX_SEQUENCE).contains(&manifest.sequence)
      || !(1..=MAX_ARTIFACTS).contains(&manifest.artifacts.len())
   {
      return Err("manifest schema, channel, target, sequence, version or artifact count invalid".into());
   }
   let mut total = 0usize;
   let mut names = BTreeSet::new();
   for entry in &manifest.artifacts {
      if !artifact_name(&entry.name) || !names.insert(entry.name.to_ascii_lowercase()) {
         return Err("unsafe or duplicate artifact name".into());
      }
      let size = usize::try_from(entry.size).map_err(|_| "artifact size out of range")?;
      if !(1..=MAX_ARTIFACT).contains(&size) || total.checked_add(size).is_none_or(|n| n > MAX_TOTAL) {
         return Err("artifact size exceeds limit or is empty".into());
      }
      total += size;
      if entry.sha256.len() != 64
         || !entry.sha256.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
      {
         return Err("invalid SHA-256 encoding".into());
      }
   }
   Ok(manifest)
}

/// Verify the exact raw signed manifest, then every declared payload by length
/// and SHA-256. No unsigned mode, missing hash fallback, or unknown artifacts.
pub fn verify_package(package: &Package, policy: &Policy) -> UpdateResult<VerifiedPackage> {
   let verified = parse_manifest(package, policy)?;
   if verified.artifacts.len() != package.artifacts.len() {
      return Err("missing or unexpected artifacts".into());
   }
   for entry in &verified.artifacts {
      let bytes = package.artifacts.get(&entry.name).ok_or("missing artifact")?;
      if bytes.len() as u64 != entry.size || format!("{:x}", Sha256::digest(bytes)) != entry.sha256 {
         return Err(format!("artifact {} failed size or SHA-256 verification", entry.name));
      }
   }
   Ok(VerifiedPackage { verified, package: package.clone() })
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredPackage {
   manifest: String,
   signature: String,
   artifacts: BTreeMap<String, String>,
}
impl StoredPackage {
   fn encode(package: &Package) -> Self {
      Self {
         manifest: STANDARD.encode(&package.manifest),
         signature: STANDARD.encode(&package.signature),
         artifacts: package.artifacts.iter().map(|(name, bytes)| (name.clone(), STANDARD.encode(bytes))).collect(),
      }
   }
   fn decode(&self) -> UpdateResult<Package> {
      fn decode(value: &str, maximum: usize) -> UpdateResult<Vec<u8>> {
         if value.len() > maximum.div_ceil(3) * 4 {
            return Err("encoded data exceeds limit".into());
         }
         let bytes = STANDARD.decode(value).map_err(|_| "invalid stored base64")?;
         if bytes.len() > maximum { return Err("decoded data exceeds limit".into()); }
         Ok(bytes)
      }
      if self.artifacts.len() > MAX_ARTIFACTS { return Err("too many stored artifacts".into()); }
      let mut artifacts = BTreeMap::new();
      let mut total = 0usize;
      for (name, value) in &self.artifacts {
         if !artifact_name(name) { return Err("invalid stored artifact name".into()); }
         let bytes = decode(value, MAX_ARTIFACT)?;
         total = total.checked_add(bytes.len()).filter(|&n| n <= MAX_TOTAL).ok_or("stored data exceeds limit")?;
         artifacts.insert(name.clone(), bytes);
      }
      Ok(Package::new(decode(&self.manifest, MAX_MANIFEST)?, decode(&self.signature, 64)?, artifacts))
   }
   fn verify(&self, policy: &Policy) -> UpdateResult<VerifiedPackage> {
      verify_package(&self.decode()?, policy)
   }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
   schema: u32,
   high_watermark: u64,
   active: StoredPackage,
   previous: Option<StoredPackage>,
}

/// Stores a complete current generation and at most one prior generation in
/// one atomically replaced state file. Callers must use an application-private
/// local directory, never one writable by other users or a network share.
/// This is a reference transactional store for bounded sets, not a binary
/// extraction/installation routine. It never starts or replaces executables.
pub struct UpdateStore {
   root: PathBuf,
   policy: Policy,
}
impl UpdateStore {
   #[must_use]
   pub fn new(root: &Path, policy: Policy) -> Self {
      Self { root: root.to_owned(), policy }
   }

   fn read_state(&self) -> UpdateResult<Option<State>> {
      let path = self.root.join("state.json");
      match fs::symlink_metadata(&path) {
         Ok(meta) if meta.file_type().is_file() => {},
         Ok(_) => return Err("update state is not a regular file".into()),
         Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
         Err(e) => return Err(format!("read update state: {e}")),
      }
      let file = File::open(path).map_err(|e| format!("open update state: {e}"))?;
      let mut bytes = Vec::new();
      file.take((MAX_STATE + 1) as u64).read_to_end(&mut bytes).map_err(|e| format!("read update state: {e}"))?;
      if bytes.len() > MAX_STATE { return Err("update state exceeds limit".into()); }
      let state: State = serde_json::from_slice(&bytes).map_err(|e| format!("invalid update state: {e}"))?;
      if state.schema != 1 || !(1..=MAX_SEQUENCE).contains(&state.high_watermark) {
         return Err("invalid update state schema or watermark".into());
      }
      Ok(Some(state))
   }

   /// Re-authenticate the bytes at each read; corrupted state is not treated as
   /// an empty store. No install, extract or executable path is returned.
   pub fn current(&self) -> UpdateResult<VerifiedPackage> {
      let state = self.read_state()?.ok_or("no active generation")?;
      let active = state.active.verify(&self.policy)?;
      if active.sequence() > state.high_watermark { return Err("invalid state watermark".into()); }
      Ok(active)
   }

   /// Require a monotonically increasing release sequence, stage the complete
   /// set, then replace the state atomically. A pre-commit failure leaves the
   /// previous bytes and watermark unchanged.
   pub fn activate(&self, package: &Package) -> UpdateResult<()> {
      let _lock = WriterLock::acquire(&self.root)?;
      let verified = verify_package(package, &self.policy)?;
      let previous = if let Some(state) = self.read_state()? {
         // Authenticate the old generation even when the independently raised
         // floor revokes it. Never retain or select a revoked copy.
         let mut old_policy = self.policy.clone();
         old_policy.minimum_sequence = 1;
         let active = state.active.verify(&old_policy)?;
         if active.sequence() > state.high_watermark || verified.sequence() <= state.high_watermark {
            return Err("stale update sequence or invalid watermark".into());
         }
         (active.sequence() >= self.policy.minimum_sequence).then_some(state.active)
      } else { None };
      self.write_state(&State {
         schema: 1, high_watermark: verified.sequence(),
         active: StoredPackage::encode(&verified.package), previous,
      })
   }

   /// Explicitly select only the previously stored and re-authenticated copy.
   /// The watermark stays at the highest activated sequence; a rollback does
   /// not allow replay of an older manifest or repeated rollbacks.
   pub fn rollback(&self) -> UpdateResult<()> {
      let _lock = WriterLock::acquire(&self.root)?;
      let state = self.read_state()?.ok_or("no generation to roll back")?;
      let previous = state.previous.ok_or("no prior generation")?;
      let verified = previous.verify(&self.policy)?;
      if verified.sequence() >= state.high_watermark {
         return Err("invalid rollback generation".into());
      }
      // It is safe to recover from a corrupted current payload. If the
      // current package is intact, enforce that the prior sequence is older.
      if let Ok(active) = state.active.verify(&self.policy) {
         if active.sequence() > state.high_watermark || verified.sequence() >= active.sequence() {
            return Err("invalid rollback ordering".into());
         }
      }
      self.write_state(&State {
         schema: 1, high_watermark: state.high_watermark, active: previous, previous: None,
      })
   }

   fn write_state(&self, state: &State) -> UpdateResult<()> {
      let bytes = serde_json::to_vec(state).map_err(|e| format!("encode update state: {e}"))?;
      if bytes.len() > MAX_STATE { return Err("update state exceeds limit".into()); }
      atomic_replace(&self.root, &bytes)
   }
}

// Crash leftovers are never automatically unlocked: the owner must establish
// no writer is alive before removing the lock. This trades availability for
// avoiding concurrent selection or silent loss of the replay watermark.
struct WriterLock(PathBuf);
impl WriterLock {
   fn acquire(root: &Path) -> UpdateResult<Self> {
      let lock = root.join(".writer-lock");
      fs::create_dir(&lock).map_err(|e| format!("cannot acquire update writer lock: {e}"))?;
      Ok(Self(lock))
   }
}
impl Drop for WriterLock {
   fn drop(&mut self) { let _ = fs::remove_dir(&self.0); }
}

static NEXT: AtomicU64 = AtomicU64::new(0);
fn atomic_replace(root: &Path, bytes: &[u8]) -> UpdateResult<()> {
   let (temp, mut file) = loop {
      let n = NEXT.fetch_add(1, Ordering::Relaxed);
      let temp = root.join(format!(".state-{}-{n}.tmp", std::process::id()));
      let mut options = OpenOptions::new();
      options.create_new(true).write(true);
      #[cfg(unix)]
      {
         use std::os::unix::fs::OpenOptionsExt as _;
         options.mode(0o600);
      }
      match options.open(&temp) {
         Ok(file) => break (temp, file),
         Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
         Err(e) => return Err(format!("create update staging file: {e}")),
      }
   };
   let result = file.write_all(bytes).and_then(|()| file.sync_all());
   drop(file);
   if let Err(e) = result.and_then(|()| fs::rename(&temp, root.join("state.json"))) {
      let _ = fs::remove_file(&temp);
      return Err(format!("commit update state: {e}"));
   }
   // On Unix, persist the rename as well as the file data. A directory fsync
   // failure is post-commit; callers must reread state before retrying.
   #[cfg(unix)]
   File::open(root).and_then(|dir| dir.sync_all()).map_err(|e| format!("update committed, directory sync failed; reread state: {e}"))?;
   Ok(())
}


#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn failed_rename_cleans_staging_and_preserves_destination() {
      let n = NEXT.fetch_add(1, Ordering::Relaxed);
      let root = std::env::temp_dir().join(format!("update-commit-test-{}-{n}", std::process::id()));
      fs::create_dir(&root).unwrap();
      let destination = root.join("state.json");
      fs::create_dir(&destination).unwrap();
      fs::write(destination.join("existing"), b"keep").unwrap();
      assert!(atomic_replace(&root, b"new state").is_err());
      assert_eq!(fs::read(destination.join("existing")).unwrap(), b"keep");
      assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
      fs::remove_dir_all(root).unwrap();
   }
   #[cfg(windows)]
   #[test]
   fn existing_state_replacement_and_sharing_failure_are_safe() {
      use std::os::windows::fs::OpenOptionsExt as _;
      let n = NEXT.fetch_add(1, Ordering::Relaxed);
      let root = std::env::temp_dir().join(format!("update-windows-replace-{}-{n}", std::process::id()));
      fs::create_dir(&root).unwrap();
      let state = root.join("state.json");
      atomic_replace(&root, b"old").unwrap();

      // Existing readers may deny deletion/rename. The failed commit must
      // preserve the old record and remove the failed staging file.
      const FILE_SHARE_READ: u32 = 1;
      let reader = OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).open(&state).unwrap();
      assert!(atomic_replace(&root, b"new").is_err());
      assert_eq!(fs::read(&state).unwrap(), b"old");
      assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
      drop(reader);

      // The normal path must replace the existing file, not delete it first.
      atomic_replace(&root, b"new").unwrap();
      assert_eq!(fs::read(&state).unwrap(), b"new");
      assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
      fs::remove_dir_all(root).unwrap();
   }

}
