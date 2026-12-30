# Roam · Implementation plan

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
| M10 · Terminal | Embed Ghostty with Roam-owned controls and settings. Verify the [Terminal decisions](pane-interview.md#terminal-decisions--round-three), including passthrough, search, background execution, foreground-job confirmation and clean quit without terminal restoration. |
| M11 · Agent | Integrate the official Codex app-server. Verify composer drafts, streamed conversation, approvals, interruption, independent conversation resumption and subagent activity. Test opening supported subagent threads in separate panes without duplicating runs. |
| M12 · Cross-pane workflows | Introduce explicit context sharing and permission-controlled actions incrementally. Verify isolation between panes. |
| M13 · Bitwarden follow-up | Verify install, unlock, origin-aware autofill, save and update with test accounts. |

The [pane specification](pane-interview.md) defines the accepted sequence and scope. The [Agent study](agent-study.html) is an interaction prototype.

## Pane milestone acceptance

### M9 · Pane foundation

[Controls, implementation and live checks](m9.md)

- Mix a test GPU pane with a browser and DevTools. Move, split, resize, zoom, detach and close across windows. Confirm stable identity, live content, correct input ownership and no new page creation for non-web panes.
- Verify native picker cancellation, direct shortcuts, configurable defaults and contextual toolbar changes. Test Command-T, inactive-tab switching, browser scrolling, IME input and reduced motion. Keep unreleased types out of the picker.
- Exercise quit cancellation and clean shutdown with test panes. Browser restore must never recreate a split tree.

### M10 · Terminal

[Terminal controls, distribution and verification](m10.md)

- First prove a real embedded Ghostty surface can coexist with CEF on macOS. Verify Retina resize, clipboard, selection, IME, shell exit and resource cleanup. Document the pinned library version, distribution requirements and limitations.
- Demonstrate directory inheritance and home fallback, native settings, toolbar actions, prompt and output navigation, passthrough with a visible escape route, local and global search, link routing and long-running command notifications.
- Keep a job running while switching tabs and moving panes. Compare closing an idle shell with closing a foreground job. Test cancelling close and quitting without restoring shells or scrollback.

### M11 · Agent

- Validate installed and custom Codex binaries, unsupported versions, initialization and harness sign-in. Test starting, discovering and resuming supported threads from the pane. Preserve working directory and drafts independently for two conversations.
- Exercise the [composer and timeline](pane-interview.md#composer-and-conversation-decisions) in wide and narrow panes, including text composition, attachments, voice input, references, keyboard shortcuts, queue edits, steering, inline diffs and long streaming output. Pane references become live in M12.
- Run two simultaneous turns. Resolve out-of-order approvals, show a subagent and open its supported thread without starting another run. Test disconnect, replay, interrupted turns and stale actions. Verify background notifications, indicators and the global popover.
- Cancel quit with active turns, then confirm quit. Verify interruption, no automatic resend and independent conversation recovery without restored layouts.

### M12 · Cross-pane workflows

- Test identical permission outcomes through MCP and the harness CLI. Cover all four grant choices, revocation, working-directory changes, private isolation and stale targets.
- Attach same-named panes in different groups. Verify ordering, live updates, movement, disconnection and removal. Confirm that page content cannot authorize an action.
- With disposable fixtures, inspect a local page and exercise permitted navigation, click and text entry. Share terminal output, authorize a harmless command, create visible Terminal and Browser panes, rearrange them and test denied close. Verify that read-only grants cannot perform writes.

### M13 · Bitwarden

Verify official extension compatibility with CEF using disposable accounts. Exercise unlock, origin-aware autofill, save, update and rejection on unrelated origins. Document compatibility gaps separately. Keep vault and authentication data outside pane inspection and sync.

See the [M0 rendering decision and evidence](m0.md).

## M0 decision record

- Demonstrate a responsive AppKit event loop with CEF helpers, safe shutdown and repeated open/close. Keep the Chromium sandbox enabled. Test keyboard composition, scrolling, focus, Retina scaling and resize.
- Display two live pages and a non-web GPU test surface. Exercise clipping during canvas movement, a floating palette, overview and zoom. Verify focus does not change under a stationary pointer.
- Compare rendering paths with the same workload. Capture input latency, frame pacing, resident memory and startup time on documented hardware. Set measurable budgets from these results in the agreed priority order.
- Probe official Bitwarden support early. Capture failures separately. They do not block release.
- If neither rendering path satisfies the interaction requirements, return with the measured limitation before changing frameworks or reducing functionality.

## Development checks

Start with regression tests. Cover layout invariants and command routing with deterministic Rust tests. Add integration fixtures for navigation, private storage boundaries and Git. Run targeted checks during development and full workspace checks before delivery, including rustfmt, Clippy with warnings denied, nextest, doctests, cargo-machete and cargo-deny.

Terminal and Agent follow the initial browser release. Third-party Wasm, nested groups, pane locking, dedicated Diff and Editor panes, general external CLI automation, managed Codex installation, reusable layout presets and history sync remain outside these pane milestones.
