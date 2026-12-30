# Removing Rune from Roam

Planning draft · Apple Silicon · macOS 26+ · baseline `8c11722`

[Product contract](browser-spec.md) · [Architecture](architecture.md) · [Pane decisions](pane-interview.md) · [Native rendering evidence](m1.md)

## Interview decisions pending

The following defaults are proposals. The current spec prohibits direct objc2 use. Once approved, amend that rule and the architecture before the first implementation commit.

| Decision | Proposed default | Alternative and cost |
| --- | --- | --- |
| Native code boundary | Use objc2 for the replacement shell. Keep existing working Objective-C controls and engine glue. | Port all UI, or all Objective-C including engine glue. Each adds a separate lifetime and callback audit. |
| Visual fidelity | Preserve layout, shortcuts and interaction details. Use native styling for standard controls. | Exact visual matching requires more custom drawing. A full redesign needs a separate interaction review. |
| Rollout | Keep main shippable. Build the candidate in a separate worktree with its own bundle output and disposable data. Compare against main and cut over once. | Replace in place on a branch and accept gaps between rounds. Avoid shipping a runtime switch in either case. |

Keep profile formats, engine versions and window behavior stable. Avoid building a general-purpose UI abstraction. If the native sidebar cannot reproduce live insertion gaps, prototype a custom AppKit row and drag overlay before changing the interaction.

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

### 4 · Replace the probe and remove the dependency

Move `scripts/check-extensions` off `ROAM_M0` first. Preserve content-script injection, popup execution and shutdown with the extension manager open. Replace useful M0 native smoke checks with production-path fixtures. Retire the offscreen comparison, probe-only flags, dead engine paths and scripts after checking all callers. Keep historical results labeled with their revision.

Remove Rune from both manifests and regenerate the lockfile with minimal churn. Audit `scripts/notices` against the remaining dependency graph. Update build instructions, architecture, product spec, extension UI proposal and milestone references. Verify a fresh checkout can build and package without a Rune checkout or cache. Search tracked sources, scripts, manifests and the resolved dependency tree. Allow only clearly historical references.

**Gate** — Run formatting, workspace Clippy with warnings denied, nextest, doctests, machete and deny. Run applicable packaged checks including extensions, web links, recovery, media, power and release bundle on macOS 26 and the current development OS. Compare performance to baseline. Require no unexplained failures, data changes or privacy regressions. Keep the last known-good revision and test reverting with a disposable profile.
