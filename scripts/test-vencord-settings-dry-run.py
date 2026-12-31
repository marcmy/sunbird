#!/usr/bin/env python3
# SPDX-License-Identifier: EUPL-1.2
"""Synthetic fixtures only; never accesses an actual client configuration."""

import importlib.util
import json
import os
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).with_name("vencord-settings-dry-run.py")
spec = importlib.util.spec_from_file_location("migration", SCRIPT)
migration = importlib.util.module_from_spec(spec)
spec.loader.exec_module(migration)


def report(plugins, **extra):
    return migration.convert({"plugins": plugins, **extra})


def by_target(result):
    return {row["target_plugin"]: row for row in result["proposals"]}


class ConverterTests(unittest.TestCase):
    def test_true_false_and_zero_are_preserved(self):
        result = report({
            "NoPendingCount": {"enabled": True, "hideFriendRequestsCount": False,
                               "hideMessageRequestsCount": True},
            "NotificationVolume": {"enabled": True, "notificationVolume": 0},
            "NoF1": {"enabled": False},
        })
        rows = by_target(result)
        self.assertEqual(rows["no-pending-count"]["suggested_settings"],
                         {"friendRequests": False, "messageRequests": True})
        self.assertEqual(rows["notification-volume"]["suggested_settings"], {"volume": 0})
        self.assertNotIn("no-f1", rows)
        self.assertEqual(result["diagnostics"]["disabled_plugins"], 1)

    def test_partial_defaults_only_known_preferences(self):
        rows = by_target(report({"NoPendingCount": {"enabled": True},
                                 "NotificationVolume": {"enabled": True}}))
        self.assertEqual(rows["no-pending-count"]["suggested_settings"],
                         {"friendRequests": True, "messageRequests": True})
        self.assertEqual(rows["notification-volume"]["suggested_settings"], {"volume": 100})

    def test_numeric_range_and_strict_types(self):
        for value in (True, False, "20", -1, 101, float("nan"), float("inf"), None, [10]):
            with self.subTest(value=value):
                result = report({"NotificationVolume": {"enabled": True, "notificationVolume": value}})
                self.assertEqual(result["proposals"], [])
                self.assertEqual(result["diagnostics"]["invalid_settings"], 1)
        self.assertEqual(by_target(report({"NotificationVolume": {
            "enabled": True, "notificationVolume": 12.5}}))["notification-volume"]["suggested_settings"],
            {"volume": 12.5})

    def test_plain_folder_alone_never_enables_sidebar_or_other_folder_tweaks(self):
        row = by_target(report({"PlainFolderIcon": {"enabled": True}}))["better-folders"]
        self.assertEqual(row["source_plugins"], ["PlainFolderIcon"])
        self.assertEqual(row["suggested_settings"], {
            "sidebar": False,
            "closeAllFolders": False, "closeAllHomeButton": False,
            "closeOthers": False, "closeServerFolder": False,
            "forceOpen": False, "plainFolderIcons": True,
        })

    def test_folder_aliases_coalesce_preserve_false_and_do_not_copy_private_settings(self):
        result = report({"BetterFolders": {
            "enabled": True, "sidebar": False, "forceOpen": True,
            "customIconUrl": "synthetic-private-url", "folder-123456": "synthetic-id",
        }, "PlainFolderIcon": {"enabled": True}})
        row = by_target(result)["better-folders"]
        self.assertEqual(row["source_plugins"], ["BetterFolders", "PlainFolderIcon"])
        self.assertFalse(row["suggested_settings"]["sidebar"])
        self.assertTrue(row["suggested_settings"]["forceOpen"])
        self.assertTrue(row["suggested_settings"]["plainFolderIcons"])
        self.assertEqual(result["diagnostics"]["unsupported_settings"], 2)
        self.assertNotIn("synthetic-private-url", json.dumps(result))

    def test_ambiguous_target_alias_does_not_make_a_proposal(self):
        result = report({"BetterFolders": {"enabled": True, "sidebar": "true"},
                         "PlainFolderIcon": {"enabled": True}})
        self.assertEqual(result["proposals"], [])
        self.assertEqual(result["diagnostics"]["invalid_settings"], 1)

    def test_typing_dots_alone_leaves_message_fade_on(self):
        row = by_target(report({"NoTypingAnimation": {"enabled": True}}))["no-animations"]
        self.assertEqual(row["suggested_settings"], {"typingDots": True, "messageFade": False})
        self.assertEqual(row["platform"], "windows x86-64 only")

    def test_secrets_and_unknown_names_values_never_emitted(self):
        result = report({
            "FakeNitro": {"enabled": True, "token": "synthetic-token-alpha"},
            "synthetic-sensitive-plugin": {"enabled": True, "userId": "synthetic-user"},
            "BetterFolders": {"enabled": True, "sidebar": True, "secret": "synthetic-secret"},
            "NoPendingCount": {"enabled": True, "hidePremiumOffersCount": True},
        }, cloud={"url": "synthetic-cloud-url"}, token="synthetic-root-token")
        text = json.dumps(result)
        for value in ("FakeNitro", "synthetic-", "hidePremiumOffersCount", "cloud", "secret"):
            self.assertNotIn(value, text)
        self.assertEqual(result["diagnostics"]["unsupported_plugins"], 2)
        self.assertEqual(result["diagnostics"]["unsupported_settings"], 2)
        self.assertEqual(result["diagnostics"]["ignored_root_fields"], 2)

    def test_malformed_records_are_not_coerced(self):
        result = report({"NoF1": {"enabled": 1}, "AlwaysExpandRoles": [],
                         "CharacterCounter": {"enabled": "true"}})
        self.assertEqual(result["proposals"], [])
        self.assertEqual(result["diagnostics"]["invalid_plugin_records"], 3)

    def test_review_report_is_deliberately_not_native_import_format(self):
        result = report({"NoF1": {"enabled": True}})
        self.assertNotIn("sunbird", result)
        self.assertNotIn("plugins", result)
        self.assertTrue(result["dry_run"])
        self.assertFalse(result["importable"])
        self.assertTrue(result["destination_unchanged"])

    def test_proposed_setting_keys_exist_in_checked_in_target_schema(self):
        # Repository source only; catches accidental allowlist drift if a target
        # plugin setting is renamed or removed. No runtime config is opened.
        rows = by_target(report({source: {"enabled": True} for source in migration.RULE_FIELDS}))
        root = SCRIPT.parent.parent
        for target, row in rows.items():
            schema = (root / "plugins" / target / "src" / "lib.rs").read_text()
            declared = set(re.findall(r'key\s*=\s*"([^"]+)"', schema))
            self.assertLessEqual(set(row["suggested_settings"]), declared)

    def test_wrong_root_shape_fails(self):
        for snapshot in ([], {}, {"plugins": []}, {"plugins": None}):
            with self.assertRaises(migration.InvalidInput):
                migration.convert(snapshot)


class CliTests(unittest.TestCase):
    def invoke(self, *args):
        return subprocess.run([sys.executable, str(SCRIPT), *args],
                              text=True, capture_output=True, check=False)

    def test_requires_explicit_dry_run_and_file_and_never_writes(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "synthetic.json"
            original = b'{"plugins":{"NoF1":{"enabled":true}}}'
            path.write_bytes(original)
            self.assertNotEqual(self.invoke("--input", str(path)).returncode, 0)
            self.assertNotEqual(self.invoke("--dry-run").returncode, 0)
            result = self.invoke("--dry-run", "--input", str(path))
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(path.read_bytes(), original)
            self.assertEqual(list(Path(temp).iterdir()), [path])
            self.assertEqual(by_target(json.loads(result.stdout))["no-f1"]["suggested_settings"], {})

    def test_invalid_json_duplicate_nonfinite_and_oversize_are_generic_errors(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "synthetic.json"
            for payload in (b'{"plugins":{"NoF1":{"enabled":true,"enabled":false}}}',
                            b'{"plugins":{"Other":{"x":NaN}}}',
                            b'{"sensitive-fixture":', b" " * (migration.MAX_BYTES + 1)):
                path.write_bytes(payload)
                result = self.invoke("--dry-run", "--input", str(path))
                self.assertEqual(result.returncode, 2)
                self.assertEqual(result.stdout, "")
                self.assertNotIn("sensitive-fixture", result.stderr)
                self.assertNotIn(str(path), result.stderr)

    @unittest.skipUnless(hasattr(os, "symlink"), "symlink unavailable")
    def test_symlink_input_refused(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "synthetic.json"
            path.write_text('{"plugins":{}}')
            link = Path(temp) / "alias.json"
            try:
                link.symlink_to(path)
            except OSError:
                self.skipTest("symlink creation unavailable")
            result = self.invoke("--dry-run", "--input", str(link))
            self.assertEqual(result.returncode, 2)
            self.assertEqual(result.stdout, "")


if __name__ == "__main__":
    unittest.main()
