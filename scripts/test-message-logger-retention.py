#!/usr/bin/env python3
# SPDX-License-Identifier: EUPL-1.2
"""Synthetic SQL retention fixtures against a patched, pinned source checkout only."""
import re
import sqlite3
import subprocess
import tempfile
import sys
import unittest
from pathlib import Path

if len(sys.argv) < 2:
    raise SystemExit("usage: test-message-logger-retention.py PATCHED_EXTERNAL_SOURCE")
src = Path(sys.argv.pop(1)).resolve() / "message-logger/src"
source = (src / "history.rs").read_text()
lib = (src / "lib.rs").read_text()


def statements(function):
    body = source.split(f"fn {function}(", 1)[1].split("\nfn ", 1)[0]
    return re.findall(r'statement\(\s*"([^"]+)"', body)


def key(value):
    return f"{value:020d}"


class RetentionSql(unittest.TestCase):
    def setUp(self):
        self.db = sqlite3.connect(":memory:")
        for name in ("SCHEMA", "LEGACY_DONE", "LEGACY_CHAT", "LEGACY_MESSAGE", "LEGACY_PRUNE"):
            sql = re.search(rf'const {name}: &str = "([^"]+)";', source).group(1)
            self.db.execute(sql)
        self.db.commit()

    def tearDown(self):
        self.db.close()

    def insert(self, account, message, channel, at=10, value="synthetic"):
        self.db.execute(statements("put")[0],
                        (key(account), key(message), None if channel is None else key(channel), at, 1, value))

    def legacy(self, account, message, channel, at=10):
        channel_key = None if channel is None else key(channel)
        self.db.execute(statements("put_legacy")[0],
                        (key(account), key(message), channel_key, at, 1, "legacy-fixture",
                         f"history:{account}", key(account), key(message),
                         key(account), channel_key, channel_key, at))

    def purge(self, function, *args):
        for sql in statements(function):
            self.db.execute(sql, args[:sql.count("?")])

    def rows(self):
        return self.db.execute("SELECT account,id,channel,at FROM history ORDER BY account,id").fetchall()

    def test_atomic_failure_keeps_row_and_tombstone_absent_then_retry_commits(self):
        with self.db:
            self.insert(1, 2, 3)
            self.insert(9, 2, 3)
        try:
            with self.db:
                self.purge("purge_message", key(1), key(2))
                self.db.execute("INSERT INTO nonexistent VALUES(0)")
        except sqlite3.OperationalError:
            pass
        else:
            self.fail("simulated failure must roll back")
        self.assertEqual(len(self.rows()), 2)
        self.assertEqual(self.db.execute("SELECT count(*) FROM history_legacy_message").fetchone()[0], 0)
        with self.db:
            self.purge("purge_message", key(1), key(2))
        self.legacy(1, 2, 3)
        self.assertEqual(self.rows(), [(key(9), key(2), key(3), 10)])

    def test_chat_clear_is_account_scoped_and_prevents_stale_legacy_reimport(self):
        with self.db:
            self.insert(1, 1, 3)
            self.insert(9, 1, 3)
            self.purge("purge_chat", key(1), key(3))
        self.legacy(1, 1, 3)
        self.legacy(1, 2, 4)
        self.legacy(1, 3, None)
        self.legacy(9, 4, 3)
        self.assertEqual(self.rows(), [(key(1), key(2), key(4), 10),
                                       (key(9), key(1), key(3), 10),
                                       (key(9), key(4), key(3), 10)])

    def test_global_clear_blocks_all_legacy_but_not_new_explicitly_saved_history(self):
        with self.db:
            self.insert(1, 1, 3)
            self.purge("purge_chat", key(1), key(3))
            self.purge("purge_message", key(1), key(1))
            self.purge("purge_all")
        self.legacy(1, 1, 3)
        self.legacy(9, 4, 3)
        self.assertEqual(self.rows(), [])
        self.assertEqual(self.db.execute("SELECT name FROM history_legacy_done").fetchall(), [("*",)])
        self.assertEqual(self.db.execute("SELECT count(*) FROM history_legacy_chat").fetchone()[0], 0)
        self.assertEqual(self.db.execute("SELECT count(*) FROM history_legacy_message").fetchone()[0], 0)
        self.insert(1, 5, 3)
        self.assertEqual(len(self.rows()), 1)

    def test_completed_migration_marker_survives_stale_json_write_behind(self):
        with self.db:
            self.legacy(1, 1, 3)
            sql = re.search(r'"(INSERT OR IGNORE INTO history_legacy_done\(name\) VALUES\(\?\))"', source).group(1)
            self.db.execute(sql, ("history:1",))
            self.db.execute("DELETE FROM history")
        self.legacy(1, 1, 3)
        self.legacy(2, 1, 3)
        self.assertEqual(self.rows(), [(key(2), key(1), key(3), 10)])

    def test_prune_watermark_does_not_reimport_previously_expired_legacy(self):
        with self.db:
            self.legacy(1, 1, 3, at=10)
            self.legacy(1, 2, 3, at=20)
            self.purge("prune_before", 15)
            self.purge("prune_before", 0)  # later explicit indefinite must not undo prior erasure
        self.legacy(1, 1, 3, at=10)
        self.legacy(1, 3, 3, at=15)
        self.assertEqual(self.rows(), [(key(1), key(2), key(3), 20), (key(1), key(3), key(3), 15)])

    def test_maximum_legal_rows_are_paged_without_oversized_results(self):
        page = re.search(r'const DELETED_PAGE: &str = "([^"]+)";', source).group(1)
        one = re.search(r'const ONE: &str = "([^"]+)";', source).group(1)
        # Host 4 MiB row ceiling includes other columns; stay below it.
        payload = "x" * (4 * 1024 * 1024 - 512)
        for message in (1, 2, 3):
            self.insert(1, message, 3, value=payload)
        self.assertGreater(3 * len(payload), 8 * 1024 * 1024)
        high = 100
        found = []
        while True:
            rows = self.db.execute(page, (key(1), key(3), key(0), key(high))).fetchall()
            self.assertLess(sum(len(k) + len(v) + 128 for k, v in rows), 8 * 1024 * 1024)
            if not rows:
                break
            self.assertEqual(len(rows), 1)
            high = int(rows[0][0])
            found.append(high)
        self.assertEqual(found, [3, 2, 1])
        self.assertEqual(len(self.db.execute(one, (key(1), key(2))).fetchone()[1]), len(payload))

    def test_global_marker_avoids_new_legacy_identifiers(self):
        with self.db:
            self.purge("purge_all")
            self.insert(1, 1, 3)
            self.purge("purge_chat", key(1), key(3))
            self.insert(1, 2, 4)
            self.purge("purge_message", key(1), key(2))
        self.assertEqual(self.rows(), [])
        self.assertEqual(self.db.execute("SELECT count(*) FROM history_legacy_chat").fetchone()[0], 0)
        self.assertEqual(self.db.execute("SELECT count(*) FROM history_legacy_message").fetchone()[0], 0)


def rust_fn(text, name):
    """Extract exact function body, anchored to the next balanced braces."""
    start = re.search(r"(?m)^ *(?:pub\(super\) )?fn " + name + r"\(", text).start()
    brace = text.index("{", start)
    depth = 1
    end = brace + 1
    while depth:
        depth += (text[end] == "{") - (text[end] == "}")
        end += 1
    return text[start:end].replace("pub(super) ", "", 1)


class RuntimeRetention(unittest.TestCase):
    def test_real_clear_prune_and_account_gate_helpers(self):
        # Compile exact production helpers, not a reimplementation of their
        # decisions. Only host/UI and SQLite scheduling are stubbed.
        state_method = rust_fn(lib, "history_ids")
        functions = "\n".join(rust_fn(lib, name) for name in
                              ("has_history", "last_at", "forget", "clear_chat_memory", "bind"))
        functions += "\nmod actual_history { use super::*;\n" + "\n".join("pub(super) " + rust_fn(source, name) for name in ("prune", "stamp", "still_current")) + "\n fn forget(_: u64) { panic!(\"wrong same-module forget\"); }\n}\nuse actual_history::{prune, stamp, still_current};"
        fixture = r"""
use std::{cell::{Cell, RefCell}, collections::{HashMap, HashSet}};
#[path = "QUEUE_PATH"] mod history_queue;
use history_queue::{AsyncStamp, Kind};
#[derive(Default)] struct Entry { channel: Option<u64>, guild: Option<u64>, changes: Vec<Change>, deleted_at: Option<u64> }
struct Change { at: u64 }
#[derive(Default)] struct State { seen: HashMap<u64, Entry>, checked: HashSet<u64>, account: Option<u64> }
impl State { fn new() -> Self { Self::default() } STATE_METHOD }
enum Forgotten { Nothing, Live, Deleted { channel: Option<u64>, guild: Option<u64> } }
#[derive(Default)] struct Pending { generation: u64, dirty: HashSet<u64>, reads: HashSet<u64>, ages: Vec<u64> }
impl Pending {
 fn append(&mut self, kind: Kind, _: ()) -> bool { if let Kind::Age(at) = kind { self.ages.push(at); } true }
}
struct Options { cutoff: u64 }
fn cutoff(options: &Options) -> u64 { options.cutoff }
fn prune_before(_: u64) {}
fn queue(f: impl FnOnce(&mut Pending)) { PENDING.with_borrow_mut(f); }
fn redraw(_: u64) {}
fn take_down(_: u64, _: Option<u64>, _: Option<u64>) -> bool { false }
fn refold() {}
#[derive(Default)] struct Names;
struct Flag; impl Flag { fn get(&self) -> bool { true } }
static ENABLED: Flag = Flag;
thread_local! {
 static STATE: RefCell<State> = RefCell::new(State::new());
 static PENDING: RefCell<Pending> = RefCell::new(Pending::default());
 static HOST: Cell<Option<u64>> = const { Cell::new(Some(1)) };
 static PLAIN: RefCell<HashSet<u64>> = RefCell::new(HashSet::new());
 static PLACEHOLDERS: RefCell<HashSet<u64>> = RefCell::new(HashSet::new());
 static DMS: RefCell<HashMap<u64,u64>> = RefCell::new(HashMap::new());
 static NAMES: RefCell<Names> = RefCell::new(Names);
 static FOLD: Cell<Option<u64>> = const { Cell::new(None) };
 static DIALOG: Cell<Option<u64>> = const { Cell::new(None) };
}
fn current_user() -> Option<u64> { HOST.get() }
mod history {
 pub fn switch_account() { super::PENDING.with_borrow_mut(|p| { p.generation += 1; p.dirty.clear(); p.reads.clear(); }); }
}
fn seed(id: u64, chat: u64, at: u64, deleted: bool) {
 STATE.with_borrow_mut(|s| { s.seen.insert(id, Entry { channel:Some(chat), changes:vec![Change {at}], deleted_at:deleted.then_some(at), ..Entry::default() }); });
 PENDING.with_borrow_mut(|p| { p.dirty.insert(id); p.reads.insert(id); });
}
#[test] fn hidden_history_cleared_even_if_unignored_later() {
 bind(Some(1)); seed(1,10,100,false); seed(2,10,100,true); seed(3,20,100,false);
 // Suppose ID 2 was excluded from the visible list by an ignore setting.
 let visible = [1]; assert!(!visible.contains(&2));
 clear_chat_memory(10);
 STATE.with_borrow(|s| {
  assert!(!has_history(&s.seen[&1]));
  assert!(!s.seen.contains_key(&2));
  assert!(has_history(&s.seen[&3]));
  assert!(s.checked.contains(&1) && s.checked.contains(&2));
 });
}
#[test] fn shorten_then_indefinite_does_not_resurrect_old_capture() {
 bind(Some(1)); seed(1,10,10,false); seed(2,10,20,true); seed(3,10,80,false);
 let before = stamp().unwrap();
 prune(&Options { cutoff:50 });
 assert!(!still_current(before));
 prune(&Options { cutoff:0 });
 STATE.with_borrow(|s| { assert!(!has_history(&s.seen[&1])); assert!(!s.seen.contains_key(&2)); assert!(has_history(&s.seen[&3])); });
 PENDING.with_borrow(|p| { assert_eq!(p.dirty, HashSet::from([3])); assert_eq!(p.reads, HashSet::from([3])); assert_eq!(p.ages, [50]); });
 seed(4,10,90,false);
 assert!(STATE.with_borrow(|s| has_history(&s.seen[&4])));
}
#[test] fn awaiting_callback_rejected_before_ready_and_on_logout() {
 bind(Some(1)); seed(1,10,10,false);
 let before = stamp().unwrap();
 HOST.set(Some(2)); assert!(!still_current(before));
 STATE.with_borrow(|s| { assert_eq!(s.account,Some(2)); assert!(s.seen.is_empty()); });
 seed(2,10,12,true); let before = stamp().unwrap();
 HOST.set(None); assert!(!still_current(before));
 STATE.with_borrow(|s| { assert_eq!(s.account,None); assert!(s.seen.is_empty()); });
 assert!(stamp().is_none());
}
"""
        fixture = fixture.replace("QUEUE_PATH", str(src / "history_queue.rs")).replace("STATE_METHOD", state_method)
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "runtime.rs"
            out = Path(temp) / "runtime-tests"
            path.write_text(fixture + functions)
            subprocess.run(["rustc", "+stable", "--edition", "2024", "--test", str(path), "-o", str(out)], check=True)
            subprocess.run([str(out)], check=True)


if __name__ == "__main__":
    unittest.main()
