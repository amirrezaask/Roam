# Ply · Implementation plan

[Product specification](browser-spec.md) · [Architecture](architecture.md)

Each milestone ends with a working demonstration and regression checks. The HTML study demonstrates interactions only. It cannot establish native performance or CEF compatibility.

| Stage | Deliverable and exit check |
| --- | --- |
| M0 · Integration | Run a packaged Apple Silicon test app on macOS 26. Prove the checks below and record the rendering decision before building the full UI. |
| M1 · Browser | Open a URL in one live Chromium pane. Verify redirects, back, forward, reload, keyboard input, clipboard, errors and standard DevTools. |
| M2 · Multiplexer | Create columns and vertical stacks. Exercise every layout operation, wraparound focus, proportional sizing, animated transitions at normal and fast speeds, disabled motion, pointer focus, zoom, drag targets and overview. Confirm that page state survives moves and window resizes. |
| M3 · Browser shell | Demonstrate all sidebar modes, groups, custom tab labels, tab switching, palette prefixes, duplicate URL handling and same-site versus external link behavior. |
| M4 · Preferences | Change a theme and record conflicting shortcuts in the dedicated Settings window. Verify resets, keymap transfer, TOML reload and recovery from invalid input. |
| M5 · Local data | Verify fresh startup, optional restore, tagged bookmarks, saved groups, private windows and downloads through both the popover and manager. Prove that private activity leaves no normal session records. |
| M6 · Privacy | Test default blocking, HTTPS preference, permission prompts, per-site exceptions, list updates and no unsolicited telemetry or search suggestions. |
| M7 · Git | Use two temporary checkouts to test completed edits, offline changes, startup pull, manual sync, optional push, conflict recovery and restoration. Verify exclusions against committed contents. |
| M8 · Release | Verify performance, optional inactive-tab suspension, crash recovery, accessibility and DMG installation on a clean target machine. Check signing, notarization, notices, MIT licensing for original work and manual upgrade instructions. Publish via GitHub Releases when authorized. |
| M9 · Pane foundation | Exercise shared focus, layout, pane-specific actions, type picker, shortcut overrides and lifecycle with a non-web test pane. Preserve ⌘T. |
| M10 · Terminal | Embed Ghostty with Ply-owned controls and settings. Verify the [Terminal decisions](pane-interview.md#terminal-decisions--round-three), including passthrough, search, background execution, foreground-job confirmation and clean quit without terminal restoration. |
| M11 · Agent | Integrate the official Codex app-server. Verify composer drafts, streamed conversation, approvals, interruption, independent conversation resumption and subagent activity. Test opening supported subagent threads in separate panes without duplicating runs. |
| M12 · Cross-pane workflows | Introduce explicit context sharing and permission-controlled actions incrementally. Verify isolation between panes. |
| M13 · Bitwarden follow-up | Verify install, unlock, origin-aware autofill, save and update with test accounts. |

The [pane interview](pane-interview.md) records accepted direction. M9–M13 numbering and sequencing are provisional. Both pane types come before Bitwarden.

See the [M0 rendering decision and evidence](m0.md).

## M0 decision record

- Demonstrate a responsive Rune event loop with CEF helpers, safe shutdown and repeated open/close. Keep the Chromium sandbox enabled. Test keyboard composition, scrolling, focus, Retina scaling and resize.
- Display two live pages and a non-web GPU test surface. Exercise clipping during canvas movement, a floating palette, overview and zoom. Verify focus does not change under a stationary pointer.
- Compare rendering paths with the same workload. Capture input latency, frame pacing, resident memory and startup time on documented hardware. Set measurable budgets from these results in the agreed priority order.
- Probe official Bitwarden support early. Capture failures separately. They do not block release.
- If neither rendering path satisfies the interaction requirements, return with the measured limitation before changing frameworks or reducing functionality.

## Development checks

Start with regression tests. Cover layout invariants and command routing with deterministic Rust tests. Add integration fixtures for navigation, private storage boundaries and Git. Run targeted checks during development and full workspace checks before delivery, including rustfmt, Clippy with warnings denied, nextest, doctests, cargo-machete and cargo-deny.

Terminal and Agent follow the initial browser release. Third-party Wasm, nested groups, pane locking, dedicated Diff and Editor panes, reusable layout presets and history sync remain outside these pane milestones.
