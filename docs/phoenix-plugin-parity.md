# Vencord replacement: semantic gaps and settings review

**Baseline:** Sunbird main `5e3ed46de1c861d12a51b574d813636253a887bf`;
[Marc's Vencord custom-plugins tree](https://github.com/marcmy/Vencord/tree/c3a03b220419def97cdbbe33dcf544fb8e8c061d/src/plugins);
[official external Sunbird plugins](https://github.com/sunbird-tools/plugins/tree/de26ecf0de40989fa6ca09ee666e1562674d29d0);
[Velacord feature catalog](https://github.com/xMitzux/velacord/tree/388c0b1762fd1d482cb493085f0d8383276f1d56/plugins).
This matrix prioritizes useful supported behavior, not raw name counts. In the earlier
inventory, 61 of Vencord's 175 plugin directories matched normalized names in
Sunbird's 101 in-tree and 14 external directories. Similar names do not prove parity.
The two QoL drafts (#16, #17) add four plugins and remain separate from main here.

## P0: Marc's priorities — runtime API work first

| Vencord feature | Existing Sunbird behavior | Exact remaining gap / next safe gate |
| --- | --- | --- |
| FavoriteEmojiFirst | None; SDK permits adding custom autocomplete rows, not sorting native ones | Original feature prioritizes favorites in native **emoji autocomplete**. `wit/ui.wit add-completions` inserts plugin-owned rows, but does not expose user's favorites or reorder Discord's existing eligible results. `wit/messages.wit hook-emoji-picks` is mobile pick interception, not autocomplete ordering, and desktop lacks that hook. Add a display-only native favorites-first ordering interface preserving availability, entitlement and native search relevance. Test duplicate favorites, unknown emoji, empty/fuzzy searches and keyboard selection. |
| OnePingPerChannel | one-ping-per-dm (private channels; Windows x86-64); `sunbird_sdk::silence_alert(id)` suppresses a specific alert | `wit/gateway.wit Payload` has no receiving-account identifier, and no pre-alert account-scoped oldest-unread, notification eligibility, or focused-channel decision query. Desktop can run multiple accounts. Need native read-state/alert context with account and guild channel identity; compare first actual eligible ping, cooldown, explicit mention cases, ack/delete races and focused channel behavior. Never suppress an alert from another account or a DM. Preserve default alert behavior if context is uncertain. |
| BetterChatCopy | Draft #16 copies up to 100 same-channel nearby messages with one permission-scoped GET | Add editable preview using `ui.open-page`/nodes, bounded explicit pagination, and contextual replies/mention resolution limited to data the requesting account can already see. Selection-copy cleanup needs a native text-selection surface; currently not provided. No cross-channel reconstruction or background collection. |

## P1: buildable improvements / partial ports

| Feature | SDK surface / existing equivalent | Recommended scope |
| --- | --- | --- |
| VoiceDownload | `entities::Message.flags`, attachment URL, `ui.add-message-action`, `ui.open-url` | Explicit action on an already visible voice message, opens original validated attachment URL as Vencord does. No automatic download or background fetching; no voice recording or transformation. Test nonvoice/no attachment, cancellation and URL validity. |
| MessageClickActions | Existing `taptap` already supports double-tap reply/edit and modifiers; `ui.add-double-tap-with-modifier`, `ui.start-gesture` | Use existing plugin, compare modifier and own-message behavior; do not duplicate. Vencord additionally offers Backspace+click immediate delete. Do not add automatic destructive behavior in a parity batch. |
| ImageLink | Existing `show-image-links` renders original image URLs when only embedded image/GIF link content is displayed | Verify single link/attachments/multiple links match desired behavior before any extension; different exact layout than Vencord is not a missing feature. |
| BetterChatCopy + timestamp/code/file link utilities | Draft #16 and #17 implement clipboard actions; both off by default | Complete pinned fixture harness and CodeQL gates before integration. No additional runtime APIs needed for existing narrow functionality. |
| PlainFolderIcon | `better-folders.plainFolderIcons` already does collapsed-folder presentation | Use setting, avoid duplicate plugin. Disable folder sidebar/other changes when the source user only enabled PlainFolderIcon. |
| NoTypingAnimation | `no-animations.typingDots` stores the exact Windows x64 native tweak | Use existing setting; explicitly leave message fade unchanged if source only requests typing animation. |
| DontRoundMyTimestamps | Existing custom-timestamps accepts local display formats including seconds | Compare exact displayed date/tooltip; migrate only deliberate fixed presets, not arbitrary custom timestamp text. |
| ReadAllNotificationsButton / VcDoubleClick | Existing read-all / double-click-voice-channel | Reuse native equivalents rather than duplicate. Account-mutating mark-read behavior is outside this dry-run allowlist. |
| NoReplyMention | Existing no-reply-mention | Prefer its native reply toggle; compare fallback behavior on unsupported surfaces separately. No request-rewriting plugin is mapped by the review tool. |
| CharacterCounter / CallTimer / NoPendingCount | Existing plugins offer core counter, timer and two badge controls | Partial parity: Vencord selection count/colors, per-user voice hover timers/alternate formatting, and other badge controls are not equivalent. Review before extending. |
| ServerInfo / PlatformIndicators / MentionAvatars / ShowAllMessageButtons | Official external server-details, platform-indicators, mention-avatars and show-all-message-buttons | Reuse the official catalog once exact installed features and supported platforms are checked. Avoid porting duplicate behavior or accessing unavailable server data. |

## P2: worthwhile, but narrow native UI surfaces or data contracts missing

| Feature | Exact blocker / safe direction |
| --- | --- |
| QuickReply | `ui.add-shortcut` and `start-gesture` exist for already-drawn message ids, but no enumerator of the visible/current thread's message order or selected reply/edit anchor. Need native visible list and selection; do not use broad SQL or synthetic navigation to infer order. |
| ReplyTimestamp | `entities::Message.referenced` exposes embedded reply; `Decoration::MessageHeader` addresses the current message, not its reply preview. Add a reply-preview decoration slot. |
| BetterGifAltText | No typed accessibility label/alt setter for existing GIF media. Could offer separate explicit local information action, but not claim accessibility parity. |
| ImageFilename | No tooltip text setter for native image/GIF media; `ui.add-media-action` adds actions, not native hover text. Requires media-specific display/tooltip primitive. |
| CopyEmojiMarkdown | `ui.menu-target` only user/channel/guild; no individual existing emoji context target or native expression-picker menu. A message-wide raw-markup copy already exists in view-raw, but is not individual emoji copy. Add read-only per-emoji menu target preserving native authorized emoji set. |
| CopyFileContents | `entities::attachment` exposes file metadata, not already displayed text preview or completeness indicator. Expose explicitly selected cached preview and its completion status, not arbitrary remote file fetching. |
| BetterSearch / FullSearchContext | `entities::Body.messages` can describe search result payloads, but native search filter/UI/menu expansion hooks are absent. Expose only native-authorized search controls/actions; no access expansion or hidden result retrieval. |
| BetterRoleContext / BetterRoleDot | No role-specific menu target or role-dot popout decoration. Official role-color-everywhere is related, not identical. Read-only role color/icon copy first; modifying roles only through native authorized UI, separately scoped. |
| KeepCurrentChannel | `ui.current-place` and account switch callback exist, but no scoped native channel navigation/selection-state contract. Need per-account restore using native authorization, no stale unauthorized ids or background persistence by default. |
| SortFriendRequests | No native friend-request list ordering/date display surface. Need read-only native list ordering. |
| TypingTweaks | Existing typing-indicator draws channel-row indicator; Vencord changes chat composer's typing text/avatars. No composer typing-indicator decoration. |
| MutualGroupDMs | No scoped authorized mutual-membership primitive for the selected user. Avoid broad private cache enumeration. |
| NoMiddleClickPaste / NoMaskedUrlPaste | No typed native paste-event interception/selection context. Do not suppress platform-wide input via unrelated hooks. |

## Settings conversion: intentionally dry-run only

Vencord's declared `Settings.plugins` is an object keyed by plugin display name,
with an explicit Boolean `enabled` and plugin-specific fields. Sunbird settings
are declared as typed specs in `wit/settings.wit` and Rust plugin macros.
`crates/runtime/src/plugin_list.rs` implements the native importable format:
`{"sunbird":1,"plugins":[{"name":"…","enabled":true,"settings":{…}}]}`.
Import can install missing plugins and change switches/settings; its fallback when a
platform cannot present a dialog may proceed. **This review tool deliberately does
not output that format** and has no apply mode or destination path.

Supply an explicitly sanitized JSON snapshot containing just the intended plugin
preferences (do not send a live settings file, account data, credentials, tokens,
messages, guild/channel/user IDs, saved URLs, custom theme text or arbitrary strings).
The tool does not discover any client files. Run locally against a synthetic or
explicitly prepared snapshot:

```sh
python3 scripts/vencord-settings-dry-run.py --dry-run --input snapshot.json
python3 scripts/test-vencord-settings-dry-run.py
```

Example sanitized input:
```json
{"plugins":{"NoF1":{"enabled":true},"NoPendingCount":{"enabled":true,"hideFriendRequestsCount":false},"NotificationVolume":{"enabled":true,"notificationVolume":0}}}
```

The JSON report has a distinct schema identifier, `dry_run: true`,
`importable: false`, static source/target names, proposed primitive settings,
platform requirements, and aggregate diagnostics. Unknown names and values are
never printed. No file is written; only stdout is used. The converter does not
read current destination preferences, enable plugins, import settings, or use
the network. A reviewer should compare the proposed settings against installed
versions/current choices in Sunbird and manually choose appropriate actions.
Disabled/missing source plugins never propose disabling a target.

### Initial allowlist, verified against the source schemas

| Source plugin / setting | Sunbird destination / setting | Mapping details |
| --- | --- | --- |
| NoF1 | no-f1 | Desktop enable proposal only |
| AlwaysExpandRoles | always-expand-roles | Desktop enable proposal only |
| CharacterCounter | character-counter | x86-64 desktop only; partial counter feature; unsupported color/selection options excluded |
| NoPendingCount / hideFriendRequestsCount, hideMessageRequestsCount | no-pending-count / friendRequests, messageRequests | Boolean; defaults true if missing. Premium offers setting is excluded. |
| NotificationVolume / notificationVolume | notification-volume / volume | Strict JSON number 0–100 inclusive, default 100; target rounds percent. Explicit zero preserved; booleans/strings rejected. |
| NoTypingAnimation | no-animations / typingDots = true, messageFade = false | Windows x64 only. Does not turn off ordinary message fade. |
| BetterFolders / sidebar, closeAllFolders, closeAllHomeButton, closeOthers, closeServerFolder, forceOpen | better-folders / same keys | Exact Boolean settings only; missing source values use Vencord-declared defaults (sidebar true, other toggles false). |
| PlainFolderIcon | better-folders / plainFolderIcons = true | Coalesced with BetterFolders into one proposal. If alone, every other folder switch is set false in the suggested settings, avoiding unintended sidebar behavior. |

Malformed/missing explicit enables and invalid allowlisted values are not coerced;
the source proposal is withheld. Unknown plugin/settings names produce counts only.
No entitlement, access-control, credential, theme, cloud, private config, token,
storage, destructive or account-mutating plugin is mapped. Exact-match setting
names alone never authorize transfer: new mappings require source and target schema
review, a semantic match, platform checks and synthetic tests. Draft #16's
BetterChatCopy settings are deliberately absent until that plugin is integrated
and its supported settings are verified on main.
