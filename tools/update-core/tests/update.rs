use ed25519_dalek::{Signer, SigningKey};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
   collections::BTreeMap,
   fs,
   path::{Path, PathBuf},
   sync::atomic::{AtomicU64, Ordering},
};
use sunbird_update_core::{Package, Policy, UpdateStore, verify_package};

const SEED: [u8; 32] = [
   0x9d, 0x61, 0xb1, 0x9d, 0xef, 0xfd, 0x5a, 0x60,
   0xba, 0x84, 0x4a, 0xf4, 0x92, 0xec, 0x2c, 0xc4,
   0x44, 0x49, 0xc5, 0x69, 0x7b, 0x32, 0x69, 0x19,
   0x70, 0x3b, 0xac, 0x03, 0x1c, 0xae, 0x7f, 0x60,
];
// RFC 8032 test vector only. Never a release key.
fn key() -> SigningKey { SigningKey::from_bytes(&SEED) }
fn policy(minimum_sequence: u64) -> Policy {
   Policy::new(key().verifying_key(), "stable", "fixture-target", minimum_sequence).unwrap()
}
fn signed(sequence: u64, data: &[u8]) -> Package {
   let manifest = serde_json::to_vec(&json!({
      "schema": 1, "channel": "stable", "target": "fixture-target", "sequence": sequence,
      "version": format!("fixture-{sequence}"),
      "artifacts": [{ "name": "fixture.txt", "size": data.len(), "sha256": format!("{:x}", Sha256::digest(data)) }],
   })).unwrap();
   Package::new(manifest.clone(), key().sign(&manifest).to_bytes().to_vec(),
      BTreeMap::from([("fixture.txt".into(), data.to_vec())]))
}
fn changed(package: &Package, manifest: Vec<u8>) -> Package {
   Package::new(manifest.clone(), key().sign(&manifest).to_bytes().to_vec(), package.artifacts.clone())
}

#[test]
fn validates_signed_exact_bytes() {
   let package = signed(1, b"fixture");
   let verified = verify_package(&package, &policy(1)).unwrap();
   assert_eq!(verified.sequence(), 1);
   assert_eq!(verified.artifact("fixture.txt"), Some(b"fixture".as_slice()));
}

#[test]
fn rejects_unsigned_wrong_key_changed_manifest_and_replay() {
   let base = signed(1, b"one");
   let mut package = base.clone();
   package.signature.clear();
   assert!(verify_package(&package, &policy(1)).is_err());
   package = base.clone();
   package.signature = SigningKey::from_bytes(&[42; 32]).sign(&package.manifest).to_bytes().to_vec();
   assert!(verify_package(&package, &policy(1)).is_err());
   package = base.clone();
   package.manifest.push(b' ');
   assert!(verify_package(&package, &policy(1)).is_err());
   assert!(verify_package(&base, &policy(2)).is_err());
   let other_channel = Policy::new(key().verifying_key(), "prerelease", "fixture-target", 1).unwrap();
   assert!(verify_package(&base, &other_channel).is_err());
}

#[test]
fn rejects_payload_changes_missing_and_extra_entries() {
   let base = signed(1, b"one");
   let mut package = base.clone();
   package.artifacts.insert("fixture.txt".into(), b"two".to_vec());
   assert!(verify_package(&package, &policy(1)).is_err());
   package = base.clone();
   package.artifacts.clear();
   assert!(verify_package(&package, &policy(1)).is_err());
   package = base.clone();
   package.artifacts.insert("unexpected".into(), b"extra".to_vec());
   assert!(verify_package(&package, &policy(1)).is_err());
}

#[test]
fn rejects_signed_invalid_schema_and_unsafe_names() {
   let base = signed(1, b"one");
   let valid = String::from_utf8(base.manifest.clone()).unwrap();
   for manifest in [
      valid.replace("\"schema\":1", "\"schema\":1,\"schema\":1"),
      valid.replace("\"schema\":1", "\"schema\":1,\"unknown\":true"),
      valid.replace("fixture.txt", "../escape"),
      valid.replace("fixture.txt", "CON.txt"),
      valid.replace("fixture.txt", "file:stream"),
      valid.replace("\"sequence\":1", "\"sequence\":0"),
      valid.replace("\"size\":3", "\"size\":4"),
   ] {
      assert_ne!(manifest, valid);
      assert!(verify_package(&changed(&base, manifest.into_bytes()), &policy(1)).is_err());
   }
}

static NEXT: AtomicU64 = AtomicU64::new(0);
struct Temp(PathBuf);
impl Temp {
   fn new() -> Self {
      loop {
         let path = std::env::temp_dir().join(format!("verified-updates-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
         match fs::create_dir(&path) {
            Ok(()) => return Self(path),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => panic!("{e}"),
         }
      }
   }
   fn path(&self) -> &Path { &self.0 }
}
impl Drop for Temp { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); } }

#[test]
fn activation_rollback_preserves_persisted_high_watermark() {
   let root = Temp::new();
   let store = UpdateStore::new(root.path(), policy(1));
   store.activate(&signed(1, b"one")).unwrap();
   store.activate(&signed(2, b"two")).unwrap();
   assert_eq!(store.current().unwrap().artifact("fixture.txt"), Some(b"two".as_slice()));
   store.rollback().unwrap();
   let restarted = UpdateStore::new(root.path(), policy(1));
   assert_eq!(restarted.current().unwrap().artifact("fixture.txt"), Some(b"one".as_slice()));
   assert!(restarted.activate(&signed(2, b"replayed")).is_err());
   assert!(restarted.rollback().is_err());
   restarted.activate(&signed(3, b"three")).unwrap();
   assert_eq!(restarted.current().unwrap().sequence(), 3);
}

#[test]
fn failed_activation_never_changes_current() {
   let root = Temp::new();
   let store = UpdateStore::new(root.path(), policy(1));
   store.activate(&signed(1, b"one")).unwrap();
   let mut bad = signed(2, b"two");
   bad.artifacts.insert("fixture.txt".into(), b"bad".to_vec());
   assert!(store.activate(&bad).is_err());
   assert_eq!(store.current().unwrap().sequence(), 1);
}

fn corrupt(root: &Path, side: &str) {
   let path = root.join("state.json");
   let mut state: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
   state[side]["artifacts"]["fixture.txt"] = json!("dGFtcGVyZWQ=");
   fs::write(path, serde_json::to_vec(&state).unwrap()).unwrap();
}

#[test]
fn rejects_corrupt_previous_but_keeps_active() {
   let root = Temp::new();
   let store = UpdateStore::new(root.path(), policy(1));
   store.activate(&signed(1, b"one")).unwrap();
   store.activate(&signed(2, b"two")).unwrap();
   corrupt(root.path(), "previous");
   assert!(store.rollback().is_err());
   assert_eq!(store.current().unwrap().sequence(), 2);
}

#[test]
fn recovers_corrupt_active_only_to_verified_previous() {
   let root = Temp::new();
   let store = UpdateStore::new(root.path(), policy(1));
   store.activate(&signed(1, b"one")).unwrap();
   store.activate(&signed(2, b"two")).unwrap();
   corrupt(root.path(), "active");
   assert!(store.current().is_err());
   store.rollback().unwrap();
   assert_eq!(store.current().unwrap().sequence(), 1);
}

#[test]
fn rollback_cannot_cross_policy_floor() {
   let root = Temp::new();
   let store = UpdateStore::new(root.path(), policy(1));
   store.activate(&signed(1, b"one")).unwrap();
   store.activate(&signed(2, b"two")).unwrap();
   let restrictive = UpdateStore::new(root.path(), policy(2));
   assert!(restrictive.rollback().is_err());
   assert_eq!(restrictive.current().unwrap().sequence(), 2);
}

#[test]
fn concurrent_writer_lock_fails_closed() {
   let root = Temp::new();
   let store = UpdateStore::new(root.path(), policy(1));
   store.activate(&signed(1, b"one")).unwrap();
   fs::create_dir(root.path().join(".writer-lock")).unwrap();
   assert!(store.activate(&signed(2, b"two")).is_err());
   assert_eq!(store.current().unwrap().sequence(), 1);
}

#[test]
fn invalid_state_never_reinitializes() {
   let root = Temp::new();
   let store = UpdateStore::new(root.path(), policy(1));
   fs::write(root.path().join("state.json"), b"not json").unwrap();
   assert!(store.activate(&signed(1, b"one")).is_err());
   assert!(store.current().is_err());
   assert_eq!(fs::read(root.path().join("state.json")).unwrap(), b"not json");
}


#[test]
fn rejects_signed_wrong_target() {
   let pkg = signed(1, b"fixture");
   let policy = Policy::new(key().verifying_key(), "stable", "different-target", 1).unwrap();
   assert!(verify_package(&pkg, &policy).is_err());
}

#[test]
fn interrupted_staging_is_not_selected() {
   let root = Temp::new();
   let store = UpdateStore::new(root.path(), policy(1));
   store.activate(&signed(1, b"one")).unwrap();
   let old = fs::read(root.path().join("state.json")).unwrap();
   fs::write(root.path().join(".state-orphan.tmp"), b"partial write").unwrap();
   assert_eq!(store.current().unwrap().sequence(), 1);
   assert_eq!(fs::read(root.path().join("state.json")).unwrap(), old);
   store.activate(&signed(2, b"two")).unwrap();
   assert_eq!(store.current().unwrap().sequence(), 2);
}

#[test]
fn reject_oversized_manifest_before_parsing() {
   let pkg = signed(1, b"fixture");
   assert!(verify_package(&changed(&pkg, vec![b' '; 256 * 1024 + 1]), &policy(1)).is_err());
}

#[cfg(unix)]
#[test]
fn state_symlink_never_read_or_replaced() {
   let root = Temp::new();
   let separate = Temp::new();
   let target = separate.path().join("unrelated");
   fs::write(&target, b"unrelated bytes").unwrap();
   std::os::unix::fs::symlink(&target, root.path().join("state.json")).unwrap();
   let store = UpdateStore::new(root.path(), policy(1));
   assert!(store.activate(&signed(1, b"one")).is_err());
   assert!(store.current().is_err());
   assert_eq!(fs::read(target).unwrap(), b"unrelated bytes");
}

#[test]
fn new_policy_floor_can_replace_revoked_generation_without_retaining_it() {
   let root = Temp::new();
   let old = UpdateStore::new(root.path(), policy(1));
   old.activate(&signed(1, b"old")).unwrap();
   let updated_policy = UpdateStore::new(root.path(), policy(2));
   assert!(updated_policy.current().is_err());
   updated_policy.activate(&signed(2, b"new")).unwrap();
   assert_eq!(updated_policy.current().unwrap().sequence(), 2);
   assert!(updated_policy.rollback().is_err());
}
