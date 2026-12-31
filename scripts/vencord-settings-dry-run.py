#!/usr/bin/env python3
# SPDX-License-Identifier: EUPL-1.2
"""Review-only conversion of an explicitly supplied, sanitized Vencord plugin snapshot.

It does not discover, import, install, enable or modify anything. Its output is
deliberately NOT the Sunbird plugin-list import format.
"""

import argparse
import json
import os
import stat
import sys
from pathlib import Path

MAX_BYTES = 1 << 20
SCHEMA = "sunbird-vencord-settings-dry-run/v1"


class InvalidInput(ValueError):
    pass


def unique_object(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise InvalidInput("duplicate key")
        result[key] = value
    return result


def reject_nonfinite(_value):
    raise InvalidInput("non-finite number")


def load_snapshot(path):
    # An explicit regular file only, not a directory, pipe or symlink. Neither
    # the path nor parser errors (which may contain input text) are reported.
    if not stat.S_ISREG(path.lstat().st_mode):
        raise InvalidInput("not a regular file")
    # Recheck the opened descriptor. O_NOFOLLOW / O_NONBLOCK also avoid
    # following a raced symlink or blocking on a raced FIFO where supported.
    flags = os.O_RDONLY | getattr(os, "O_BINARY", 0)
    flags |= getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_NONBLOCK", 0)
    with os.fdopen(os.open(path, flags), "rb") as source:
        info = os.fstat(source.fileno())
        if not stat.S_ISREG(info.st_mode) or info.st_size > MAX_BYTES:
            raise InvalidInput("not a bounded regular file")
        raw = source.read(MAX_BYTES + 1)
    if len(raw) > MAX_BYTES:
        raise InvalidInput("snapshot too large")
    return json.loads(
        raw.decode("utf-8-sig"),
        object_pairs_hook=unique_object,
        parse_constant=reject_nonfinite,
    )


# These rules are intentionally static and explicitly inspect only approved
# primitive-valued preferences. Unknown keys and values are never copied.
FOLDER_FIELDS = {
    "sidebar": ("sidebar", True),
    "closeAllFolders": ("closeAllFolders", False),
    "closeAllHomeButton": ("closeAllHomeButton", False),
    "closeOthers": ("closeOthers", False),
    "closeServerFolder": ("closeServerFolder", False),
    "forceOpen": ("forceOpen", False),
}
RULE_FIELDS = {
    "NoF1": {},
    "AlwaysExpandRoles": {},
    "CharacterCounter": {},
    "NoPendingCount": {
        "hideFriendRequestsCount": ("friendRequests", True),
        "hideMessageRequestsCount": ("messageRequests", True),
    },
    "NotificationVolume": {"notificationVolume": ("volume", 100)},
    "NoTypingAnimation": {},
    "BetterFolders": FOLDER_FIELDS,
    "PlainFolderIcon": {},
}


def value_matches(value, default):
    if type(default) is bool:
        return type(value) is bool
    # Actual JSON numbers only. bool is an int subclass in Python.
    return type(value) in (int, float) and 0 <= value <= 100


def convert(snapshot):
    if not isinstance(snapshot, dict) or not isinstance(snapshot.get("plugins"), dict):
        raise InvalidInput("expected a plugin snapshot")

    plugins = snapshot["plugins"]
    diagnostics = {
        "unsupported_plugins": 0,
        "disabled_plugins": 0,
        "invalid_plugin_records": 0,
        "unsupported_settings": 0,
        "invalid_settings": 0,
        "ignored_root_fields": len(snapshot) - 1,
    }
    active = {}
    invalid = set()

    # Iterate the input names for a count, but never echo arbitrary names.
    diagnostics["unsupported_plugins"] = sum(
        name not in RULE_FIELDS for name in plugins
    )

    for source, fields in RULE_FIELDS.items():
        if source not in plugins:
            continue
        entry = plugins[source]
        if not isinstance(entry, dict) or type(entry.get("enabled")) is not bool:
            diagnostics["invalid_plugin_records"] += 1
            invalid.add(source)
            continue
        if not entry["enabled"]:
            diagnostics["disabled_plugins"] += 1
            continue

        diagnostics["unsupported_settings"] += sum(
            key != "enabled" and key not in fields for key in entry
        )
        mapped = {}
        for source_key, (target_key, default) in fields.items():
            value = entry.get(source_key, default)
            if not value_matches(value, default):
                diagnostics["invalid_settings"] += 1
                invalid.add(source)
                continue
            mapped[target_key] = value
        if source not in invalid:
            active[source] = mapped

    proposals = []

    def propose(target, sources, settings, platform, notes):
        proposals.append({
            "target_plugin": target,
            "source_plugins": sources,
            "suggested_enabled": True,
            "suggested_settings": settings,
            "platform": platform,
            "notes": notes,
        })

    direct = (
        ("NoF1", "no-f1", "desktop", "Disables the F1 help shortcut."),
        ("AlwaysExpandRoles", "always-expand-roles", "desktop",
         "Expands roles in profile popouts."),
        ("CharacterCounter", "character-counter", "windows/linux/macos x86-64",
         "Partial: enables the counter, not Vencord's selection count or color effects."),
        ("NoPendingCount", "no-pending-count", "desktop",
         "Friend and message request badge settings only; other badge behavior is not migrated."),
        ("NotificationVolume", "notification-volume", "desktop",
         "0–100 percent app-sound volume; Sunbird rounds to the nearest integer percent."),
    )
    for source, target, platform, notes in direct:
        if source in active:
            propose(target, [source], active[source], platform, notes)

    if "NoTypingAnimation" in active:
        propose("no-animations", ["NoTypingAnimation"], {
            "typingDots": True,
            "messageFade": False,
        }, "windows x86-64 only",
            "Only typing animation is requested; message fade is explicitly left on.")

    folder_sources = [source for source in ("BetterFolders", "PlainFolderIcon") if source in active]
    # A malformed alias could represent an ambiguous source setting. Do not
    # propose a replacement target until the input is corrected.
    if folder_sources and not invalid.intersection(("BetterFolders", "PlainFolderIcon")):
        settings = active.get("BetterFolders", {
            target: False for target, _default in FOLDER_FIELDS.values()
        }).copy()
        settings["plainFolderIcons"] = "PlainFolderIcon" in active
        propose("better-folders", folder_sources, settings, "desktop",
            "Partial: six folder switches and plain collapsed icons only. "
            "Sidebar animation, icon display modes and custom images are not migrated.")

    return {
        "schema": SCHEMA,
        "dry_run": True,
        "importable": False,
        "destination_unchanged": True,
        "proposals": proposals,
        "diagnostics": diagnostics,
        "review": (
            "Manual review only. No destination state was read. "
            "Check installed plugin versions, platform support and current settings "
            "before choosing which changes to make. Disabled or absent source plugins "
            "do not propose disabling a destination plugin."
        ),
    }


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dry-run", action="store_true", required=True)
    parser.add_argument("--input", required=True, type=Path,
                        help="Explicit sanitized JSON plugin snapshot")
    args = parser.parse_args(argv)
    try:
        report = convert(load_snapshot(args.input))
    except (OSError, UnicodeError, ValueError, RecursionError):
        print("Invalid or unreadable sanitized plugin snapshot; nothing changed.", file=sys.stderr)
        return 2
    # stdout is the only output. No source or destination file is written.
    print(json.dumps(report, ensure_ascii=True, indent=2, allow_nan=False))
    return 0


if __name__ == "__main__":
    sys.exit(main())
