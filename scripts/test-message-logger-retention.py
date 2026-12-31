#!/usr/bin/env python3
# SPDX-License-Identifier: EUPL-1.2
"""Synthetic SQL retention fixtures against a patched, pinned source checkout only."""
import re
import sqlite3
import sys
import unittest
from pathlib import Path

if len(sys.argv) < 2:
    raise SystemExit("usage: test-message-logger-retention.py PATCHED_EXTERNAL_SOURCE")
source = (Path(sys.argv.pop(1)) / "message-logger/src/history.rs").read_text()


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


if __name__ == "__main__":
    unittest.main()
