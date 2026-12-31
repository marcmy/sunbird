# Fork upstream sync (maintenance changes, 2026-12-31)

This fork uses a source-only staged sync for `sunbird-tools/sunbird@main`. It preserves all original upstream ancestry and the fork's complete `.github/` tree. Conflicting source changes are surfaced in a draft PR; resolve them explicitly rather than discarding either side. Existing conflict PRs and maintainer edits are not overwritten. Use **Create Merge Commit**, not squash or rebase, for these PRs.

Clean merges stage on `sync/validated/<base>-<upstream>`. The exact SHA must pass every required named job in the source-only CI, security and CodeQL workflows and the upstream sync tests. Skipped/failed jobs or absent workflows fail closed. The sync verifies the original merge parents, tree, protected automation paths, staged tip, and current main before a normal non-force push of that exact candidate. Branch rules still apply. Validation refs are retained for audit; cleanup can be performed separately.

The sync is deliberately inactive by default. Before activating it, review the integrated source checks and all branch protections. Set up an `upstream-sync` environment restricted to main and its environment secret `SYNC_TOKEN` (a repo-scoped token with only the necessary permissions for staging branches and conflict PRs, including workflow-file write if required by GitHub). It must trigger normal push events. The built-in `GITHUB_TOKEN` is used for checked reads and the normal main push; do not give it a ruleset bypass. Then set repository variable `SUNBIRD_UPSTREAM_SYNC_ENABLED` to `true` and test a manual sync with Actions. No cron is configured in this initial change.

No releases, deployments, installation, remote Discord/account operations, or runtime gate changes are part of this maintenance. Source-only CI must not perform them or expose repository secrets to the staging branch. Existing upstream deployment workflows are separate and should stay inactive in the fork. Device-dependent behavior requires separate review and is not proven by source checks.

Run the local Git fixtures using `python3 -m unittest discover -v -s .github/scripts -p test_upstream_sync.py`.

Fork maintenance changes are distributed under the repository's EUPL-1.2 license; original license and notices remain intact.
