# Windows frame pacing Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** add opt-in 60/30 FPS UI pacing, leaving upstream defaults intact.
**Architecture:** separate pure policy and Windows adapter, startup-only hooks, two persisted switches. No loader release, access-control changes or live client execution.
**Tech Stack:** Rust 2024, Win32 system compositor APIs, Sunbird's Inline hook and GPUI settings.
**Spec:** docs/superpowers/specs/2026-12-30-windows-frame-pacing-design.md

## Constraints and review focus
- Unknown focus and non-VSyncProvider calls must pass through; finite/event-bearing waits and unsuccessful results must pass through.
- Off means no hooks; malformed config defaults to off; safe/recovery starts skip the hooks.
- The adapter calls the original exactly once; only bounded delay after eligible successful waits, no altered status or wait parameters. No dependencies added.
- Tests cover first-frame freshness, rate transitions, 60 to 240 Hz scenarios, invalid/unknown states, and disabled defaults.

## Steps
- [x] Add failing dependency-free policy tests (rate selection, bounded delay, pure-clock simulation).
- [x] Implement `frame_pacing/policy.rs` and run it with `rustc --test`.
- [x] Integrate x64 Windows adapter using existing startup hook, safe recovery preflight, config switches and native settings UI, test persisted config and compile target.
- [ ] Run rustfmt/diff checks and source-only Windows compile/test check; report limitations honestly, no release/build install.
