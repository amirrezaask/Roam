# Removing Rune from Roam

Migration branch `feat-appkit` · Apple Silicon · macOS 26+ · implementation baseline `057b7ce`

[Product contract](browser-spec.md) · [Architecture](architecture.md) · [Pane decisions](pane-interview.md) · [Native rendering evidence](m1.md)

## Implementation status

The app builds without Rune. The Rust shell creates the AppKit window, owns the main event loop and delegates, routes file-open requests, manages the main menus and renders the sidebar, start-page controls and pane decorations. The native root is registered explicitly. The production workspace now runs the smoke and extension fixtures. The old offscreen renderer and probe are gone.

All 26 Objective-C implementations have moved to `crates/browser-engine/src/native.rs` and its Rust submodules. AppKit classes and delegates use objc2. This includes the Chromium application subclass, horizontal tabs, toolbar, settings, pane dial, Metal, terminal and Agent views. The Rust shell and engine still share some C-compatible function signatures. The Swift Foundation Models adapter copies the request before starting its task and returns a borrowed UTF-8 response to Rust exactly once. Rust owns the request, grouping policy and response handling.

Run `scripts/roam --build-only` to stage the development bundle. Run the packaged checks sequentially so focus stays with the active fixture. Use `scripts/check-m0` for native text input and split scrolling, `scripts/check-extensions` for the persistent extension fixture, `scripts/check-web-links` for system events, `scripts/check-m9` for mixed panes, `scripts/check-m10` for Ghostty and `scripts/check-m11` for the Agent fixture. Full release, accessibility, performance and deployment-target validation remain separate gates.

## Decisions

- Replace Rune directly on one migration branch in a dedicated worktree. Temporary gaps are acceptable there. Keep main usable, compare against its packaged baseline, and merge only after all gates pass. No dual shell, feature flag or compatibility renderer.
- Move Roam-owned behavior to Rust, including AppKit controllers, delegates, command routing, drawing and interaction logic. Use [objc2-app-kit](https://docs.rs/objc2-app-kit/latest/objc2_app_kit/) and [define_class!](https://docs.rs/objc2/latest/objc2/macro.define_class.html) for native classes and protocol implementations. The Objective-C runtime and third-party frameworks remain. `scripts/check-chrome` exercises the AppKit import and terminal controls with disposable profiles.
- Prefer standard macOS controls, menus, typography and accessibility. Preserve workflows and profile formats. Use native content hosts for Chromium, terminal and media. Avoid a general UI abstraction or a pixel-for-pixel Rune recreation.
- At implementation kickoff amend the direct objc2 prohibition in the spec and architecture. Strip Rune from the production entry point in round 1. Its dependency can remain solely for the legacy probe until the replacement tests land.

## Questions to settle

- Can a thin Swift adapter invoke Foundation Models for automatic topics? Move instructions, schema policy, validation, fallback and application of results to Rust. Preserve on-device operation. If Swift is excluded, prove an alternative before removing the existing feature.
- Keep the New Pane dial as native NSButton subclasses in Rust or adopt a standard menu?
- If standard tab dragging lacks a live insertion gap, keep the gap with a custom AppKit overlay or accept native feedback?

## Why this order

The production browser already embeds native content. The first risk is whether the replacement event loop can keep Chromium responsive and shut it down reliably. Prove that with one real page before porting the sidebar. The second risk is preserving state and focus when AppKit calls back during a change. Prove that with a mixed split before polishing views.

## Regression baseline

1. Record the baseline revision, machine, OS, display scale and refresh rate. Use disposable data directories, local fixtures and identical release settings. Never run two builds against one profile. Copy a closed fixture profile to test upgrades and rollback.
2. Run the existing native smoke, extension, pane, drag, recovery and power checks. Record failures before edits. Capture both tab orientations, a single tab, the start page, palette, split, inspector, error and private window. Record keyboard focus and accessibility order alongside screenshots.
3. Compare repeated cold launches, idle CPU and wakeups, process-tree RSS, typing latency and frame intervals during drag and live resize. Establish normal run-to-run variation before setting thresholds. Investigate regressions outside that range. The [M0 comparison](m0.md) measured two Rune builds and cannot predict savings here.
4. Inventory direct imports and inherited types in `crates/app/src`, including `Tx` in commands, fixtures and session restore. Trace the native callbacks in `crates/browser-engine/src`. Map every use of wake, quit, presentation and focus to a test and an owner.

## Ownership and invariants

- Rust workspace state owns stable IDs, commands, selection, persistence and navigation. The multiplexer remains the only source of pane rectangles. AppKit owns responder state, windows and view lifetimes. CEF, GhosttyKit and the Agent adapter retain their existing content responsibilities.
- Confine objc2 objects to the main thread. Use typed retained references, explicit delegate ownership and weak back-references. Document every unsafe call and teardown order. Queue owned events with stable target IDs. Reject stale targets. Release Rust mutable borrows before calling native code that can synchronously reenter.
- Pass each host its root explicitly. Remove the title scan in `macos.m`. Track each view by pane ID, move the wrapper and keep the live child attached. Convert points, flipped coordinates and backing pixels at one boundary. Test scale changes, clipping and overlay hit testing.

## Implementation rounds

Each round ends in a reviewable commit with its regression checks. Stop at a failed gate and fix the failing slice before widening the port.

### 1 · Launch, navigate and quit

Start from the packaged app, preserving helper startup, sandbox, private launches, external URLs and `--version`. Preserve the existing RoamApplication sendEvent contract before any code creates NSApplication. Install one delegate and one window with objc2. Attach one CEF child and load a loopback fixture.

Replace `AppSpec`, `poll` and `orderly_exit` with main-loop scheduling. Initially match the current interactive and idle deadlines. Guard against recursive pumps, exercise menu tracking and live resize, and invalidate pending work during shutdown. Distinguish cancellation from confirmed quit. Keep callbacks alive through the last browser close, then release the runtime once.

**Gate** — Repeated launches, typing with composition, scrolling, resize, menus, external links, cancelled quit and confirmed quit. Check exit status, outstanding callbacks and orphan helpers.

### 2 · Move commands and geometry

Replace `Tx` arguments with explicit effects for scheduling, invalidation and quit where needed. Keep the existing command dispatcher and fixture hooks. Split `Workspace::tiles` into geometry and presentation. Reconcile native views by ID. Route menus, shortcuts and text editing through the responder chain with one dispatch per action.

**Gate** — Mix browser, terminal, Agent and inspector. Split, resize, zoom, move, redock, restore and close the final browser while other panes stay live. Verify page state, shell process and Agent session identity. Check ⌘L, Escape, clipboard, marked text and focus restoration. Pointer movement alone never changes focus.

### 3 · Restore the full shell

Wire the toolbar, tab picker, address suggestions and menus. Port horizontal tabs, both sidebar positions, groups, pins, favorites, favicons, start-page controls above the landscape, alerts, pane decorations and remaining overlays. Preserve font preferences, light and dark appearance, contrast, keyboard navigation and VoiceOver labels. Verify the one-tab rule and minimum window sizes.

Keep drag feedback synchronized to display refresh. Persist the final order on drop. Test drop gaps, autoscroll, cancellation, lost mouse-up, divider tracking, normal/fast/off motion and Reduce Motion. Verify that native children never intercept clicks intended for overlays.

**Gate** — Compare the baseline interaction recordings and accessibility tree. Test regular and private windows, restored sessions and fresh profiles. Review intentional visual changes before accepting them.

### 4 · Finish the existing native port

Port the following groups incrementally, starting each alongside its first use in rounds 1–3. Existing Objective-C implementations may serve as temporary bridges. Replace each callback path once, delete the superseded source and build rules in the same commit, and test the packaged result before proceeding.

| Native source group under crates/browser-engine/src | Regression gate |
| --- | --- |
| macos, surfaces, terminal | Application subclass, CEF event guards, close ordering, Metal rendering, terminal input and teardown |
| browser_menus, toolbar, pane_wheel, landscape, interface_font, tab_usage | Menu validation, shortcuts, address editing, start page, font changes and tab indicators |
| chrome_profiles, settings, terminal_settings, git | Import from disposable profiles, preferences round trip and sync against a local test remote |
| extension_toolbar, find, downloads, permissions, web_notifications, shield | Popup, search, cancellation, origin checks and private isolation |
| agent, agent_approval, agent_composer, agent_history, agent_media, agent_rich, agent_timeline | Streaming, selection, IME, media, history and approval identity across pane switches |
| topics.swift | Test request construction, unavailable model, malformed responses, stale results and duplicate page IDs |

Audit the 26 production .m files against the table at kickoff. Check build.rs, included implementation fragments, exported symbols and linker arguments. Require zero remaining app logic in foreign-language sources. Record any approved API-only bridge and its ownership and lifetime contract. Test repeated open and close for delegate leaks and callbacks after destruction.

### 5 · Replace the probe and remove the dependency

Move `scripts/check-extensions` off `ROAM_M0` first. Preserve content-script injection, popup execution and shutdown with the extension manager open. Replace useful M0 native smoke checks with production-path fixtures. Retire the offscreen comparison, probe-only flags, dead engine paths and scripts after checking all callers. Keep historical results labeled with their revision.

Remove Rune from both manifests and regenerate the lockfile with minimal churn. Audit `scripts/notices` against the remaining dependency graph. Update build instructions, architecture, product spec, extension UI proposal and milestone references. Verify a fresh checkout can build and package without a Rune checkout or cache. Search tracked sources, scripts, manifests and the resolved dependency tree. Allow only clearly historical references.

**Gate** — Run formatting, workspace Clippy with warnings denied, nextest, doctests, machete and deny. Run applicable packaged checks including extensions, web links, recovery, media, power and release bundle on macOS 26 and the current development OS. Compare performance to baseline. Require no unexplained failures, data changes or privacy regressions. Keep the last known-good revision and test reverting with a disposable profile.
